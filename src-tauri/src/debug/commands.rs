//! Comandos Tauri del depurador. TODOS empiezan por `guard(&state)?` (Workspace Trust): depurar es
//! ejecutar código, y evaluar expresiones también.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{json, Value};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};

use super::adapters::{detect_all, AdapterSpec, Transport};
use super::install::{self, Emit, InstallProgress};
use super::launch::{plan_java, plan_node, plan_python, LaunchOpts, LaunchPlan};
use super::manager::{pick_free_port, Begin, Control};
use super::{AdapterInfo, BreakpointStatus, DebugEvent, DebugStarted, ExceptionFilter, FileBreakpoints, SessionInfo, SourceBp};
use crate::error::{AppError, AppResult};
use crate::run::commands::target_to_service;
use crate::run::RunTarget;
use crate::services::{ServiceConfig, ServiceKind};
use crate::state::AppState;
use crate::util::paths::ensure_in_roots;
use crate::util::run_blocking;

fn guard(state: &AppState) -> AppResult<()> {
    state.require_trusted()
}

fn dbg(e: String) -> AppError {
    AppError::Debug(e)
}

fn yes() -> bool {
    true
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct DebugStartRequest {
    pub target: RunTarget,
    #[serde(default)]
    pub root: Option<String>,
    #[serde(default)]
    pub adapter_id: Option<String>,
    #[serde(default)]
    pub stop_on_entry: bool,
    #[serde(default = "yes")]
    pub just_my_code: bool,
    #[serde(default)]
    pub breakpoints: Vec<FileBreakpoints>,
    #[serde(default)]
    pub exception_filters: Vec<ExceptionFilter>,
}

/// Adaptador que corresponde a un servicio según su tecnología.
fn adapter_for_kind(kind: ServiceKind) -> Option<&'static str> {
    match kind {
        ServiceKind::Python => Some("python"),
        ServiceKind::Node => Some("node"),
        ServiceKind::Java | ServiceKind::Maven | ServiceKind::Gradle => Some("java"),
        _ => None,
    }
}

fn load_env(cfg: &ServiceConfig, cwd: &Path) -> HashMap<String, String> {
    let mut env = HashMap::new();
    if let Some(ef) = cfg.env_file.as_deref().filter(|s| !s.trim().is_empty()) {
        if let Ok(iter) = dotenvy::from_path_iter(cwd.join(ef)) {
            for (k, v) in iter.flatten() {
                env.insert(k, v);
            }
        }
    }
    env.extend(cfg.env.clone());
    env
}

fn build_plan(adapter: &str, command: &str, opts: &LaunchOpts) -> Result<LaunchPlan, String> {
    match adapter {
        "python" => plan_python(command, opts),
        "node" => plan_node(command, opts),
        "java" => plan_java(command, opts, pick_free_port()?),
        other => Err(format!("adaptador desconocido: {other}")),
    }
}

/// Raíz del workspace a la que pertenece el objetivo.
fn root_of(state: &AppState, target: &RunTarget, root: Option<&str>) -> AppResult<PathBuf> {
    match target {
        RunTarget::File { path } => Ok(ensure_in_roots(&state.roots()?, Path::new(path))?.1),
        _ => state.resolve_root(root),
    }
}

fn valid_files(state: &AppState, files: Vec<FileBreakpoints>) -> Vec<FileBreakpoints> {
    let roots = state.roots().unwrap_or_default();
    files
        .into_iter()
        .filter_map(|f| {
            let (p, _) = ensure_in_roots(&roots, Path::new(&f.path)).ok()?;
            Some(FileBreakpoints { path: p.to_string_lossy().into_owned(), breakpoints: f.breakpoints })
        })
        .collect()
}

#[tauri::command]
pub async fn debug_subscribe(state: State<'_, AppState>, on_event: Channel<DebugEvent>) -> AppResult<()> {
    guard(&state)?;
    state.debug.set_sink(Box::new(move |ev| on_event.send(ev).is_ok()));
    Ok(())
}

#[tauri::command]
pub async fn debug_adapters(app: AppHandle, state: State<'_, AppState>, root: Option<String>) -> AppResult<Vec<AdapterInfo>> {
    guard(&state)?;
    let root = state.resolve_root(root.as_deref())?;
    let data = crate::projects::commands::data_dir(&app);
    run_blocking(move || Ok(detect_all(&root, Some(&data)).into_iter().map(|d| d.info).collect())).await
}

/// Arranca (o reutiliza) jdtls con java-debug y devuelve el puerto DAP de `vscode.java.startDebugSession`.
async fn jdtls_debug_port(state: &State<'_, AppState>, root: &Path, data: &Path) -> Result<u16, String> {
    use crate::lsp::manager::Ensured;
    let client = match state.lsp.ensure_client(root, "java", data).await {
        Ensured::Client(c) => c,
        Ensured::Unavailable(st) => {
            return Err(format!("jdtls no está disponible: {}", st.message.unwrap_or_else(|| "no se pudo arrancar".into())));
        }
    };
    client.wait_ready(std::time::Duration::from_secs(120)).await?;
    let v = client
        .execute_command("vscode.java.startDebugSession", Vec::new(), std::time::Duration::from_secs(60))
        .await
        .map_err(|e| format!("jdtls no cargó java-debug ({e}). Instálalo desde «Adaptadores de depuración» y reinicia el servidor de Java"))?;
    v.as_u64()
        .and_then(|p| u16::try_from(p).ok())
        .filter(|p| *p > 0)
        .ok_or_else(|| format!("jdtls devolvió un puerto de depuración no válido: {v}"))
}

/// Instala un adaptador en `<datos>/debug-adapters/` con progreso. Al acabar, si era Java, reinicia jdtls
/// para que cargue el bundle nuevo.
#[tauri::command]
pub async fn debug_install_adapter(
    app: AppHandle,
    state: State<'_, AppState>,
    adapter: String,
    on_progress: Channel<InstallProgress>,
) -> AppResult<String> {
    guard(&state)?;
    let data = crate::projects::commands::data_dir(&app);
    let emit: Emit = std::sync::Arc::new(move |p| {
        let _ = on_progress.send(p);
    });
    let msg = install::install(&adapter, &data, &emit).await.map_err(dbg)?;
    if adapter == "java" {
        let clients = state.lsp.restart("java").await;
        crate::lsp::manager::LspManager::shutdown_clients(clients, std::time::Duration::from_secs(3)).await;
    }
    Ok(msg)
}

#[tauri::command]
pub async fn debug_status(state: State<'_, AppState>) -> AppResult<Vec<SessionInfo>> {
    guard(&state)?;
    Ok(state.debug.infos())
}

#[tauri::command]
pub async fn debug_start(app: AppHandle, state: State<'_, AppState>, request: DebugStartRequest) -> AppResult<DebugStarted> {
    guard(&state)?;
    let root = root_of(&state, &request.target, request.root.as_deref())?;
    let data = crate::projects::commands::data_dir(&app);
    let target = request.target;
    let wanted = request.adapter_id.clone();
    let (stop_on_entry, just_my_code) = (request.stop_on_entry, request.just_my_code);
    let files = valid_files(&state, request.breakpoints);

    // Todo lo bloqueante (resolver el objetivo, buscar adaptadores) fuera del runtime async.
    let data_after = data.clone();
    let root2 = root.clone();
    let (cfg, label, cwd, env, spec, plan) = run_blocking(move || {
        let (cfg, label) = target_to_service(&root2, target)?;
        let cwd = if cfg.cwd.is_empty() { root2.clone() } else { root2.join(&cfg.cwd) };
        let env = load_env(&cfg, &cwd);
        let adapter = match wanted.as_deref() {
            Some(a) => a.to_string(),
            None => adapter_for_kind(cfg.kind)
                .ok_or_else(|| AppError::Debug(format!("«{label}» no se puede depurar todavía: solo Python, Node/TypeScript y Java/Spring")))?
                .to_string(),
        };
        let found = detect_all(&root2, Some(&data))
            .into_iter()
            .find(|d| d.info.id == adapter)
            .ok_or_else(|| AppError::Debug(format!("adaptador desconocido: {adapter}")))?;
        let Some(spec) = found.spec else {
            return Err(AppError::Debug(format!(
                "{} no está disponible ({}). Cómo instalarlo: {}",
                found.info.name,
                found.info.detail.unwrap_or_default(),
                found.info.install
            )));
        };
        let opts = LaunchOpts { name: &label, cwd: &cwd, env: &env, stop_on_entry, just_my_code };
        let plan = build_plan(&adapter, &cfg.command, &opts).map_err(AppError::Debug)?;
        Ok((cfg, label, cwd, env, spec, plan))
    })
    .await?;
    let _ = env;

    state.debug.replace_all_breakpoints(files, request.exception_filters);
    start_with(&state, &root, &data_after, cfg, label, cwd, spec, plan).await
}

async fn start_with(
    state: &State<'_, AppState>,
    root: &Path,
    data: &Path,
    cfg: ServiceConfig,
    label: String,
    cwd: PathBuf,
    mut spec: AdapterSpec,
    plan: LaunchPlan,
) -> AppResult<DebugStarted> {
    // java-debug vive dentro de jdtls: se le pide un puerto DAP y luego nos conectamos a él.
    if spec.transport == Transport::Jdtls {
        spec.transport = Transport::Connect(jdtls_debug_port(state, root, data).await.map_err(dbg)?);
    }
    // Java: la app arranca como servicio de Run con JDWP abierto y el depurador se adjunta.
    let mut service_id = None;
    if let Some(cmd) = plan.pre_run.clone() {
        let mut svc = cfg.clone();
        svc.command = cmd;
        let (m, r) = (state.services.clone(), root.to_path_buf());
        service_id = Some(run_blocking(move || m.run_ephemeral_in(&r, svc)).await?);
    }
    let sid = state.debug.new_session_id();
    let stop_service = |state: &State<'_, AppState>, id: Option<String>| {
        if let Some(id) = id {
            let m = state.services.clone();
            tokio::spawn(async move {
                let _ = run_blocking(move || m.stop_blocking(&id)).await;
            });
        }
    };
    let (client, tcp) = match state.debug.spawn_adapter(&sid, &spec, &cwd).await {
        Ok(x) => x,
        Err(e) => {
            stop_service(state, service_id);
            return Err(dbg(e));
        }
    };
    let b = Begin {
        sid: sid.clone(),
        client,
        name: label.clone(),
        adapter: plan.adapter_id.to_string(),
        parent: None,
        tcp,
        request: plan.request.to_string(),
        arguments: plan.arguments,
        attach_port: plan.attach_port,
        service_id: service_id.clone(),
    };
    if let Err(e) = state.debug.begin(b).await {
        stop_service(state, service_id);
        return Err(dbg(e));
    }
    Ok(DebugStarted { session_id: sid, label, adapter: plan.adapter_id.to_string(), command: cfg.command })
}

#[tauri::command]
pub async fn debug_stop(state: State<'_, AppState>, session_id: String) -> AppResult<()> {
    guard(&state)?;
    let debug = state.debug.clone();
    let services = debug.stop(&session_id).await;
    for id in services {
        let m = state.services.clone();
        let _ = run_blocking(move || m.stop_blocking(&id)).await;
    }
    Ok(())
}

#[tauri::command]
pub async fn debug_set_breakpoints(state: State<'_, AppState>, path: String, breakpoints: Vec<SourceBp>) -> AppResult<Vec<BreakpointStatus>> {
    guard(&state)?;
    let roots = state.roots()?;
    let (p, _) = ensure_in_roots(&roots, Path::new(&path))?;
    Ok(state.debug.set_breakpoints(&p.to_string_lossy(), breakpoints).await)
}

#[tauri::command]
pub async fn debug_set_exception_breakpoints(state: State<'_, AppState>, filters: Vec<ExceptionFilter>) -> AppResult<()> {
    guard(&state)?;
    state.debug.set_exception_filters(filters).await;
    Ok(())
}

#[tauri::command]
pub async fn debug_control(
    state: State<'_, AppState>,
    session_id: String,
    action: Control,
    thread_id: Option<i64>,
    frame_id: Option<i64>,
) -> AppResult<()> {
    guard(&state)?;
    state.debug.control(&session_id, action, thread_id, frame_id).await.map_err(dbg)
}

#[tauri::command]
pub async fn debug_run_to_cursor(
    state: State<'_, AppState>,
    session_id: String,
    path: String,
    line: u32,
    thread_id: Option<i64>,
) -> AppResult<()> {
    guard(&state)?;
    let (p, _) = ensure_in_roots(&state.roots()?, Path::new(&path))?;
    state.debug.run_to_cursor(&session_id, &p.to_string_lossy(), line, thread_id).await.map_err(dbg)
}

#[tauri::command]
pub async fn debug_threads(state: State<'_, AppState>, session_id: String) -> AppResult<Value> {
    guard(&state)?;
    state.debug.call(&session_id, "threads", json!({})).await.map_err(dbg)
}

#[tauri::command]
pub async fn debug_stack_trace(state: State<'_, AppState>, session_id: String, thread_id: i64, levels: Option<u32>) -> AppResult<Value> {
    guard(&state)?;
    let args = json!({ "threadId": thread_id, "startFrame": 0, "levels": levels.unwrap_or(50) });
    state.debug.call(&session_id, "stackTrace", args).await.map_err(dbg)
}

#[tauri::command]
pub async fn debug_scopes(state: State<'_, AppState>, session_id: String, frame_id: i64) -> AppResult<Value> {
    guard(&state)?;
    state.debug.call(&session_id, "scopes", json!({ "frameId": frame_id })).await.map_err(dbg)
}

#[tauri::command]
pub async fn debug_variables(state: State<'_, AppState>, session_id: String, variables_reference: i64) -> AppResult<Value> {
    guard(&state)?;
    state.debug.call(&session_id, "variables", json!({ "variablesReference": variables_reference })).await.map_err(dbg)
}

#[tauri::command]
pub async fn debug_set_variable(
    state: State<'_, AppState>,
    session_id: String,
    variables_reference: i64,
    name: String,
    value: String,
) -> AppResult<Value> {
    guard(&state)?;
    if !state.debug.supports(&session_id, "supportsSetVariable") {
        return Err(AppError::Debug("el adaptador no permite editar variables".into()));
    }
    let args = json!({ "variablesReference": variables_reference, "name": name, "value": value });
    state.debug.call(&session_id, "setVariable", args).await.map_err(dbg)
}

#[tauri::command]
pub async fn debug_evaluate(
    state: State<'_, AppState>,
    session_id: String,
    frame_id: Option<i64>,
    expression: String,
    context: Option<String>,
) -> AppResult<Value> {
    guard(&state)?;
    let mut args = json!({ "expression": expression, "context": context.unwrap_or_else(|| "repl".into()) });
    if let Some(f) = frame_id {
        args["frameId"] = json!(f);
    }
    state.debug.call(&session_id, "evaluate", args).await.map_err(dbg)
}

#[tauri::command]
pub async fn debug_exception_info(state: State<'_, AppState>, session_id: String, thread_id: i64) -> AppResult<Value> {
    guard(&state)?;
    state.debug.call(&session_id, "exceptionInfo", json!({ "threadId": thread_id })).await.map_err(dbg)
}

/// Contenido de una fuente sin archivo en disco (`sourceReference` > 0).
#[tauri::command]
pub async fn debug_source(state: State<'_, AppState>, session_id: String, source_reference: i64) -> AppResult<Value> {
    guard(&state)?;
    let args = json!({ "sourceReference": source_reference, "source": { "sourceReference": source_reference } });
    state.debug.call(&session_id, "source", args).await.map_err(dbg)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cada comando del depurador debe cerrar el paso con Workspace Trust ANTES de hacer nada.
    #[test]
    fn every_debug_command_is_trust_guarded() {
        let src = include_str!("commands.rs");
        let prod = &src[..src.find("#[cfg(test)]").unwrap()];
        let mut seen = 0;
        for chunk in prod.split("#[tauri::command]").skip(1) {
            let name = chunk.split("fn ").nth(1).unwrap().split('(').next().unwrap();
            let body = &chunk[chunk.find('{').unwrap()..];
            let first_stmt = body.lines().skip(1).find(|l| !l.trim().is_empty()).unwrap().trim();
            assert!(first_stmt.starts_with("guard(&state)?;") || chunk.contains("guard(&state)?;"), "{name} sin guard");
            // El guard va antes de cualquier otra cosa que no sea una declaración de lectura de argumentos.
            let guard_at = chunk.find("guard(&state)?;").unwrap_or_else(|| panic!("{name} sin guard"));
            for forbidden in ["state.debug.", "run_blocking(", "state.roots()", "state.services"] {
                if let Some(i) = chunk.find(forbidden) {
                    assert!(guard_at < i, "{name}: «{forbidden}» antes del guard");
                }
            }
            seen += 1;
        }
        assert!(seen >= 15, "esperaba todos los comandos, vi {seen}");
    }

    #[test]
    fn guard_rejects_untrusted_workspace() {
        let state = AppState::new();
        assert!(matches!(guard(&state), Err(AppError::Untrusted(_))));
    }

    #[test]
    fn adapters_follow_service_kind() {
        assert_eq!(adapter_for_kind(ServiceKind::Python), Some("python"));
        assert_eq!(adapter_for_kind(ServiceKind::Node), Some("node"));
        assert_eq!(adapter_for_kind(ServiceKind::Java), Some("java"));
        assert_eq!(adapter_for_kind(ServiceKind::Maven), Some("java"));
        assert_eq!(adapter_for_kind(ServiceKind::Gradle), Some("java"));
        assert_eq!(adapter_for_kind(ServiceKind::Go), None);
    }

    #[test]
    fn env_file_is_overridden_by_explicit_env() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(".env"), "A=file\nB=file\n").unwrap();
        let cfg = ServiceConfig {
            id: "x".into(),
            name: "x".into(),
            command: "x".into(),
            cwd: String::new(),
            env: [("B".to_string(), "env".to_string())].into(),
            env_file: Some(".env".into()),
            port: None,
            kind: ServiceKind::Python,
            tech: None,
            framework: None,
        };
        let env = load_env(&cfg, d.path());
        assert_eq!((env["A"].as_str(), env["B"].as_str()), ("file", "env"));
    }
}
