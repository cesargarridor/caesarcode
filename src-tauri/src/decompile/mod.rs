//! Decompilador CFR para clases de jars (paquete A).
pub mod cfr;
pub mod jdt_uri;

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::util::run_blocking;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct DecompileStatus {
    pub java_found: bool,
    pub cfr_installed: bool,
    pub cfr_path: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Decompiled {
    /// Ruta ya concedida en `external_allow`.
    pub path: String,
    pub class_name: String,
    pub from_cache: bool,
}

fn status() -> DecompileStatus {
    let p = cfr::cfr_path();
    DecompileStatus {
        java_found: cfr::find_java().is_some(),
        cfr_installed: p.is_file(),
        cfr_path: p.to_string_lossy().into_owned(),
    }
}

#[tauri::command]
pub async fn decompile_status(_state: State<'_, AppState>) -> AppResult<DecompileStatus> {
    run_blocking(|| Ok(status())).await
}

/// Descarga cfr.jar.
#[tauri::command]
pub async fn decompile_install(_state: State<'_, AppState>) -> AppResult<DecompileStatus> {
    cfr::install().await?;
    run_blocking(|| Ok(status())).await
}

#[tauri::command]
pub async fn decompile_class(state: State<'_, AppState>, uri: String) -> AppResult<Decompiled> {
    state.require_trusted()?;
    let class = jdt_uri::parse_jdt_uri(&uri).ok_or_else(|| AppError::InvalidArgument(format!("URI no soportada: {uri}")))?;
    let (file, from_cache, fqcn) = run_blocking(move || {
        let jar = if class.jar_is_path && std::path::Path::new(&class.jar).is_file() {
            std::path::PathBuf::from(&class.jar)
        } else {
            let home = cfr::home_dir().unwrap_or_default();
            jdt_uri::find_jar_by_name(
                std::path::Path::new(&class.jar).file_name().and_then(|n| n.to_str()).unwrap_or(&class.jar),
                &home,
            )
            .ok_or_else(|| AppError::NotFound(format!("jar {}", class.jar)))?
        };
        let (p, cached) = cfr::decompile(&jar, &class.fqcn)?;
        Ok((p, cached, class.fqcn))
    })
    .await?;
    let granted = state.grant_external(&file)?;
    Ok(Decompiled { path: granted.to_string_lossy().into_owned(), class_name: fqcn, from_cache })
}
