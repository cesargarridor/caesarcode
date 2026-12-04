use std::path::{Path, PathBuf};

use tauri::State;

use super::resolve::{self, SystemProbe};
use super::{java, store, templates, to_service_config, ResolvedRun, RunConfig, RunConfigFile, RunStarted, RunTarget, RunTemplate};
use crate::error::{AppError, AppResult};
use crate::services::config::bad_cwd;
use crate::services::{detect, ServiceConfig, ServiceKind, Tech};
use crate::state::AppState;
use crate::util::run_blocking;

fn kind_for_ext(path: &Path) -> (ServiceKind, Tech) {
    match path.extension().map(|e| e.to_string_lossy().to_lowercase()).as_deref() {
        Some("py") => (ServiceKind::Python, Tech::Python),
        Some("ts" | "mts" | "cts" | "js" | "mjs" | "cjs") => (ServiceKind::Node, Tech::Node),
        Some("go") => (ServiceKind::Go, Tech::Go),
        Some("rs") => (ServiceKind::Rust, Tech::Rust),
        Some("java") => (ServiceKind::Java, Tech::Other),
        _ => (ServiceKind::Shell, Tech::Other),
    }
}

fn check_relative(cfg: &ServiceConfig) -> AppResult<()> {
    if cfg.command.trim().is_empty() {
        return Err(AppError::InvalidArgument("comando vacío".into()));
    }
    if bad_cwd(&cfg.cwd) || cfg.env_file.as_deref().is_some_and(bad_cwd) {
        return Err(AppError::InvalidArgument("cwd/envFile deben ser relativos al workspace".into()));
    }
    Ok(())
}

/// Trabajo lento pendiente para completar el comando (compilar con Maven/Gradle y resolver el classpath).
#[derive(Clone)]
pub enum Heavy {
    /// Configuración Spring Boot estilo IntelliJ.
    Java { c: Box<RunConfig>, j: Box<java::JavaRun> },
    /// Spring autodetectado: si no hay main reconocible o Maven falla, se conserva el comando detectado.
    Spring,
}

/// Completa el comando de un servicio preparado por [`target_prepare`]. Bloquea (Maven): fuera del hilo async.
pub fn finish_heavy(root: &Path, mut cfg: ServiceConfig, heavy: &Heavy, prep: &mut java::Prep) -> AppResult<ServiceConfig> {
    match heavy {
        Heavy::Java { c, j } => cfg.command = java::build_command_logged(root, c, j, prep)?,
        Heavy::Spring => match java::detected_spring_command_logged(root, &cfg, prep) {
            Some(Ok(cmd)) => cfg.command = cmd,
            Some(Err(e)) => {
                (prep.log)(&format!("[CaesarCode] no pude resolver el classpath ({}); pruebo con el comando detectado: {}", e.to_string().lines().next().unwrap_or(""), cfg.command));
            }
            None => (prep.log)(&format!("[CaesarCode] no encuentro la clase main del módulo; uso el comando detectado: {}", cfg.command)),
        },
    }
    check_relative(&cfg)?;
    Ok(cfg)
}

/// Convierte un objetivo de Run en el servicio efímero a lanzar y su etiqueta (resolviendo Maven de forma síncrona).
pub fn target_to_service(root: &Path, target: RunTarget) -> AppResult<(ServiceConfig, String)> {
    let (cfg, label, heavy) = target_prepare(root, target)?;
    match heavy {
        None => Ok((cfg, label)),
        Some(h) => {
            let env = cfg.env.clone();
            let cfg = finish_heavy(root, cfg, &h, &mut java::Prep { env: &env, log: &mut |_| {}, cancelled: &|| false })?;
            Ok((cfg, label))
        }
    }
}

/// Parte barata de `target_to_service`: valida y devuelve el servicio con un comando provisional y,
/// si hace falta trabajo lento (Maven), qué hacer después. Los errores de validación salen ya.
pub fn target_prepare(root: &Path, target: RunTarget) -> AppResult<(ServiceConfig, String, Option<Heavy>)> {
    match target {
        RunTarget::File { path } => {
            let file = PathBuf::from(&path);
            let runners = store::load(root)?.file_runners;
            let r = resolve::resolve_file(root, &file, &runners, &SystemProbe)?;
            let abs = crate::util::paths::ensure_in_workspace(root, &file)?;
            let (kind, tech) = kind_for_ext(&abs);
            let cfg = ServiceConfig {
                id: resolve::runtime_id(root, &abs),
                name: abs.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                command: r.command,
                cwd: r.cwd,
                env: Default::default(),
                env_file: None,
                port: None,
                kind,
                tech: Some(tech),
                framework: None,
            };
            Ok((cfg, r.label, None))
        }
        RunTarget::Config { id } => {
            let file = store::load(root)?;
            let c = file
                .configs
                .iter()
                .find(|c| c.id == id)
                .ok_or_else(|| AppError::NotFound(format!("configuración {id}")))?;
            let mut cfg = to_service_config(c);
            let mut heavy = None;
            if let Some(j) = &c.java {
                // Estilo IntelliJ: compila con Maven, resuelve el classpath y arranca `java -cp … Main` (fase lenta).
                java::validate(j)?;
                heavy = Some(Heavy::Java { c: Box::new(c.clone()), j: Box::new(j.clone()) });
                if let Some(h) = j.java_home.as_deref().filter(|h| !h.trim().is_empty()) {
                    cfg.env.insert("JAVA_HOME".into(), h.to_string());
                }
            }
            if let Some(p) = &c.python {
                let (command, env) = super::python::build(root, c, p)?;
                cfg.command = command;
                for (k, v) in env {
                    cfg.env.entry(k).or_insert(v); // las variables del usuario mandan
                }
            }
            check_relative(&cfg)?;
            Ok((cfg, c.name.clone(), heavy))
        }
        RunTarget::Detected { mut service } => {
            let base = service.id.strip_prefix("auto:").unwrap_or(&service.id).to_string();
            if base.trim().is_empty() || base.contains(':') {
                return Err(AppError::InvalidArgument(format!("id inválido: {}", service.id)));
            }
            service.id = format!("auto:{base}");
            if service.framework.as_deref() == Some("aws-lambda") {
                let (command, env) = super::python::lambda_detected(root, &service)?;
                service.command = command;
                for (k, v) in env {
                    service.env.entry(k).or_insert(v);
                }
            }
            // Spring detectado: igual que IntelliJ (compila el módulo, resuelve el classpath y `java -cp … Main`).
            let heavy = (service.framework.as_deref() == Some("spring-boot") && matches!(service.kind, crate::services::ServiceKind::Maven | crate::services::ServiceKind::Gradle)).then_some(Heavy::Spring);
            check_relative(&service)?;
            let label = service.name.clone();
            Ok((service, label, heavy))
        }
    }
}

/// Archivo de evento de una Lambda (`.caesar/lambda-events/<nombre>.json`); se crea con `{}` si no existe.
#[tauri::command]
pub async fn run_lambda_event(state: State<'_, AppState>, root: Option<String>, name: String) -> AppResult<String> {
    let root = state.resolve_root(root.as_deref())?;
    run_blocking(move || Ok(super::python::event_file(&root, &name)?.to_string_lossy().into_owned())).await
}

/// Intérpretes de Python (venvs del workspace y del sistema) para el formulario.
#[tauri::command]
pub async fn run_python_inspect(state: State<'_, AppState>, root: Option<String>) -> AppResult<super::python::PythonInspect> {
    let root = state.resolve_root(root.as_deref())?;
    run_blocking(move || Ok(super::python::inspect(&root))).await
}

/// JDKs instalados, módulos Maven y clases `main` del workspace (para el formulario de Spring Boot).
#[tauri::command]
pub async fn run_java_inspect(state: State<'_, AppState>, root: Option<String>) -> AppResult<super::java::JavaInspect> {
    let root = state.resolve_root(root.as_deref())?;
    run_blocking(move || Ok(super::java::inspect(&root))).await
}

/// `root`: raíz del workspace (None = primaria).
#[tauri::command]
pub async fn run_configs_load(state: State<'_, AppState>, root: Option<String>) -> AppResult<RunConfigFile> {
    let root = state.resolve_root(root.as_deref())?;
    run_blocking(move || store::load(&root)).await
}

#[tauri::command]
pub async fn run_configs_save(state: State<'_, AppState>, root: Option<String>, file: RunConfigFile) -> AppResult<()> {
    let root = state.resolve_root(root.as_deref())?;
    run_blocking(move || store::save(&root, &file)).await
}

#[tauri::command]
pub async fn run_templates() -> AppResult<Vec<RunTemplate>> {
    Ok(templates::templates())
}

#[tauri::command]
pub async fn run_detect(state: State<'_, AppState>, root: Option<String>) -> AppResult<Vec<ServiceConfig>> {
    let root = state.resolve_root(root.as_deref())?;
    run_blocking(move || {
        let name = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "root".into());
        Ok(detect::detect(&root, &name))
    })
    .await
}

/// El archivo se resuelve con la config (`file_runners`) y la raíz que lo contiene.
#[tauri::command]
pub async fn run_resolve_file(state: State<'_, AppState>, path: String) -> AppResult<ResolvedRun> {
    let root = owner_root(&state, &path)?;
    run_blocking(move || {
        let runners = store::load(&root)?.file_runners;
        resolve::resolve_file(&root, Path::new(&path), &runners, &SystemProbe)
    })
    .await
}

/// Raíz del workspace que contiene `path` (el archivo puede no existir aún).
fn owner_root(state: &AppState, path: &str) -> AppResult<PathBuf> {
    Ok(crate::util::paths::ensure_in_roots(&state.roots()?, Path::new(path))?.1)
}

/// `root`: raíz de la config/servicio detectado (None = primaria); un objetivo `File` usa la raíz del archivo
/// y su cwd por defecto es esa raíz.
#[tauri::command]
pub async fn run_start(state: State<'_, AppState>, target: RunTarget, root: Option<String>) -> AppResult<RunStarted> {
    state.require_trusted()?;
    let root = match &target {
        RunTarget::File { path } => owner_root(&state, path)?,
        _ => state.resolve_root(root.as_deref())?,
    };
    let m = state.services.clone();
    run_blocking(move || {
        let (cfg, label, heavy) = target_prepare(&root, target)?;
        let command = cfg.command.clone();
        let runtime_id = match heavy {
            // Rápido: el servicio nace ya (Starting) y Maven/Gradle corre dentro, con su salida en Logs.
            Some(h) => {
                let r2 = root.clone();
                let base = cfg.clone();
                m.run_ephemeral_staged(&root, cfg, move |env, log, cancelled| finish_heavy(&r2, base, &h, &mut java::Prep { env, log, cancelled }))?
            }
            None => m.run_ephemeral_in(&root, cfg)?,
        };
        Ok(RunStarted { runtime_id, label, command })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run::{RunConfig, RunKind};

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cc-runcmd-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::canonicalize(&d).unwrap()
    }

    #[test]
    fn targets_become_prefixed_services() {
        let d = tmp("t");
        std::fs::write(d.join("a b.js"), "").unwrap();
        let (c, label) = target_to_service(&d, RunTarget::File { path: d.join("a b.js").to_string_lossy().into_owned() }).unwrap();
        assert_eq!(c.id, "file:a b.js");
        assert_eq!(label, "Run: a b.js");
        assert!(c.command.starts_with("node "));

        let file = RunConfigFile {
            configs: vec![RunConfig {
                id: "api".into(),
                name: "API".into(),
                kind: RunKind::Node,
                cwd: String::new(),
                command: "npm".into(),
                args: "run dev".into(),
                env: Default::default(),
                env_file: None,
                port: Some(3000),
                show_in_services: true,
                java: None,
                python: None,
                detected_id: None,
            }],
            ..Default::default()
        };
        store::save(&d, &file).unwrap();
        let (c, label) = target_to_service(&d, RunTarget::Config { id: "api".into() }).unwrap();
        assert_eq!((c.id.as_str(), c.command.as_str(), label.as_str()), ("run:api", "npm run dev", "API"));
        assert!(target_to_service(&d, RunTarget::Config { id: "nope".into() }).is_err());

        let svc = |id: &str, cwd: &str| ServiceConfig {
            id: id.into(),
            name: "n".into(),
            command: "x".into(),
            cwd: cwd.into(),
            env: Default::default(),
            env_file: None,
            port: None,
            kind: ServiceKind::Custom,
            tech: None,
            framework: None,
        };
        let (c, _) = target_to_service(&d, RunTarget::Detected { service: svc("web", "web") }).unwrap();
        assert_eq!(c.id, "auto:web");
        assert!(target_to_service(&d, RunTarget::Detected { service: svc("web", "../x") }).is_err());
        assert!(target_to_service(&d, RunTarget::Detected { service: svc("w:eb", "") }).is_err());
    }
}
