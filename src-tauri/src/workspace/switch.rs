//! Comandos de workspaces con nombre (listar, crear, editar, eliminar) y `switch_workspace`.

use std::path::PathBuf;

use serde::Serialize;
use tauri::{AppHandle, State};

use super::registry::{self, SessionSnapshot, WorkspaceDef, WorkspaceInput};
use super::{commands as wcmd, WorkspaceInfo};
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::util::run_blocking;

fn lock_err<T>(_: T) -> AppError {
    AppError::Other("lock envenenado".into())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceList {
    pub workspaces: Vec<WorkspaceDef>,
    pub active_id: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SwitchResult {
    pub workspace: WorkspaceDef,
    pub info: WorkspaceInfo,
    /// Trabajo que el backend ha dejado en marcha en segundo plano (servicios aparcados).
    pub kept_services: u32,
}

fn active_of(state: &AppState) -> Option<String> {
    state.active_workspace.lock().ok().and_then(|g| g.clone())
}

#[tauri::command]
pub async fn workspace_list(state: State<'_, AppState>) -> AppResult<WorkspaceList> {
    let active = active_of(&state);
    let home = registry::caesar_home();
    run_blocking(move || {
        let active_id = active.or_else(|| registry::active_id(&home));
        Ok(WorkspaceList { workspaces: registry::list(&home), active_id })
    })
    .await
}

#[tauri::command]
pub async fn workspace_create(input: WorkspaceInput) -> AppResult<WorkspaceDef> {
    let home = registry::caesar_home();
    run_blocking(move || registry::create(&home, input)).await
}

#[tauri::command]
pub async fn workspace_update(state: State<'_, AppState>, id: String, patch: WorkspaceInput) -> AppResult<WorkspaceDef> {
    let is_active = active_of(&state).as_deref() == Some(id.as_str());
    if is_active && patch.roots.is_some() {
        return Err(AppError::InvalidArgument(
            "las carpetas del workspace activo se gestionan con «Añadir carpeta» y «Quitar carpeta»".into(),
        ));
    }
    let home = registry::caesar_home();
    let def = run_blocking(move || registry::update(&home, &id, patch)).await?;
    if is_active {
        // Las variables nuevas valen para los procesos que se lancen a partir de ahora.
        state.services.set_default_env(def.default_env.clone());
    }
    Ok(def)
}

#[tauri::command]
pub async fn workspace_delete(state: State<'_, AppState>, id: String) -> AppResult<()> {
    if active_of(&state).as_deref() == Some(id.as_str()) {
        return Err(AppError::InvalidArgument("no se puede eliminar el workspace activo; cambia a otro primero".into()));
    }
    let home = registry::caesar_home();
    run_blocking(move || registry::delete(&home, &id)).await
}

/// Guarda pestañas/carpetas expandidas del workspace activo (el frontend lo llama con debounce).
#[tauri::command]
pub async fn workspace_save_session(state: State<'_, AppState>, session: SessionSnapshot) -> AppResult<()> {
    let Some(id) = active_of(&state) else { return Ok(()) };
    let home = registry::caesar_home();
    run_blocking(move || registry::save_session(&home, &id, session).map(|_| ())).await
}

/// Cambia de workspace. `session` = estado del saliente (pestañas, activa, carpetas expandidas).
/// `stop_running_services`: true → para todo con el limpiador anti-zombies; false → los servicios
/// en marcha del saliente siguen vivos y visibles en Services.
#[tauri::command]
pub async fn switch_workspace(
    app: AppHandle,
    state: State<'_, AppState>,
    workspace_id: String,
    stop_running_services: bool,
    session: Option<SessionSnapshot>,
) -> AppResult<SwitchResult> {
    let home = registry::caesar_home();
    let data = crate::projects::commands::data_dir(&app);
    registry::validate_id(&workspace_id)?;

    let (h, id) = (home.clone(), workspace_id.clone());
    let target = run_blocking(move || registry::get(&h, &id)).await?;
    let outgoing = active_of(&state);

    // 1. Estado del saliente.
    if let (Some(out), Some(snap)) = (outgoing.as_deref(), session) {
        let (h, out) = (home.clone(), out.to_string());
        if let Err(e) = run_blocking(move || registry::save_session(&h, &out, snap).map(|_| ())).await {
            log::warn!("no se pudo guardar la sesión del workspace saliente: {e}");
        }
    }

    // 2. Raíces nuevas (la primaria debe existir).
    let primary = PathBuf::from(target.roots.first().ok_or_else(|| AppError::InvalidArgument("workspace sin carpetas".into()))?);
    if !primary.is_dir() {
        return Err(AppError::NotFound(format!("carpeta principal de «{}»: {}", target.name, primary.display())));
    }
    let attached: Vec<PathBuf> = target.roots.iter().skip(1).map(PathBuf::from).collect();
    let new_paths: Vec<PathBuf> = std::iter::once(primary.clone()).chain(attached.iter().cloned()).collect();

    // 3. LSP de rutas que ya no están activas (los de raíces compartidas siguen) y depuración.
    let old_roots = state.roots().unwrap_or_default();
    for r in old_roots.iter().filter(|r| !new_paths.contains(r)) {
        let old = state.lsp.take_root(r).await;
        if !old.is_empty() {
            tokio::spawn(crate::lsp::LspManager::shutdown_clients(old, std::time::Duration::from_secs(1)));
        }
    }
    {
        let dbg = state.debug.clone();
        tokio::spawn(async move {
            dbg.stop_all().await;
        });
    }

    // 4. Watchers `notify` del anterior fuera (el frontend suscribe los del nuevo con `fs_watch_subscribe`).
    state.watcher.lock().map_err(lock_err)?.take();

    // 5. Estado del workspace nuevo + Workspace Trust restaurado por su raíz primaria.
    let ws = wcmd::open_paths_state(&state, primary.clone(), attached)?;
    *state.trusted.lock().map_err(lock_err)? = super::trust::load(&data);
    *state.active_workspace.lock().map_err(lock_err)? = Some(target.id.clone());

    // 6. Servicios: parar (anti-zombies) o aparcar; escaneo de las raíces nuevas.
    let services = state.services.clone();
    services.set_default_env(target.default_env.clone());
    let paths = ws.all_paths();
    let svc = services.clone();
    run_blocking(move || svc.switch_roots(paths, stop_running_services)).await?;
    let kept_services = services
        .statuses()
        .iter()
        .filter(|s| !new_paths.iter().any(|r| r.to_string_lossy() == s.root.as_str()))
        .count() as u32;

    // 7. Persistencia (best effort) y recientes.
    let (h, id) = (home, target.id.clone());
    let primary2 = primary.clone();
    let _ = run_blocking(move || {
        if let Err(e) = registry::set_active(&h, Some(&id)) {
            log::warn!("no se pudo guardar app-state.json: {e}");
        }
        if let Err(e) = crate::projects::recent::touch(&data, &primary2) {
            log::warn!("no se pudo actualizar proyectos recientes: {e}");
        }
        Ok(())
    })
    .await;

    Ok(SwitchResult { workspace: target, info: WorkspaceInfo::from_workspace(&ws), kept_services })
}
