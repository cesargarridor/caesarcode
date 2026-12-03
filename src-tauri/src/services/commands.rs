use tauri::ipc::Channel;
use tauri::State;

use super::{detect, ports, LogLine, RootedService, ServiceConfig, ServiceStatus};
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::util::run_blocking;

/// `root`: raíz del workspace (None = primaria).
#[tauri::command]
pub async fn services_load(state: State<'_, AppState>, root: Option<String>) -> AppResult<Vec<RootedService>> {
    let root = state.resolve_root(root.as_deref())?;
    let m = state.services.clone();
    run_blocking(move || {
        let cfgs = m.load_configs_for(&root)?;
        let root_s = root.to_string_lossy().into_owned();
        Ok(cfgs.into_iter().map(|cfg| RootedService { cfg, root: root_s.clone() }).collect())
    })
    .await
}

#[tauri::command]
pub async fn services_save(state: State<'_, AppState>, root: Option<String>, services: Vec<ServiceConfig>) -> AppResult<()> {
    let root = state.resolve_root(root.as_deref())?;
    let m = state.services.clone();
    run_blocking(move || m.save_configs_for(&root, services)).await
}

#[tauri::command]
pub async fn services_detect(state: State<'_, AppState>, root: Option<String>) -> AppResult<Vec<ServiceConfig>> {
    let root = state.resolve_root(root.as_deref())?;
    run_blocking(move || {
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "root".into());
        Ok(detect::detect(&root, &name))
    })
    .await
}

#[tauri::command]
pub async fn services_subscribe(
    state: State<'_, AppState>,
    on_log: Channel<Vec<LogLine>>,
    on_status: Channel<Vec<ServiceStatus>>,
) -> AppResult<()> {
    state.root()?;
    state.services.subscribe(
        Box::new(move |batch| on_log.send(batch).is_ok()),
        Box::new(move |st| on_status.send(st).is_ok()),
    );
    Ok(())
}

#[tauri::command]
pub async fn service_start(state: State<'_, AppState>, id: String) -> AppResult<()> {
    state.require_trusted()?;
    let m = state.services.clone();
    run_blocking(move || m.start(&id)).await
}

#[tauri::command]
pub async fn service_stop(state: State<'_, AppState>, id: String) -> AppResult<()> {
    let m = state.services.clone();
    run_blocking(move || m.stop_blocking(&id)).await
}

#[tauri::command]
pub async fn service_restart(state: State<'_, AppState>, id: String) -> AppResult<()> {
    state.require_trusted()?;
    let m = state.services.clone();
    run_blocking(move || m.restart(&id)).await
}

#[tauri::command]
pub async fn services_start_all(state: State<'_, AppState>) -> AppResult<()> {
    state.require_trusted()?;
    let m = state.services.clone();
    run_blocking(move || m.start_all()).await
}

#[tauri::command]
pub async fn services_stop_all(state: State<'_, AppState>) -> AppResult<()> {
    let m = state.services.clone();
    run_blocking(move || m.stop_all()).await
}

#[tauri::command]
pub async fn services_status(state: State<'_, AppState>) -> AppResult<Vec<ServiceStatus>> {
    Ok(state.services.statuses())
}

#[tauri::command]
pub async fn service_logs(state: State<'_, AppState>, id: Option<String>, limit: u32) -> AppResult<Vec<LogLine>> {
    Ok(state.services.logs(id.as_deref(), limit as usize))
}

#[tauri::command]
pub async fn service_clear_logs(state: State<'_, AppState>, id: Option<String>) -> AppResult<()> {
    state.services.clear_logs(id.as_deref());
    Ok(())
}

#[tauri::command]
pub async fn port_kill(state: State<'_, AppState>, port: u16) -> AppResult<Vec<u32>> {
    state.require_trusted()?;
    if port < 1024 {
        return Err(AppError::InvalidArgument("no se pueden cerrar procesos en puertos privilegiados (<1024)".into()));
    }
    let pids = run_blocking(move || Ok(ports::port_kill(port))).await?;
    // Refresca el estado de puertos/servicios sin esperar al siguiente ciclo.
    state.services.emit_status();
    Ok(pids)
}

// ---- Bloques 1-3 (stubs de la fase 0; los completa el paquete D) ----

#[tauri::command]
pub async fn compose_list(state: State<'_, AppState>, root: Option<String>) -> AppResult<Vec<super::compose::ComposeProject>> {
    // En una carpeta sin confianza no se invoca docker sobre archivos del proyecto.
    if !state.is_trusted() {
        return Ok(Vec::new());
    }
    let roots = match root.filter(|s| !s.is_empty()) {
        Some(r) => vec![state.resolve_root(Some(&r))?],
        None => state.roots()?,
    };
    run_blocking(move || Ok(super::compose::list(&roots))).await
}

/// `action`: start|stop|restart.
#[tauri::command]
pub async fn compose_action(state: State<'_, AppState>, file: String, service: String, action: String) -> AppResult<()> {
    state.require_trusted()?;
    // El archivo debe ser un compose dentro del workspace (evita ejecutar docker sobre rutas ajenas).
    let path = crate::util::paths::clean_canonicalize(std::path::Path::new(&file))
        .map_err(|_| AppError::InvalidArgument(format!("archivo compose no encontrado: {file}")))?;
    let roots = state.roots()?;
    if !roots.iter().any(|r| path.starts_with(r)) {
        return Err(AppError::OutsideWorkspace(file));
    }
    run_blocking(move || super::compose::run_action(&path, &service, &action)).await
}

#[tauri::command]
pub async fn profiles_detect(state: State<'_, AppState>, root: Option<String>) -> AppResult<super::profiles::ProfilesInfo> {
    let root = state.resolve_root(root.as_deref())?;
    run_blocking(move || Ok(super::profiles::detect(&root))).await
}

#[tauri::command]
pub async fn services_set_profiles(state: State<'_, AppState>, spring: Option<String>, aws: Option<String>) -> AppResult<()> {
    // Los nombres de perfil acaban en variables de entorno de procesos hijos: solo caracteres seguros.
    let ok = |v: &Option<String>| v.as_deref().is_none_or(|s| s.len() <= 100 && s.chars().all(|c| c.is_ascii_alphanumeric() || "_.,@-".contains(c)));
    if !ok(&spring) || !ok(&aws) {
        return Err(AppError::InvalidArgument("nombre de perfil no válido".into()));
    }
    state.services.set_profile_env(spring, aws);
    Ok(())
}
