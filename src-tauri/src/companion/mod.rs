//! Detección de apps compañeras (CaesarAPI/CaesarDB) y deep links (paquete E).
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::util::proc::no_window;
use crate::util::run_blocking;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CompanionApps {
    pub caesar_api: bool,
    pub caesar_db: bool,
}

const TTL: Duration = Duration::from_secs(60);
static CACHE: Mutex<Option<(Instant, CompanionApps)>> = Mutex::new(None);

/// Esquemas permitidos para `open_deep_link`.
const SCHEMES: [&str; 2] = ["caesarapi", "caesardb"];

/// Valida que la URL sea un deep link permitido y devuelve su forma normalizada.
pub fn validate_deep_link(raw: &str) -> AppResult<String> {
    let u = url::Url::parse(raw.trim()).map_err(|e| AppError::Other(format!("URL no válida: {e}")))?;
    if !SCHEMES.contains(&u.scheme()) {
        return Err(AppError::Other("Solo se permiten enlaces caesarapi:// y caesardb://".into()));
    }
    Ok(u.to_string())
}

#[cfg(windows)]
fn scheme_registered(scheme: &str) -> bool {
    for hive in [r"HKCU\Software\Classes", "HKCR"] {
        let mut cmd = std::process::Command::new("reg");
        cmd.args(["query", &format!(r"{hive}\{scheme}")]);
        no_window(&mut cmd);
        if matches!(cmd.output(), Ok(o) if o.status.success()) {
            return true;
        }
    }
    false
}

#[cfg(target_os = "macos")]
fn scheme_registered(scheme: &str) -> bool {
    let app = if scheme == "caesarapi" { "Caesar API.app" } else { "CaesarDB.app" };
    let mut dirs = vec![std::path::PathBuf::from("/Applications")];
    if let Some(h) = dirs_home() {
        dirs.push(h.join("Applications"));
    }
    dirs.iter().any(|d| d.join(app).exists())
}

#[cfg(target_os = "macos")]
fn dirs_home() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME").map(std::path::PathBuf::from)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn scheme_registered(scheme: &str) -> bool {
    let mut cmd = std::process::Command::new("xdg-mime");
    cmd.args(["query", "default", &format!("x-scheme-handler/{scheme}")]);
    no_window(&mut cmd);
    matches!(cmd.output(), Ok(o) if o.status.success() && !String::from_utf8_lossy(&o.stdout).trim().is_empty())
}

fn detect() -> CompanionApps {
    CompanionApps { caesar_api: scheme_registered("caesarapi"), caesar_db: scheme_registered("caesardb") }
}

#[tauri::command]
pub async fn companion_apps(_state: State<'_, AppState>) -> AppResult<CompanionApps> {
    if let Some((at, v)) = CACHE.lock().ok().and_then(|g| g.clone()) {
        if at.elapsed() < TTL {
            return Ok(v);
        }
    }
    let v = run_blocking(|| Ok(detect())).await?;
    if let Ok(mut g) = CACHE.lock() {
        *g = Some((Instant::now(), v.clone()));
    }
    Ok(v)
}

/// Solo acepta `caesarapi://` y `caesardb://`.
#[tauri::command]
pub async fn open_deep_link(_state: State<'_, AppState>, url: String) -> AppResult<()> {
    let u = validate_deep_link(&url)?;
    run_blocking(move || {
        #[cfg(windows)]
        let mut cmd = {
            // rundll32 NO pasa por el parser de cmd.exe: `&`, `^` o `|` en la URL no pueden encadenar comandos.
            let mut c = std::process::Command::new("rundll32");
            c.args(["url.dll,FileProtocolHandler", &u]);
            c
        };
        #[cfg(target_os = "macos")]
        let mut cmd = {
            let mut c = std::process::Command::new("open");
            c.arg(&u);
            c
        };
        #[cfg(all(unix, not(target_os = "macos")))]
        let mut cmd = {
            let mut c = std::process::Command::new("xdg-open");
            c.arg(&u);
            c
        };
        no_window(&mut cmd);
        cmd.spawn().map_err(|e| AppError::Other(format!("No se pudo abrir el enlace: {e}")))?;
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acepta_solo_esquemas_propios() {
        assert!(validate_deep_link("caesarapi://request?method=GET&url=http%3A%2F%2Flocalhost").is_ok());
        assert!(validate_deep_link("caesardb://table/Users").is_ok());
        assert!(validate_deep_link("https://example.com").is_err());
        assert!(validate_deep_link("file:///etc/passwd").is_err());
        assert!(validate_deep_link("no es url").is_err());
    }
}
