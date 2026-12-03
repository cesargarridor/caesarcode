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

const PY_INSTALL: &str = "pip install debugpy   (mejor dentro del .venv del proyecto; o instala la extensión «Python Debugger» de VS Code)";
const NODE_INSTALL: &str = "Instala Node.js y descarga js-debug (github.com/microsoft/vscode-js-debug/releases, archivo js-debug-dap-vX.tar.gz); \
extráelo en «<datos de CaesarCode>/debug-adapters/js-debug» o define CAESAR_JS_DEBUG con la ruta de dapDebugServer.js. VS Code ya trae uno y se detecta solo.";
const JAVA_INSTALL: &str = "java-debug (microsoft/java-debug) es un plugin de jdtls, no un ejecutable: necesitas un adaptador DAP que lo envuelva. \
Define CAESAR_JAVA_DEBUG_ADAPTER con ese ejecutable (o ponlo en el PATH como «java-debug-adapter») y un JDK 17+.";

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
fn probe_debugpy(py: &Path) -> Option<String> {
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

fn python_candidates(root: &Path) -> Vec<PathBuf> {
    let mut v = Vec::new();
    for venv in [".venv", "venv", "env"] {
        for rel in ["Scripts/python.exe", "bin/python"] {
            let p = root.join(venv).join(rel);
            if p.is_file() {
                v.push(p);
            }
        }
    }
    for name in ["python", "python3", "py"] {
        if let Ok(all) = which::which_all(name) {
            v.extend(all);
        }
    }
    v
}

fn detect_python(root: &Path) -> Detection {
    let cands = python_candidates(root);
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

fn detect_java() -> Detection {
    let mut info = AdapterInfo {
        id: "java".into(),
        name: "Java / Spring (java-debug · JDWP)".into(),
        languages: vec!["java".into(), "kotlin".into()],
        available: false,
        detail: None,
        install: JAVA_INSTALL.into(),
        experimental: true,
    };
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
    let plugin = find_in_dirs(&extension_dirs(), "vscjava.vscode-java-debug-", "server");
    info.detail = Some(match (which::which("java").is_ok(), plugin.is_some()) {
        (true, true) => "JDK y plugin java-debug (de VS Code) encontrados, pero falta el adaptador envoltorio".into(),
        (true, false) => "JDK encontrado; falta java-debug".into(),
        (false, _) => "no se encontró java en el PATH".into(),
    });
    Detection { info, spec: None }
}

/// Detecta todos los adaptadores (bloqueante: lanza procesos cortos).
pub fn detect_all(root: &Path, data_dir: Option<&Path>) -> Vec<Detection> {
    vec![detect_python(root), detect_node(data_dir), detect_java()]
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
