use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use tauri::State;

use super::{action_label, build_exe, detect_build_tool, force_clean, quick_build_command, BuildAction, BuildInfo, build_command, check_module, maven_exe, parse_dependency_list, runtime_id, scan, MavenDependency, MavenProject, MavenRunRequest};
use crate::error::{AppError, AppResult};
use crate::run::RunStarted;
use crate::services::{ServiceConfig, ServiceKind, Tech};
use crate::state::AppState;
use crate::util::run_blocking;

/// Módulos Maven de una raíz (None = primaria). Solo lee poms: no ejecuta nada.
#[tauri::command]
pub async fn maven_scan(state: State<'_, AppState>, root: Option<String>) -> AppResult<MavenProject> {
    let root = state.resolve_root(root.as_deref())?;
    run_blocking(move || Ok(MavenProject { root: root.to_string_lossy().into_owned(), modules: scan(&root) })).await
}

/// JDK de la configuración de ejecución Spring del módulo (o, si no hay una exacta, la primera con JDK).
fn java_home_for(root: &Path, module: &str) -> Option<String> {
    let file = crate::run::store::load(root).ok()?;
    let with_home = |c: &&crate::run::RunConfig| c.java.as_ref().is_some_and(|j| j.java_home.as_deref().is_some_and(|h| !h.trim().is_empty()));
    let norm = |s: &str| s.replace('\\', "/").trim_matches('/').to_string();
    let exact = file.configs.iter().filter(with_home).find(|c| c.java.as_ref().is_some_and(|j| norm(&j.module) == norm(module)));
    exact.or_else(|| file.configs.iter().find(with_home)).and_then(|c| c.java.as_ref()?.java_home.clone())
}

/// Ejecuta `mvn <goals>` en el módulo como servicio efímero `maven:<módulo>` (logs en vivo, Stop desde la pestaña).
#[tauri::command]
pub async fn maven_run(state: State<'_, AppState>, req: MavenRunRequest, root: Option<String>) -> AppResult<RunStarted> {
    state.require_trusted()?;
    let root = state.resolve_root(root.as_deref())?;
    let m = state.services.clone();
    run_blocking(move || {
        check_module(&req.module)?;
        let module_dir = root.join(&req.module);
        if !module_dir.join("pom.xml").is_file() {
            return Err(AppError::NotFound(format!("pom.xml en '{}'", if req.module.is_empty() { "." } else { &req.module })));
        }
        let exe = maven_exe(&root, &module_dir)?;
        let command = build_command(&exe, &req)?;
        let name = module_dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "root".into());
        let goals = super::split_goals(&req.goals)?.into_iter().filter(|g| !g.starts_with('-')).collect::<Vec<_>>().join(" ");
        let label = format!("Maven: {name} [{goals}]");
        let mut env = std::collections::HashMap::new();
        if let Some(h) = java_home_for(&root, &req.module) {
            env.insert("JAVA_HOME".to_string(), h);
        }
        let cfg = ServiceConfig {
            id: runtime_id(&req.module),
            name: label.clone(),
            command: command.clone(),
            cwd: req.module.clone(),
            env,
            env_file: None,
            port: None,
            kind: ServiceKind::Maven,
            tech: Some(Tech::Other),
            framework: None,
        };
        let runtime_id = m.run_ephemeral_in(&root, cfg)?;
        Ok(RunStarted { runtime_id, label, command })
    })
    .await
}

/// Dependencias resueltas con `mvn dependency:list` (perezoso, puede tardar: descarga y hasta 3 min).
#[tauri::command]
pub async fn maven_resolve_deps(state: State<'_, AppState>, module: String, root: Option<String>) -> AppResult<Vec<MavenDependency>> {
    state.require_trusted()?;
    let root = state.resolve_root(root.as_deref())?;
    run_blocking(move || {
        check_module(&module)?;
        let dir = root.join(&module);
        let exe = maven_exe(&root, &dir)?;
        let out = std::env::temp_dir().join(format!("cc-mvn-deps-{}-{}.txt", std::process::id(), runtime_id(&module).replace(':', "_")));
        let _ = std::fs::remove_file(&out);
        let line = format!("{exe} -B -q dependency:list -DoutputFile=\"{}\" -DappendOutput=false", out.to_string_lossy());
        let mut cmd = if cfg!(windows) { let mut c = Command::new("cmd"); c.arg("/C"); c } else { let mut c = Command::new("sh"); c.arg("-c"); c };
        crate::util::proc::no_window(&mut cmd);
        cmd.arg(&line).current_dir(&dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        if let Some(h) = java_home_for(&root, &module) {
            cmd.env("JAVA_HOME", h);
        }
        let mut child = cmd.spawn().map_err(|e| AppError::Service(format!("no pude ejecutar Maven: {e}")))?;
        let t0 = Instant::now();
        let status = loop {
            if let Some(s) = child.try_wait()? {
                break s;
            }
            if t0.elapsed() > Duration::from_secs(180) {
                let _ = child.kill();
                return Err(AppError::Service("Maven tardó más de 3 minutos resolviendo dependencias".into()));
            }
            std::thread::sleep(Duration::from_millis(150));
        };
        let text = std::fs::read_to_string(&out).unwrap_or_default();
        let _ = std::fs::remove_file(&out);
        if !status.success() && text.is_empty() {
            return Err(AppError::Service("`mvn dependency:list` falló (¿sin conexión o pom inválido?)".into()));
        }
        Ok(parse_dependency_list(&text))
    })
    .await
}

/// Herramienta de build (Maven/Gradle, wrapper o global) de la carpeta de un módulo/servicio; `None` si no hay.
#[tauri::command]
pub async fn build_detect(state: State<'_, AppState>, module: String, root: Option<String>) -> AppResult<Option<BuildInfo>> {
    let root = state.resolve_root(root.as_deref())?;
    run_blocking(move || {
        check_module(&module)?;
        Ok(detect_build_tool(&root, &root.join(&module)))
    })
    .await
}

/// Acción rápida de build (Clean, Clean & Compile, Clean & Install, Build) como servicio efímero `build:<módulo>`.
/// `force`: borra `target/`/`build/` antes de lanzar la tarea (útil con archivos solo lectura); si algún archivo
/// sigue bloqueado devuelve error con las rutas en lugar de lanzar el build.
#[tauri::command]
pub async fn build_run(state: State<'_, AppState>, module: String, action: BuildAction, force: bool, root: Option<String>) -> AppResult<RunStarted> {
    state.require_trusted()?;
    let root = state.resolve_root(root.as_deref())?;
    let m = state.services.clone();
    run_blocking(move || {
        check_module(&module)?;
        let dir = root.join(&module);
        let info = detect_build_tool(&root, &dir).ok_or_else(|| AppError::NotFound(format!("pom.xml / build.gradle en '{}'", if module.is_empty() { "." } else { &module })))?;
        if force {
            if let Err(locked) = force_clean(&dir) {
                return Err(AppError::Service(format!(
                    "no pude borrar target/build: archivos bloqueados (¿un servicio o el IDE los usa?). Detén el servicio y reintenta:\n{}",
                    locked.join("\n")
                )));
            }
        }
        let exe = build_exe(&root, &dir, info.tool)?;
        let command = quick_build_command(&exe, info.tool, action);
        let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "root".into());
        let label = format!("{}: {name}", action_label(action));
        let mut env = std::collections::HashMap::new();
        if let Some(h) = java_home_for(&root, &module) {
            env.insert("JAVA_HOME".to_string(), h);
        }
        let cfg = ServiceConfig {
            id: runtime_id(&module).replacen("maven:", "build:", 1),
            name: label.clone(),
            command: command.clone(),
            cwd: module.clone(),
            env,
            env_file: None,
            port: None,
            kind: if info.tool == super::BuildTool::Maven { ServiceKind::Maven } else { ServiceKind::Gradle },
            tech: Some(Tech::Other),
            framework: None,
        };
        let runtime_id = m.run_ephemeral_in(&root, cfg)?;
        Ok(RunStarted { runtime_id, label, command })
    })
    .await
}
