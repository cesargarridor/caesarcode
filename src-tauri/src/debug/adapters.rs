//! Detección de adaptadores DAP instalados (debugpy, js-debug, java-debug) y cómo instalar los que faltan.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use super::AdapterInfo;
use crate::util::proc::no_window;

/// Cómo se habla con el adaptador.
#[derive(Clone, Debug, PartialEq)]
pub enum Transport {
    Stdio,
    /// Servidor TCP: el último argumento es el puerto (`node dapDebugServer.js <puerto> 127.0.0.1`).
    Tcp,
    /// java-debug dentro de jdtls: el puerto DAP se pide con `vscode.java.startDebugSession` (no hay proceso propio).
    Jdtls,
    /// Adaptador ya en marcha en este puerto local (lo resuelve quien arranca la sesión).
    Connect(u16),
}

#[derive(Clone, Debug)]
pub struct AdapterSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub transport: Transport,
}

pub struct Detection {
    pub info: AdapterInfo,
    pub spec: Option<AdapterSpec>,
}

const PY_INSTALL: &str = "Pulsa Instalar (crea un venv propio con debugpy), o pip install debugpy en el .venv del proyecto, o la extensión «Python Debugger» de VS Code.";
const NODE_INSTALL: &str = "Pulsa Instalar (descarga js-debug de GitHub; necesita Node.js en el PATH). Manual: descarga js-debug (github.com/microsoft/vscode-js-debug/releases, archivo js-debug-dap-vX.tar.gz); \
extráelo en «<datos de CaesarCode>/debug-adapters/js-debug» o define CAESAR_JS_DEBUG con la ruta de dapDebugServer.js. VS Code ya trae uno y se detecta solo.";
const JAVA_INSTALL: &str = "Pulsa Instalar: descarga el plugin java-debug (Maven Central) a «<datos de CaesarCode>/debug-adapters/java-debug» y jdtls lo carga como bundle. También instala jdtls (servidor de Java, ~50 MB) si no lo encuentra, y necesita un JDK 17+. Alternativa: CAESAR_JAVA_DEBUG_ADAPTER con un adaptador DAP propio.";

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from)
}

fn extension_dirs() -> Vec<PathBuf> {
    let Some(h) = home() else { return Vec::new() };
    [".vscode", ".vscode-insiders", ".cursor", ".vscode-oss", ".windsurf"].iter().map(|d| h.join(d).join("extensions")).collect()
}

/// Primera carpeta `<dir>/<prefijo>*` (la más reciente por nombre) que contiene `rel`.
pub fn find_in_dirs(dirs: &[PathBuf], prefix: &str, rel: &str) -> Option<PathBuf> {
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        let mut names: Vec<_> = rd.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(prefix)).collect();
        names.sort_by_key(|e| std::cmp::Reverse(e.file_name()));
        for e in names {
            let cand = e.path().join(rel);
            if cand.exists() {
                return Some(cand);
            }
        }
    }
    None
}

/// `python -c "import debugpy"` con tiempo límite. Devuelve la versión.
pub(super) fn probe_debugpy(py: &Path) -> Option<String> {
    let mut cmd = std::process::Command::new(py);
    cmd.args(["-c", "import debugpy;print(debugpy.__version__)"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    no_window(&mut cmd);
    let mut child = cmd.spawn().ok()?;
    let t0 = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) if st.success() => {
                let out = child.wait_with_output().ok()?;
                return Some(String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty());
            }
            Ok(Some(_)) => return None,
            Ok(None) if t0.elapsed() > Duration::from_secs(8) => {
                let _ = child.kill();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(40)),
            Err(_) => return None,
        }
    }
}

fn python_candidates(root: &Path, data_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut v = Vec::new();
    for venv in [".venv", "venv", "env"] {
        for rel in ["Scripts/python.exe", "bin/python"] {
            let p = root.join(venv).join(rel);
            if p.is_file() {
                v.push(p);
            }
        }
    }
    // Venv que crea el instalador de CaesarCode: va después del .venv del proyecto y antes del Python del sistema.
    if let Some(p) = data_dir.and_then(super::install::managed_python) {
        v.push(p);
    }
    for name in ["python", "python3", "py"] {
        if let Ok(all) = which::which_all(name) {
            v.extend(all);
        }
    }
    v
}

fn detect_python(root: &Path, data_dir: Option<&Path>) -> Detection {
    let cands = python_candidates(root, data_dir);
    let mut info = AdapterInfo {
        id: "python".into(),
        name: "Python (debugpy)".into(),
        languages: vec!["python".into()],
        available: false,
        detail: None,
        install: PY_INSTALL.into(),
        experimental: false,
    };
    for py in &cands {
        if let Some(v) = probe_debugpy(py) {
            info.available = true;
            info.detail = Some(format!("debugpy {v} · {}", py.display()));
            let spec = AdapterSpec {
                program: py.clone(),
                args: vec!["-m".into(), "debugpy.adapter".into()],
                env: Vec::new(),
                transport: Transport::Stdio,
            };
            return Detection { info, spec: Some(spec) };
        }
    }
    // debugpy que trae la extensión de VS Code: sirve para cualquier intérprete.
    let exts = extension_dirs();
    let bundled = find_in_dirs(&exts, "ms-python.debugpy-", "bundled/libs/debugpy/adapter")
        .or_else(|| find_in_dirs(&exts, "ms-python.python-", "python_files/lib/python/debugpy/adapter"));
    if let (Some(adapter), Some(py)) = (bundled, cands.first()) {
        if let Some(libs) = adapter.parent().and_then(|p| p.parent()) {
            info.available = true;
            info.detail = Some(format!("debugpy de VS Code · {}", libs.display()));
            let spec = AdapterSpec {
                program: py.clone(),
                args: vec!["-m".into(), "debugpy.adapter".into()],
                env: vec![("PYTHONPATH".into(), libs.to_string_lossy().into_owned())],
                transport: Transport::Stdio,
            };
            return Detection { info, spec: Some(spec) };
        }
    }
    info.detail = Some(if cands.is_empty() { "no se encontró Python".into() } else { "Python encontrado, pero sin el paquete debugpy".into() });
    Detection { info, spec: None }
}

fn js_debug_script(data_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("CAESAR_JS_DEBUG").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    if let Some(d) = data_dir {
        for rel in ["debug-adapters/js-debug/src/dapDebugServer.js", "debug-adapters/js-debug/js-debug/src/dapDebugServer.js"] {
            let p = d.join(rel);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let exts = extension_dirs();
    if let Some(p) = find_in_dirs(&exts, "ms-vscode.js-debug-", "src/dapDebugServer.js") {
        return Some(p);
    }
    // VS Code lo incluye como extensión integrada.
    let mut bundles: Vec<PathBuf> = Vec::new();
    if let Some(l) = std::env::var_os("LOCALAPPDATA") {
        bundles.push(PathBuf::from(l).join("Programs/Microsoft VS Code/resources/app/extensions/ms-vscode.js-debug"));
    }
    bundles.extend([
        PathBuf::from("/Applications/Visual Studio Code.app/Contents/Resources/app/extensions/ms-vscode.js-debug"),
        PathBuf::from("/usr/share/code/resources/app/extensions/ms-vscode.js-debug"),
        PathBuf::from("/opt/visual-studio-code/resources/app/extensions/ms-vscode.js-debug"),
    ]);
    bundles.into_iter().map(|b| b.join("src/dapDebugServer.js")).find(|p| p.is_file())
}

fn detect_node(data_dir: Option<&Path>) -> Detection {
    let mut info = AdapterInfo {
        id: "node".into(),
        name: "Node.js (js-debug)".into(),
        languages: vec!["javascript".into(), "typescript".into()],
        available: false,
        detail: None,
        install: NODE_INSTALL.into(),
        experimental: false,
    };
    let node = which::which("node").ok();
    let script = js_debug_script(data_dir);
    match (node, script) {
        (Some(node), Some(script)) => {
            info.available = true;
            info.detail = Some(script.display().to_string());
            let spec = AdapterSpec {
                program: node,
                args: vec![script.to_string_lossy().into_owned()],
                env: Vec::new(),
                transport: Transport::Tcp,
            };
            Detection { info, spec: Some(spec) }
        }
        (None, _) => {
            info.detail = Some("Node.js no está en el PATH".into());
            Detection { info, spec: None }
        }
        (_, None) => {
            info.detail = Some("Node.js encontrado, pero falta js-debug".into());
            Detection { info, spec: None }
        }
    }
}

/// Jar del plugin java-debug: el que instala CaesarCode o el de la extensión de Java de VS Code.
pub fn java_debug_bundles(data_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut v = data_dir.map(super::install::java_debug_jars).unwrap_or_default();
    if v.is_empty() {
        if let Some(server) = find_in_dirs(&extension_dirs(), "vscjava.vscode-java-debug-", "server") {
            if let Ok(rd) = std::fs::read_dir(server) {
                v.extend(rd.flatten().map(|e| e.path()).filter(|p| {
                    p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("com.microsoft.java.debug.plugin")) && p.extension().is_some_and(|e| e == "jar")
                }));
            }
        }
    }
    v
}

static DATA_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// El gestor de LSP la llama al arrancar jdtls para que cargue java-debug como bundle.
pub fn remember_data_dir(dir: &Path) {
    let _ = DATA_DIR.set(dir.to_path_buf());
}

/// Bundles (rutas de jar como cadenas) para `initializationOptions.bundles` de jdtls.
pub fn jdtls_bundles() -> Vec<String> {
    java_debug_bundles(DATA_DIR.get().map(|p| p.as_path())).into_iter().map(|p| p.to_string_lossy().into_owned()).collect()
}

fn detect_java(data_dir: Option<&Path>) -> Detection {
    let mut info = AdapterInfo {
        id: "java".into(),
        name: "Java / Spring (java-debug · JDWP)".into(),
        languages: vec!["java".into(), "kotlin".into()],
        available: false,
        detail: None,
        install: JAVA_INSTALL.into(),
        experimental: true,
    };
    // Adaptador externo explícito (anula el modo jdtls).
    let exe = std::env::var_os("CAESAR_JAVA_DEBUG_ADAPTER")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .or_else(|| which::which("java-debug-adapter").ok());
    if let Some(exe) = exe {
        info.available = true;
        info.detail = Some(exe.display().to_string());
        let spec = AdapterSpec { program: exe, args: Vec::new(), env: Vec::new(), transport: Transport::Stdio };
        return Detection { info, spec: Some(spec) };
    }
    let jars = java_debug_bundles(data_dir);
    // jdtls: copia de CaesarCode, JDTLS_HOME, extensión de Java de VS Code o el PATH (lo mismo que usa el LSP).
    let jdtls = data_dir
        .and_then(crate::lsp::jdtls::find_dist)
        .map(|d| d.home)
        .or_else(|| which::which("jdtls").ok());
    let java = crate::lsp::jdtls::find_java().is_some();
    match (jars.first(), jdtls) {
        (Some(jar), Some(jdtls)) if java => {
            info.available = true;
            info.detail = Some(format!("{} · vía jdtls", jar.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
            let spec = AdapterSpec { program: jdtls, args: Vec::new(), env: Vec::new(), transport: Transport::Jdtls };
            Detection { info, spec: Some(spec) }
        }
        (jar, jdtls) => {
            let mut missing = Vec::new();
            if jar.is_none() {
                missing.push("el plugin java-debug (botón Instalar)");
            }
            if jdtls.is_none() {
                missing.push("jdtls (el botón Instalar lo descarga)");
            }
            if !java {
                missing.push("un JDK (java en el PATH)");
            }
            info.detail = Some(format!("falta {}", missing.join(", ")));
            Detection { info, spec: None }
        }
    }
}

/// Detecta todos los adaptadores (bloqueante: lanza procesos cortos).
pub fn detect_all(root: &Path, data_dir: Option<&Path>) -> Vec<Detection> {
    vec![detect_python(root, data_dir), detect_node(data_dir), detect_java(data_dir)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_newest_extension_with_file() {
        let d = tempfile::tempdir().unwrap();
        for v in ["1.0.0", "1.2.0", "1.1.0"] {
            std::fs::create_dir_all(d.path().join(format!("ms-vscode.js-debug-{v}/src"))).unwrap();
        }
        std::fs::write(d.path().join("ms-vscode.js-debug-1.1.0/src/dapDebugServer.js"), "").unwrap();
        std::fs::write(d.path().join("ms-vscode.js-debug-1.0.0/src/dapDebugServer.js"), "").unwrap();
        let hit = find_in_dirs(&[d.path().to_path_buf()], "ms-vscode.js-debug-", "src/dapDebugServer.js").unwrap();
        assert!(hit.to_string_lossy().contains("1.1.0"));
        assert!(find_in_dirs(&[d.path().to_path_buf()], "otra-", "x").is_none());
    }

    #[test]
    fn every_adapter_explains_how_to_install() {
        let d = tempfile::tempdir().unwrap();
        let all = detect_all(d.path(), Some(d.path()));
        assert_eq!(all.iter().map(|x| x.info.id.as_str()).collect::<Vec<_>>(), ["python", "node", "java"]);
        for x in &all {
            assert!(!x.info.install.is_empty());
            assert_eq!(x.info.available, x.spec.is_some());
            if !x.info.available {
                assert!(x.info.detail.is_some(), "{} sin motivo", x.info.id);
            }
        }
    }
}
