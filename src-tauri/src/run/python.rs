//! Python "al estilo PyCharm": intérprete + script/módulo + parámetros + perfil/región de AWS +
//! PYTHONPATH (content/source roots). Se traduce a un comando `python script.py …` y a variables de entorno.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use super::RunConfig;
use crate::error::{AppError, AppResult};
use crate::services::config::bad_cwd;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum PyTarget {
    #[default]
    Script,
    Module,
    /// AWS Lambda: `lambda_runner.py` carga el archivo y ejecuta el handler con `event`/`context` simulados.
    Lambda,
}

static RUNNER_DIR: OnceLock<PathBuf> = OnceLock::new();
const RUNNER_SRC: &str = include_str!("../../runners/lambda_runner.py");

/// Carpeta de datos de la app donde vive `runners/lambda_runner.py` (se llama una vez al arrancar).
pub fn set_runner_dir(dir: PathBuf) {
    let _ = RUNNER_DIR.set(dir);
}

/// Escribe (si cambió) y devuelve la ruta del runner. Sin carpeta de app, usa `<root>/.caesar/runners`.
fn ensure_runner(root: &Path) -> AppResult<PathBuf> {
    let dir = RUNNER_DIR.get().cloned().unwrap_or_else(|| root.join(".caesar").join("runners"));
    std::fs::create_dir_all(&dir)?;
    let p = dir.join("lambda_runner.py");
    if std::fs::read_to_string(&p).map(|s| s != RUNNER_SRC).unwrap_or(true) {
        std::fs::write(&p, RUNNER_SRC)?;
    }
    Ok(p)
}

/// Evento de prueba de una Lambda: `.caesar/lambda-events/<nombre>.json` (se crea con `{}` si falta).
pub fn event_file(root: &Path, name: &str) -> AppResult<PathBuf> {
    let safe: String = name.chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '_' }).collect();
    if safe.is_empty() || safe.starts_with('.') {
        return Err(AppError::InvalidArgument("nombre de Lambda inválido".into()));
    }
    let dir = root.join(".caesar").join("lambda-events");
    std::fs::create_dir_all(&dir)?;
    let p = dir.join(format!("{safe}.json"));
    if !p.exists() {
        std::fs::write(&p, "{}\n")?;
    }
    Ok(p)
}

fn yes() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PythonRun {
    /// Ruta al ejecutable de Python. None = el `.venv` más cercano o `python` del PATH.
    #[serde(default)]
    pub interpreter: Option<String>,
    #[serde(default)]
    pub target_type: PyTarget,
    /// Script (relativo al workspace) o nombre de módulo (`pkg.mod`).
    #[serde(default)]
    pub target: String,
    /// Lambda: nombre de la función handler.
    #[serde(default)]
    pub handler: String,
    /// Perfil de credenciales de AWS (`AWS_PROFILE`); vacío = ninguno.
    #[serde(default)]
    pub aws_profile: String,
    /// Región (`AWS_REGION` y `AWS_DEFAULT_REGION`); vacío = ninguna.
    #[serde(default)]
    pub aws_region: String,
    /// Añade la raíz del workspace al PYTHONPATH.
    #[serde(default = "yes")]
    pub add_content_roots: bool,
    /// Añade la carpeta de trabajo al PYTHONPATH.
    #[serde(default = "yes")]
    pub add_source_roots: bool,
}

impl Default for PythonRun {
    fn default() -> Self {
        Self {
            interpreter: None,
            target_type: PyTarget::Script,
            target: String::new(),
            handler: String::new(),
            aws_profile: String::new(),
            aws_region: String::new(),
            add_content_roots: true,
            add_source_roots: true,
        }
    }
}

fn plain(s: &str) -> bool {
    s.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '@' | '/' | ':'))
}

pub fn validate(p: &PythonRun) -> AppResult<()> {
    let t = p.target.trim();
    if t.is_empty() {
        return Err(AppError::InvalidArgument("falta el script o módulo de Python".into()));
    }
    match p.target_type {
        PyTarget::Script | PyTarget::Lambda => {
            let h = p.handler.trim();
            if !h.is_empty() && !h.chars().all(|c| c.is_alphanumeric() || c == '_') {
                return Err(AppError::InvalidArgument(format!("handler inválido: '{h}'")));
            }
            if bad_cwd(t) || t.contains(['"', '\n', '\r']) {
                return Err(AppError::InvalidArgument("el script debe ser una ruta relativa al workspace".into()));
            }
        }
        PyTarget::Module => {
            if !t.split('.').all(|s| !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '_')) {
                return Err(AppError::InvalidArgument(format!("nombre de módulo inválido: '{t}'")));
            }
        }
    }
    if !plain(&p.aws_profile) || !plain(&p.aws_region) {
        return Err(AppError::InvalidArgument("perfil/región de AWS: solo letras, números y -_.@".into()));
    }
    if p.interpreter.as_deref().is_some_and(|i| i.contains(['"', '\n', '\r'])) {
        return Err(AppError::InvalidArgument("ruta de intérprete inválida".into()));
    }
    Ok(())
}

/// Carpeta de trabajo (relativa al root): la del config o, si está vacía, la del script.
pub fn work_dir(c: &RunConfig, p: &PythonRun) -> String {
    if !c.cwd.is_empty() {
        return c.cwd.clone();
    }
    if p.target_type != PyTarget::Module {
        return Path::new(p.target.trim()).parent().map(|d| d.to_string_lossy().replace('\\', "/")).unwrap_or_default();
    }
    String::new()
}

fn venv_python(dir: &Path, root: &Path) -> Option<PathBuf> {
    let rel: &[&str] = if cfg!(windows) { &["Scripts", "python.exe"] } else { &["bin", "python"] };
    let mut cur = Some(dir);
    while let Some(d) = cur {
        for v in [".venv", "venv", "env"] {
            let mut p = d.join(v);
            p.extend(rel);
            if p.is_file() {
                return Some(p);
            }
        }
        if d == root {
            break;
        }
        cur = d.parent();
    }
    None
}

/// Línea de comando y variables extra (las del usuario mandan sobre estas).
pub fn build(root: &Path, c: &RunConfig, p: &PythonRun) -> AppResult<(String, HashMap<String, String>)> {
    validate(p)?;
    let cwd = root.join(work_dir(c, p));
    let py = match p.interpreter.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(i) if Path::new(i).is_file() => format!("\"{i}\""),
        Some(i) => return Err(AppError::NotFound(format!("el intérprete {i} no existe"))),
        None => match venv_python(&cwd, root) {
            Some(v) => format!("\"{}\"", v.to_string_lossy()),
            None => (if cfg!(windows) { "python" } else { "python3" }).to_string(),
        },
    };
    let target = p.target.trim();
    let mut parts = vec![py];
    match p.target_type {
        PyTarget::Script => parts.push(format!("\"{}\"", root.join(target).to_string_lossy())),
        PyTarget::Lambda => {
            let handler = if p.handler.trim().is_empty() { "lambda_handler" } else { p.handler.trim() };
            let event = event_file(root, &c.id)?;
            parts.push(format!("\"{}\" \"{}\" {handler} \"{}\"", ensure_runner(root)?.to_string_lossy(), root.join(target).to_string_lossy(), event.to_string_lossy()));
        }
        PyTarget::Module => parts.push(format!("-m {target}")),
    }
    if !c.args.trim().is_empty() && p.target_type != PyTarget::Lambda {
        parts.push(c.args.trim().to_string());
    }
    let mut env = HashMap::new();
    env.insert("PYTHONUNBUFFERED".to_string(), "1".to_string());
    if !p.aws_profile.trim().is_empty() {
        env.insert("AWS_PROFILE".into(), p.aws_profile.trim().into());
    }
    if !p.aws_region.trim().is_empty() {
        env.insert("AWS_REGION".into(), p.aws_region.trim().into());
        env.insert("AWS_DEFAULT_REGION".into(), p.aws_region.trim().into());
    }
    let mut paths: Vec<PathBuf> = Vec::new();
    if p.add_content_roots {
        paths.push(root.to_path_buf());
    }
    if p.add_source_roots && cwd != root {
        paths.push(cwd.clone());
    }
    if let Some(existing) = c.env.get("PYTHONPATH") {
        paths.extend(std::env::split_paths(existing));
    }
    if !paths.is_empty() {
        if let Ok(j) = std::env::join_paths(&paths) {
            env.insert("PYTHONPATH".into(), j.to_string_lossy().into_owned());
        }
    }
    Ok((parts.join(" "), env))
}

/// Servicio autodetectado de una Lambda (`<python> archivo.py`) → comando con el runner y variables extra.
pub fn lambda_detected(root: &Path, svc: &crate::services::ServiceConfig) -> AppResult<(String, HashMap<String, String>)> {
    let tokens = crate::debug::launch::split_command(&svc.command);
    let file = tokens.iter().skip(1).find(|t| t.ends_with(".py")).ok_or_else(|| AppError::InvalidArgument("Lambda sin archivo .py".into()))?;
    let dir = root.join(&svc.cwd);
    let interp = tokens.first().filter(|t| t.contains(['/', '\u{5c}'])).map(|t| dir.join(t).to_string_lossy().into_owned());
    let handler = match std::fs::read_to_string(dir.join(file)) {
        Ok(s) if !s.contains("def lambda_handler(") && s.contains("def handler(") => "handler",
        _ => "lambda_handler",
    };
    let target = if svc.cwd.is_empty() { file.clone() } else { format!("{}/{}", svc.cwd, file) };
    let p = PythonRun { interpreter: interp, target_type: PyTarget::Lambda, target, handler: handler.into(), ..Default::default() };
    let c = RunConfig {
        id: svc.id.strip_prefix("auto:").unwrap_or(&svc.id).to_string(),
        name: svc.name.clone(),
        kind: super::RunKind::Python,
        cwd: svc.cwd.clone(),
        command: String::new(),
        args: String::new(),
        env: svc.env.clone(),
        env_file: svc.env_file.clone(),
        port: None,
        show_in_services: true,
        java: None,
        python: Some(p.clone()),
        detected_id: None,
    };
    build(root, &c, &p)
}

// ----------------------------------------------------------------------------------------------
// Inspección: intérpretes (venvs del workspace + Python del sistema)
// ----------------------------------------------------------------------------------------------

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PyInterpreter {
    pub path: String,
    pub label: String,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct PythonInspect {
    pub interpreters: Vec<PyInterpreter>,
}

const SKIP: &[&str] = &["node_modules", "target", ".git", "dist", "build", "__pycache__", ".idea", "site-packages"];

fn find_venvs(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if dir.join("pyvenv.cfg").is_file() {
        out.push(dir.to_path_buf());
        return; // no se entra en un venv
    }
    if depth == 0 || out.len() > 40 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if e.path().is_dir() && !SKIP.contains(&n.as_str()) {
            find_venvs(&e.path(), depth - 1, out);
        }
    }
}

fn venv_version(venv: &Path) -> String {
    let text = std::fs::read_to_string(venv.join("pyvenv.cfg")).unwrap_or_default();
    text.lines()
        .find_map(|l| {
            let (k, v) = l.split_once('=')?;
            matches!(k.trim(), "version" | "version_info").then(|| v.trim().to_string())
        })
        .unwrap_or_default()
}

fn system_pythons() -> Vec<PyInterpreter> {
    let mut out: Vec<PyInterpreter> = Vec::new();
    for name in ["python", "python3", "py"] {
        let Ok(p) = which::which(name) else { continue };
        let path = p.to_string_lossy().into_owned();
        if out.iter().any(|i| i.path == path) {
            continue;
        }
        let mut cmd = Command::new(&p);
        crate::util::proc::no_window(&mut cmd);
        let ver = cmd.arg("--version").output().ok().map(|o| String::from_utf8_lossy(if o.stdout.is_empty() { &o.stderr } else { &o.stdout }).trim().to_string()).unwrap_or_default();
        // El stub de Microsoft Store no imprime una versión: se descarta.
        if !ver.to_lowercase().starts_with("python") {
            continue;
        }
        out.push(PyInterpreter { label: format!("{ver} — {path}"), path });
    }
    out
}

pub fn inspect(root: &Path) -> PythonInspect {
    let mut venvs = Vec::new();
    find_venvs(root, 5, &mut venvs);
    let rel: &[&str] = if cfg!(windows) { &["Scripts", "python.exe"] } else { &["bin", "python"] };
    let mut interpreters: Vec<PyInterpreter> = venvs
        .into_iter()
        .filter_map(|v| {
            let mut exe = v.clone();
            exe.extend(rel);
            if !exe.is_file() {
                return None;
            }
            let ver = venv_version(&v);
            let name = v.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let parent = v.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let label = format!("Python {} ({})", if ver.is_empty() { "?" } else { &ver }, if name.starts_with('.') || name == "venv" || name == "env" { parent } else { name });
            Some(PyInterpreter { path: exe.to_string_lossy().into_owned(), label })
        })
        .collect();
    interpreters.extend(system_pythons());
    PythonInspect { interpreters }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run::RunKind;

    fn cfg(cwd: &str, args: &str) -> RunConfig {
        RunConfig {
            id: "l".into(),
            name: "l".into(),
            kind: RunKind::Python,
            cwd: cwd.into(),
            command: "python".into(),
            args: args.into(),
            env: Default::default(),
            env_file: None,
            port: None,
            show_in_services: true,
            java: None,
            python: None,
            detected_id: None,
        }
    }

    #[test]
    fn validation() {
        let ok = PythonRun { target: "a/lambda_function.py".into(), ..Default::default() };
        assert!(validate(&ok).is_ok());
        assert!(validate(&PythonRun { target: "../x.py".into(), ..Default::default() }).is_err());
        assert!(validate(&PythonRun { target: "".into(), ..Default::default() }).is_err());
        assert!(validate(&PythonRun { target_type: PyTarget::Module, target: "pkg.mod; calc".into(), ..Default::default() }).is_err());
        assert!(validate(&PythonRun { aws_profile: "dev;calc".into(), ..ok.clone() }).is_err());
        assert!(validate(&PythonRun { aws_profile: "mi-perfil".into(), aws_region: "eu-west-1".into(), ..ok }).is_ok());
    }

    #[test]
    fn script_command_env_and_default_cwd() {
        let root = std::env::temp_dir().join(format!("cc-py-{}", std::process::id()));
        std::fs::create_dir_all(root.join("svc")).unwrap();
        let p = PythonRun { target: "svc/lambda_function.py".into(), aws_profile: "dev".into(), aws_region: "eu-west-1".into(), ..Default::default() };
        let c = cfg("", "--x 1");
        assert_eq!(work_dir(&c, &p), "svc");
        let (cmd, env) = build(&root, &c, &p).unwrap();
        assert!(cmd.contains("lambda_function.py\" --x 1"), "{cmd}");
        assert_eq!(env["AWS_PROFILE"], "dev");
        assert_eq!(env["AWS_DEFAULT_REGION"], "eu-west-1");
        assert!(env["PYTHONPATH"].contains("svc"));
        let m = PythonRun { target_type: PyTarget::Module, target: "pkg.main".into(), ..Default::default() };
        assert!(build(&root, &c, &m).unwrap().0.contains("-m pkg.main"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn finds_venvs_and_versions() {
        let root = std::env::temp_dir().join(format!("cc-py-venv-{}", std::process::id()));
        let v = root.join("proj").join(".venv");
        std::fs::create_dir_all(v.join(if cfg!(windows) { "Scripts" } else { "bin" })).unwrap();
        std::fs::write(v.join("pyvenv.cfg"), "home = x\nversion = 3.13.1\n").unwrap();
        std::fs::write(v.join(if cfg!(windows) { "Scripts/python.exe" } else { "bin/python" }), "").unwrap();
        let i = inspect(&root);
        assert!(i.interpreters.iter().any(|p| p.label == "Python 3.13.1 (proj)"), "{:?}", i.interpreters);
        let _ = std::fs::remove_dir_all(&root);
    }
}
