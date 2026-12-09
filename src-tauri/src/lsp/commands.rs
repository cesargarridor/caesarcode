use std::path::{Path, PathBuf};

use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};

use super::manager::Ensured;
use super::servers::{language_for, language_id_for};
use super::{
    CompletionDto, HoverDto, LocationDto, LspDocStatus, LspEvent, LspServerStatus, ResolvedCompletionDto, SignatureDto,
};
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::util::paths::ensure_in_roots;
use crate::util::run_blocking;

/// Valida la ruta (dentro de alguna raíz) y devuelve la raíz dueña, la ruta tal cual la conoce el
/// frontend y su lenguaje LSP (`None` si el archivo no tiene lenguaje LSP).
/// La clave `(raíz, lenguaje)` del manager da un servidor por raíz y lenguaje.
async fn resolve(state: &AppState, path: &str) -> AppResult<(PathBuf, PathBuf, Option<&'static str>)> {
    let roots = state.roots()?;
    let p = PathBuf::from(path);
    let pp = p.clone();
    let (_, root) = run_blocking(move || ensure_in_roots(&roots, &pp)).await?;
    let lang = language_for(&p);
    Ok((root, p, lang))
}

/// Cliente ya arrancado del archivo, si existe.
async fn existing(state: &AppState, path: &str) -> AppResult<Option<(std::sync::Arc<super::client::LspClient>, PathBuf)>> {
    let (root, p, lang) = resolve(state, path).await?;
    let Some(lang) = lang else { return Ok(None) };
    Ok(state.lsp.client(&root, lang).await.map(|c| (c, p)))
}

fn lsp_err(e: String) -> AppError {
    AppError::Lsp(e)
}

#[tauri::command]
pub async fn lsp_subscribe(state: State<'_, AppState>, on_event: Channel<LspEvent>) -> AppResult<()> {
    state.lsp.set_sink(Box::new(move |ev| on_event.send(ev).is_ok()));
    state.lsp.start_reaper();
    Ok(())
}

#[tauri::command]
pub async fn lsp_did_open(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    text: String,
) -> AppResult<LspDocStatus> {
    // Un language server es código que se ejecuta: sin confianza no se lanza (sin error ruidoso).
    if !state.is_trusted() {
        return Ok(LspDocStatus {
            language: None,
            server: None,
            available: false,
            message: Some("Workspace sin confianza: el servidor de lenguaje no se ejecuta hasta que confíes en él".into()),
        });
    }
    let (root, p, lang) = resolve(&state, &path).await?;
    let (Some(lang), Some(language_id)) = (lang, language_id_for(&p)) else {
        return Ok(LspDocStatus { language: None, server: None, available: false, message: None });
    };
    let data_dir = app.path().app_data_dir().unwrap_or_else(|_| std::env::temp_dir());
    match state.lsp.ensure_client(&root, lang, &data_dir).await {
        Ensured::Client(c) => {
            // No espera a `ready`: la apertura real se encola en el cliente.
            c.did_open(&p, language_id, text);
            Ok(LspDocStatus { language: Some(lang.into()), server: Some(c.server_name.clone()), available: true, message: None })
        }
        Ensured::Unavailable(st) => {
            Ok(LspDocStatus { language: Some(lang.into()), server: Some(st.server), available: false, message: st.message })
        }
    }
}

#[tauri::command]
pub async fn lsp_did_change(state: State<'_, AppState>, path: String, version: i32, text: String) -> AppResult<()> {
    if let Some((c, p)) = existing(&state, &path).await? {
        c.did_change(&p, version, text);
    }
    Ok(())
}

#[tauri::command]
pub async fn lsp_did_save(state: State<'_, AppState>, path: String, text: String) -> AppResult<()> {
    if let Some((c, p)) = existing(&state, &path).await? {
        c.did_save(&p, text);
    }
    Ok(())
}

#[tauri::command]
pub async fn lsp_did_close(state: State<'_, AppState>, path: String) -> AppResult<()> {
    if let Some((c, p)) = existing(&state, &path).await? {
        c.did_close(&p);
    }
    Ok(())
}

#[tauri::command]
pub async fn lsp_completion(
    state: State<'_, AppState>,
    path: String,
    line: u32,
    character: u32,
    trigger: Option<String>,
) -> AppResult<Vec<CompletionDto>> {
    match existing(&state, &path).await? {
        Some((c, p)) => c.completion(Path::new(&p), line, character, trigger.as_deref()).await.map_err(lsp_err),
        None => Ok(Vec::new()),
    }
}

/// `completionItem/resolve` del ítem original: Javadoc e imports automáticos.
#[tauri::command]
pub async fn lsp_completion_resolve(
    state: State<'_, AppState>,
    path: String,
    raw: serde_json::Value,
) -> AppResult<ResolvedCompletionDto> {
    match existing(&state, &path).await? {
        Some((c, _)) => c.resolve_completion(raw).await.map_err(lsp_err),
        None => Ok(ResolvedCompletionDto::default()),
    }
}

#[tauri::command]
pub async fn lsp_signature_help(
    state: State<'_, AppState>,
    path: String,
    line: u32,
    character: u32,
) -> AppResult<Option<SignatureDto>> {
    match existing(&state, &path).await? {
        Some((c, p)) => c.signature_help(&p, line, character).await.map_err(lsp_err),
        None => Ok(None),
    }
}

#[tauri::command]
pub async fn lsp_hover(
    state: State<'_, AppState>,
    path: String,
    line: u32,
    character: u32,
) -> AppResult<Option<HoverDto>> {
    match existing(&state, &path).await? {
        Some((c, p)) => c.hover(&p, line, character).await.map_err(lsp_err),
        None => Ok(None),
    }
}

#[tauri::command]
pub async fn lsp_definition(
    state: State<'_, AppState>,
    path: String,
    line: u32,
    character: u32,
) -> AppResult<Vec<LocationDto>> {
    match existing(&state, &path).await? {
        Some((c, p)) => c.definition(&p, line, character).await.map_err(lsp_err),
        None => Ok(Vec::new()),
    }
}

#[tauri::command]
pub async fn lsp_status(state: State<'_, AppState>) -> AppResult<Vec<LspServerStatus>> {
    Ok(state.lsp.statuses().await)
}

// ---- Bloques 1-3 (stub de la fase 0; lo completa el paquete A) ----

#[tauri::command]
pub async fn lsp_restart(state: State<'_, AppState>, language: String) -> AppResult<()> {
    state.require_trusted()?;
    if !matches!(language.as_str(), "python" | "typescript" | "rust" | "java") {
        return Err(AppError::InvalidArgument(format!("lenguaje LSP desconocido: {language}")));
    }
    let clients = state.lsp.restart(&language).await;
    super::manager::LspManager::shutdown_clients(clients, std::time::Duration::from_secs(2)).await;
    Ok(())
}

/// Descarga jdtls a la carpeta de datos de la app y reinicia los servidores Java (el siguiente
/// `didOpen` los arranca con la copia instalada).
#[tauri::command]
pub async fn lsp_install_jdtls(app: AppHandle, state: State<'_, AppState>) -> AppResult<()> {
    let data_dir = app.path().app_data_dir().unwrap_or_else(|_| std::env::temp_dir());
    super::jdtls::install(&data_dir).await?;
    let clients = state.lsp.restart("java").await;
    super::manager::LspManager::shutdown_clients(clients, std::time::Duration::from_secs(2)).await;
    Ok(())
}

/// Refresca el classpath de jdtls en todos los workspaces abiertos (llamar al terminar un build Maven/Gradle).
/// Devuelve cuántos módulos se actualizaron; 0 si no hay servidor Java arrancado.
#[tauri::command]
pub async fn lsp_refresh_java(state: State<'_, AppState>) -> AppResult<u32> {
    let mut total = 0u32;
    for root in state.roots()? {
        if let Some(c) = state.lsp.client(&root, "java").await {
            total += c.refresh_java_projects().await.map_err(lsp_err)? as u32;
        }
    }
    Ok(total)
}

/// «Reindexar»: apaga jdtls, borra su caché de workspace (`.metadata`, índices, proyectos importados) y deja
/// que el siguiente `didOpen` lo arranque y vuelva a importar los módulos Maven/Gradle desde cero.
#[tauri::command]
pub async fn lsp_reindex_java(app: AppHandle, state: State<'_, AppState>) -> AppResult<()> {
    state.require_trusted()?;
    let data_dir = app.path().app_data_dir().unwrap_or_else(|_| std::env::temp_dir());
    let clients = state.lsp.restart("java").await;
    super::manager::LspManager::shutdown_clients(clients, std::time::Duration::from_secs(2)).await;
    let dirs: Vec<PathBuf> = state.roots()?.iter().map(|r| super::servers::java_data_dir(r, &data_dir)).collect();
    run_blocking(move || {
        for d in dirs {
            // Solo dentro de `<app data>/jdtls/`; el siguiente arranque recrea la configuración.
            if d.starts_with(data_dir.join("jdtls")) && d.exists() {
                let _ = std::fs::remove_dir_all(&d);
            }
        }
        Ok(())
    })
    .await
}
