use std::sync::Arc;

use futures_util::future::abortable;
use serde::Serialize;
use tauri::{AppHandle, State};

use super::copilot::CopilotClient;
use super::{byok, keystore, CompletionRequest, CompletionResult, DeviceCode, Provider, ProviderStatus};
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::util::run_blocking;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CopilotSignIn {
    pub status: ProviderStatus,
    pub device: Option<DeviceCode>,
}

/// Servidor de Copilot en marcha (lo arranca si hace falta). Exige Workspace Trust: es código que se ejecuta.
async fn copilot(app: &AppHandle, state: &AppState) -> AppResult<Arc<CopilotClient>> {
    state.require_trusted()?;
    let mut g = state.completion.copilot.lock().await;
    if let Some(c) = g.as_ref() {
        if c.is_alive() {
            return Ok(c.clone());
        }
    }
    let version = app.package_info().version.to_string();
    let c = CopilotClient::spawn(&version).await.map_err(AppError::Other)?;
    *g = Some(c.clone());
    Ok(c)
}

/// Fija el proveedor activo. `off` cancela lo pendiente y apaga el servidor de Copilot (0 MB, 0 red).
#[tauri::command]
pub async fn completion_set_provider(state: State<'_, AppState>, provider: Provider) -> AppResult<()> {
    state.completion.set_provider(provider);
    if provider != Provider::Copilot {
        state.completion.stop_copilot().await;
    }
    Ok(())
}

#[tauri::command]
pub async fn completion_cancel(state: State<'_, AppState>) -> AppResult<()> {
    state.completion.cancel();
    Ok(())
}

/// Pide una sugerencia. Con el proveedor desactivado (o distinto del activo) no sale ningún dato.
#[tauri::command]
pub async fn completion_request(
    app: AppHandle,
    state: State<'_, AppState>,
    request: CompletionRequest,
) -> AppResult<CompletionResult> {
    let provider = request.provider;
    if provider == Provider::Off || state.completion.provider() != provider {
        return Ok(CompletionResult::none(provider, ProviderStatus::Ready));
    }
    let work = async {
        if provider == Provider::Copilot {
            let c = match copilot(&app, &state).await {
                Ok(c) => c,
                Err(AppError::Untrusted(_)) => {
                    return CompletionResult::none(provider, ProviderStatus::Error("Confía en la carpeta para usar GitHub Copilot".into()));
                }
                Err(e) => return CompletionResult::none(provider, ProviderStatus::Error(e.to_string())),
            };
            return match c.inline(&request).await {
                Ok(text) => CompletionResult { provider, status: ProviderStatus::Ready, text, cancelled: false },
                Err(st) => CompletionResult::none(provider, st),
            };
        }
        let key = if provider.needs_key() {
            match run_blocking(move || keystore::get(provider)).await {
                Ok(Some(k)) => Some(k),
                Ok(None) => return CompletionResult::none(provider, ProviderStatus::NotSignedIn),
                Err(e) => return CompletionResult::none(provider, ProviderStatus::Error(e.to_string())),
            }
        } else {
            None
        };
        let Some(spec) = byok::build(provider, key.as_deref(), &request.path, &request.language, &request.prefix, &request.suffix)
        else {
            return CompletionResult::none(provider, ProviderStatus::Ready);
        };
        let client = match byok::client() {
            Ok(c) => c,
            Err(e) => return CompletionResult::none(provider, ProviderStatus::Error(e)),
        };
        match byok::complete(&client, &spec, provider).await {
            Ok(text) => CompletionResult { provider, status: ProviderStatus::Ready, text, cancelled: false },
            Err(st) => CompletionResult::none(provider, st),
        }
    };
    let (fut, handle) = abortable(work);
    state.completion.begin(handle);
    Ok(fut.await.unwrap_or_else(|_| CompletionResult::cancelled(provider)))
}

#[tauri::command]
pub async fn completion_key_set(provider: Provider, key: String) -> AppResult<()> {
    if !provider.needs_key() {
        return Err(AppError::InvalidArgument("este proveedor no usa API key".into()));
    }
    let key = key.trim().to_string();
    if key.is_empty() || key.len() > 512 {
        return Err(AppError::InvalidArgument("clave vacía o demasiado larga".into()));
    }
    run_blocking(move || keystore::set(provider, &key)).await
}

#[tauri::command]
pub async fn completion_key_clear(provider: Provider) -> AppResult<()> {
    run_blocking(move || keystore::clear(provider)).await
}

/// ¿Hay clave guardada? Nunca devuelve la clave.
#[tauri::command]
pub async fn completion_key_exists(provider: Provider) -> AppResult<bool> {
    if !provider.needs_key() {
        return Ok(false);
    }
    Ok(run_blocking(move || keystore::get(provider)).await?.is_some())
}

/// "Probar conexión": una petición mínima con un fragmento fijo (no se envía código del usuario).
#[tauri::command]
pub async fn completion_test(app: AppHandle, state: State<'_, AppState>, provider: Provider) -> AppResult<ProviderStatus> {
    match provider {
        Provider::Off => Ok(ProviderStatus::Ready),
        Provider::Copilot => {
            let c = copilot(&app, &state).await?;
            Ok(c.check_status().await.unwrap_or_else(|e| super::copilot::map_rpc_error(&e)))
        }
        _ => {
            let key = if provider.needs_key() {
                match run_blocking(move || keystore::get(provider)).await? {
                    Some(k) => Some(k),
                    None => return Ok(ProviderStatus::NotSignedIn),
                }
            } else {
                None
            };
            let spec = byok::build(provider, key.as_deref(), "probe.py", "python", "def add(a, b):\n    return ", "\n")
                .ok_or_else(|| AppError::InvalidArgument("proveedor no válido".into()))?;
            let client = byok::client().map_err(AppError::Other)?;
            Ok(match byok::complete(&client, &spec, provider).await {
                Ok(_) => ProviderStatus::Ready,
                Err(st) => st,
            })
        }
    }
}

/// Inicia el Device Flow de GitHub. Arranca el servidor de Copilot bajo demanda.
#[tauri::command]
pub async fn copilot_sign_in(app: AppHandle, state: State<'_, AppState>) -> AppResult<CopilotSignIn> {
    let c = copilot(&app, &state).await?;
    match c.sign_in().await {
        Ok((status, device)) => Ok(CopilotSignIn { status, device }),
        Err(e) => Ok(CopilotSignIn { status: super::copilot::map_rpc_error(&e), device: None }),
    }
}

/// Confirma el Device Flow pendiente y devuelve el estado de la cuenta (también para sondeo).
#[tauri::command]
pub async fn copilot_check_status(app: AppHandle, state: State<'_, AppState>) -> AppResult<ProviderStatus> {
    let c = copilot(&app, &state).await?;
    Ok(c.check_status().await.unwrap_or_else(|e| super::copilot::map_rpc_error(&e)))
}

/// Únicas URLs que la UI de autocompletado puede abrir en el navegador del sistema.
const ALLOWED_URLS: &[&str] = &[
    "https://github.com/login/device",
    "https://github.com/features/copilot",
    "https://aistudio.google.com/apikey",
];

pub fn is_allowed_url(url: &str) -> bool {
    ALLOWED_URLS.contains(&url)
}

/// Abre en el navegador una URL de la lista blanca (la webview no abre enlaces externos por sí sola).
#[tauri::command]
pub async fn completion_open_url(url: String) -> AppResult<()> {
    if !is_allowed_url(&url) {
        return Err(AppError::InvalidArgument("URL no permitida".into()));
    }
    let mut cmd;
    #[cfg(windows)]
    {
        cmd = std::process::Command::new("rundll32");
        cmd.arg("url.dll,FileProtocolHandler").arg(&url);
    }
    #[cfg(target_os = "macos")]
    {
        cmd = std::process::Command::new("open");
        cmd.arg(&url);
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        cmd = std::process::Command::new("xdg-open");
        cmd.arg(&url);
    }
    crate::util::proc::no_window(&mut cmd);
    cmd.spawn().map_err(|e| AppError::Other(format!("no se pudo abrir el navegador: {e}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_allowlisted_urls_open() {
        assert!(is_allowed_url("https://github.com/login/device"));
        assert!(!is_allowed_url("https://github.com/login/device?x=1"));
        assert!(!is_allowed_url("https://evil.example/"));
        assert!(!is_allowed_url("file:///C:/Windows/System32/calc.exe"));
    }
}
