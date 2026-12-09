//! Instalación automática de adaptadores de depuración en `<datos>/debug-adapters/`.
//!
//! - Python: venv propio `debugpy-venv` + `pip install debugpy`.
//! - Node: última release de microsoft/vscode-js-debug (`js-debug-dap-*.tar.gz`).
//! - Java: jar `com.microsoft.java.debug.plugin` de Maven Central (bundle de jdtls).
//!
//! Solo se habla con `github.com`, `api.github.com` y `repo.maven.apache.org` (más los hosts
//! `*.githubusercontent.com` a los que GitHub redirige las descargas). Se verifica el SHA-256 cuando el origen
//! lo publica y siempre el tamaño y la forma del archivo.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::Url;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::util::proc::no_window_tokio;

const MAX_DOWNLOAD: u64 = 200 * 1024 * 1024;
const MAX_UNPACKED: u64 = 600 * 1024 * 1024;
const JS_DEBUG_API: &str = "https://api.github.com/repos/microsoft/vscode-js-debug/releases/latest";
const JAVA_DEBUG_BASE: &str = "https://repo.maven.apache.org/maven2/com/microsoft/java/com.microsoft.java.debug.plugin";

/// Progreso hacia el frontend.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallProgress {
    pub adapter: String,
    pub message: String,
    pub done: u64,
    pub total: Option<u64>,
}

pub type Emit = Arc<dyn Fn(InstallProgress) + Send + Sync>;

fn step(emit: &Emit, adapter: &str, message: impl Into<String>) {
    emit(InstallProgress { adapter: adapter.into(), message: message.into(), done: 0, total: None });
}

// ------------------------------------------------------------------ rutas

pub fn adapters_dir(data: &Path) -> PathBuf {
    data.join("debug-adapters")
}

/// Intérprete del venv gestionado por CaesarCode (si existe).
pub fn managed_python(data: &Path) -> Option<PathBuf> {
    let venv = adapters_dir(data).join("debugpy-venv");
    ["Scripts/python.exe", "bin/python"].iter().map(|r| venv.join(r)).find(|p| p.is_file())
}

/// Jars de `java-debug` instalados por CaesarCode.
pub fn java_debug_jars(data: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(adapters_dir(data).join("java-debug")) else { return Vec::new() };
    let mut v: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("jar")))
        .collect();
    v.sort();
    v
}

// ------------------------------------------------------------------ red

/// `https` y solo hosts de confianza. `redirect` permite además los CDN de GitHub.
pub fn url_allowed(url: &Url, redirect: bool) -> bool {
    if url.scheme() != "https" || url.port().is_some() || !url.username().is_empty() {
        return false;
    }
    let Some(host) = url.host_str() else { return false };
    matches!(host, "github.com" | "api.github.com" | "repo.maven.apache.org")
        || (redirect && host.ends_with(".githubusercontent.com"))
}

fn parse_url(s: &str) -> Result<Url, String> {
    let u = Url::parse(s).map_err(|e| format!("URL no válida: {e}"))?;
    if url_allowed(&u, false) {
        Ok(u)
    } else {
        Err(format!("URL fuera de los orígenes permitidos: {}", u.host_str().unwrap_or("?")))
    }
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent("CaesarCode")
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(900))
        .redirect(reqwest::redirect::Policy::custom(|a| {
            if a.previous().len() < 5 && url_allowed(a.url(), true) {
                a.follow()
            } else {
                a.stop()
            }
        }))
        .build()
        .map_err(|e| format!("cliente HTTP: {e}"))
}

async fn get(client: &reqwest::Client, url: &Url) -> Result<reqwest::Response, String> {
    let resp = client.get(url.clone()).send().await.map_err(|e| format!("{}: {e}", url.host_str().unwrap_or("red")))?;
    if !resp.status().is_success() {
        return Err(format!("{} respondió {}", url.host_str().unwrap_or("servidor"), resp.status()));
    }
    Ok(resp)
}

async fn get_text(client: &reqwest::Client, url: &Url, max: usize) -> Result<String, String> {
    let resp = get(client, url).await?;
    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
    if bytes.len() > max {
        return Err("respuesta demasiado grande".into());
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Descarga a `dest` con progreso. Devuelve (sha256 en hex, bytes).
async fn download(client: &reqwest::Client, url: &Url, dest: &Path, adapter: &str, label: &str, emit: &Emit) -> Result<(String, u64), String> {
    let resp = get(client, url).await?;
    let total = resp.content_length();
    if total.is_some_and(|t| t > MAX_DOWNLOAD) {
        return Err("el archivo es demasiado grande".into());
    }
    let mut file = tokio::fs::File::create(dest).await.map_err(|e| format!("{}: {e}", dest.display()))?;
    let mut hasher = Sha256::new();
    let mut done = 0u64;
    let mut last = 0u64;
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("descarga interrumpida: {e}"))?;
        done += chunk.len() as u64;
        if done > MAX_DOWNLOAD {
            return Err("el archivo supera el tamaño máximo permitido".into());
        }
        hasher.update(&chunk);
        file.write_all(&chunk).await.map_err(|e| e.to_string())?;
        if done - last >= 256 * 1024 {
            last = done;
            emit(InstallProgress { adapter: adapter.into(), message: format!("Descargando {label}"), done, total });
        }
    }
    file.flush().await.map_err(|e| e.to_string())?;
    if let Some(t) = total {
        if t != done {
            return Err(format!("descarga incompleta ({done} de {t} bytes)"));
        }
    }
    emit(InstallProgress { adapter: adapter.into(), message: format!("Descargando {label}"), done, total: Some(done) });
    Ok((hex(&hasher.finalize()), done))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Primer SHA-256 (64 hex) de un texto tipo `<hash>  nombre` o `sha256:<hash>`.
pub fn parse_sha256(s: &str) -> Option<String> {
    let t = s.trim().trim_start_matches("sha256:");
    let first = t.split_whitespace().next()?;
    (first.len() == 64 && first.bytes().all(|b| b.is_ascii_hexdigit())).then(|| first.to_ascii_lowercase())
}

fn verify(expected: Option<String>, got: &str, what: &str) -> Result<(), String> {
    match expected {
        Some(e) if e != got => Err(format!("el SHA-256 de {what} no coincide (esperado {e}, obtenido {got}); descarga descartada")),
        _ => Ok(()),
    }
}

// ------------------------------------------------------------------ Python

fn python_launchers() -> Vec<(PathBuf, Vec<&'static str>)> {
    let mut v = Vec::new();
    for name in ["python3", "python"] {
        if let Ok(all) = which::which_all(name) {
            v.extend(all.map(|p| (p, vec![])));
        }
    }
    if let Ok(p) = which::which("py") {
        v.push((p, vec!["-3"]));
    }
    v
}

async fn run(program: &Path, args: &[&str], secs: u64) -> Result<(), String> {
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args).stdin(std::process::Stdio::null()).kill_on_drop(true);
    no_window_tokio(&mut cmd);
    let out = tokio::time::timeout(Duration::from_secs(secs), cmd.output())
        .await
        .map_err(|_| format!("{} tardó demasiado", program.display()))?
        .map_err(|e| format!("{}: {e}", program.display()))?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    let tail: Vec<&str> = err.lines().rev().take(4).collect();
    Err(tail.into_iter().rev().collect::<Vec<_>>().join(" | "))
}

pub async fn install_python(data: &Path, emit: &Emit) -> Result<String, String> {
    let venv = adapters_dir(data).join("debugpy-venv");
    tokio::fs::create_dir_all(adapters_dir(data)).await.map_err(|e| e.to_string())?;
    let launchers = python_launchers();
    if launchers.is_empty() {
        return Err("no se encontró Python (python3, python o py) en el PATH; instálalo primero".into());
    }
    if managed_python(data).is_none() {
        step(emit, "python", "Creando entorno virtual para debugpy");
        let venv_s = venv.to_string_lossy().into_owned();
        let mut last = String::new();
        let mut ok = false;
        for (p, pre) in &launchers {
            let _ = tokio::fs::remove_dir_all(&venv).await;
            let mut args: Vec<&str> = pre.clone();
            args.extend(["-m", "venv", &venv_s]);
            match run(p, &args, 120).await {
                Ok(()) if managed_python(data).is_some() => {
                    ok = true;
                    break;
                }
                Ok(()) => last = "el venv no creó el intérprete".into(),
                Err(e) => last = e,
            }
        }
        if !ok {
            return Err(format!("no se pudo crear el entorno virtual: {last}"));
        }
    }
    let py = managed_python(data).ok_or("falta el intérprete del venv")?;
    step(emit, "python", "Instalando debugpy con pip (puede tardar un minuto)");
    run(&py, &["-m", "pip", "install", "--disable-pip-version-check", "--no-input", "--upgrade", "debugpy"], 600)
        .await
        .map_err(|e| format!("pip install debugpy falló: {e}"))?;
    let py2 = py.clone();
    let ver = tokio::task::spawn_blocking(move || super::adapters::probe_debugpy(&py2))
        .await
        .map_err(|e| e.to_string())?
        .ok_or("debugpy se instaló pero no se puede importar")?;
    Ok(format!("debugpy {ver} instalado en {}", venv.display()))
}

// ------------------------------------------------------------------ Node (js-debug)

/// Del JSON de la release: (nombre, url, tamaño, sha256 opcional) del asset `js-debug-dap-*.tar.gz`.
pub fn pick_js_debug_asset(release: &Value) -> Option<(String, String, Option<u64>, Option<String>)> {
    release.get("assets")?.as_array()?.iter().find_map(|a| {
        let name = a.get("name")?.as_str()?;
        if !(name.starts_with("js-debug-dap-") && name.ends_with(".tar.gz")) {
            return None;
        }
        let url = a.get("browser_download_url")?.as_str()?.to_string();
        let size = a.get("size").and_then(Value::as_u64);
        let digest = a.get("digest").and_then(Value::as_str).and_then(parse_sha256);
        Some((name.to_string(), url, size, digest))
    })
}

/// Descomprime un `.tar.gz` sin permitir rutas fuera de `dest`, enlaces ni tamaños desmedidos.
pub fn unpack_tar_gz(archive: &Path, dest: &Path) -> Result<(), String> {
    let f = std::fs::File::open(archive).map_err(|e| e.to_string())?;
    let mut ar = tar::Archive::new(flate2::read::GzDecoder::new(f));
    ar.set_preserve_permissions(false);
    ar.set_unpack_xattrs(false);
    std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let mut total = 0u64;
    for entry in ar.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let kind = entry.header().entry_type();
        if !(kind.is_file() || kind.is_dir()) {
            continue; // enlaces simbólicos, duros, dispositivos...
        }
        total += entry.size();
        if total > MAX_UNPACKED {
            return Err("el archivo descomprimido es demasiado grande".into());
        }
        let name = entry.path().map_err(|e| e.to_string())?.display().to_string();
        if !entry.unpack_in(dest).map_err(|e| format!("{name}: {e}"))? {
            return Err(format!("entrada con ruta no permitida en el archivo: {name}"));
        }
    }
    Ok(())
}

pub async fn install_node(data: &Path, emit: &Emit) -> Result<String, String> {
    let client = client()?;
    step(emit, "node", "Consultando la última versión de js-debug en GitHub");
    let json = get_text(&client, &parse_url(JS_DEBUG_API)?, 4 * 1024 * 1024).await?;
    let release: Value = serde_json::from_str(&json).map_err(|e| format!("respuesta de GitHub no válida: {e}"))?;
    let tag = release.get("tag_name").and_then(Value::as_str).unwrap_or("?").to_string();
    let (name, url, size, digest) = pick_js_debug_asset(&release).ok_or("la release no incluye js-debug-dap-*.tar.gz")?;
    let url = parse_url(&url)?;

    let base = adapters_dir(data);
    tokio::fs::create_dir_all(&base).await.map_err(|e| e.to_string())?;
    let tgz = base.join(format!("{name}.part"));
    let res = download(&client, &url, &tgz, "node", &name, emit).await;
    let (sum, bytes) = match res {
        Ok(x) => x,
        Err(e) => {
            let _ = tokio::fs::remove_file(&tgz).await;
            return Err(e);
        }
    };
    let check = (|| {
        if size.is_some_and(|s| s != bytes) {
            return Err(format!("tamaño inesperado de {name}"));
        }
        verify(digest, &sum, &name)
    })();
    if let Err(e) = check {
        let _ = tokio::fs::remove_file(&tgz).await;
        return Err(e);
    }

    step(emit, "node", "Descomprimiendo js-debug");
    let tmp = base.join("js-debug.tmp");
    let target = base.join("js-debug");
    let (tgz2, tmp2, target2) = (tgz.clone(), tmp.clone(), target.clone());
    let r = tokio::task::spawn_blocking(move || {
        let _ = std::fs::remove_dir_all(&tmp2);
        unpack_tar_gz(&tgz2, &tmp2)?;
        let script_ok = ["src/dapDebugServer.js", "js-debug/src/dapDebugServer.js"].iter().any(|r| tmp2.join(r).is_file());
        if !script_ok {
            return Err("el archivo no contiene dapDebugServer.js".to_string());
        }
        let _ = std::fs::remove_dir_all(&target2);
        std::fs::rename(&tmp2, &target2).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?;
    let _ = tokio::fs::remove_file(&tgz).await;
    if r.is_err() {
        let _ = tokio::fs::remove_dir_all(&tmp).await;
    }
    r?;
    let node = if which::which("node").is_ok() { "" } else { " Falta Node.js en el PATH para ejecutarlo." };
    Ok(format!("js-debug {tag} instalado en {}.{node}", target.display()))
}

// ------------------------------------------------------------------ Java (java-debug)

fn valid_version(v: &str) -> bool {
    !v.is_empty() && v.len() < 40 && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

/// `<release>` (o `<latest>`) de un `maven-metadata.xml`.
pub fn maven_latest(xml: &str) -> Option<String> {
    for tag in ["release", "latest"] {
        let (o, c) = (format!("<{tag}>"), format!("</{tag}>"));
        if let Some(i) = xml.find(&o) {
            let rest = &xml[i + o.len()..];
            if let Some(j) = rest.find(&c) {
                let v = rest[..j].trim();
                if valid_version(v) {
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}

/// Comprueba que el jar es un zip con el manifiesto OSGi del plugin de depuración.
pub fn check_java_debug_jar(path: &Path) -> Result<(), String> {
    let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(f).map_err(|_| "el jar descargado no es un zip válido".to_string())?;
    let mut mf = z.by_name("META-INF/MANIFEST.MF").map_err(|_| "el jar no tiene MANIFEST.MF".to_string())?;
    let mut text = String::new();
    mf.by_ref().take(256 * 1024).read_to_string(&mut text).map_err(|e| e.to_string())?;
    if text.contains("com.microsoft.java.debug.plugin") {
        Ok(())
    } else {
        Err("el jar no es el plugin com.microsoft.java.debug.plugin".into())
    }
}

pub async fn install_java(data: &Path, emit: &Emit) -> Result<String, String> {
    let client = client()?;
    step(emit, "java", "Consultando la última versión de java-debug en Maven Central");
    let meta = get_text(&client, &parse_url(&format!("{JAVA_DEBUG_BASE}/maven-metadata.xml"))?, 1024 * 1024).await?;
    let version = maven_latest(&meta).ok_or("maven-metadata.xml sin versión")?;
    let file = format!("com.microsoft.java.debug.plugin-{version}.jar");
    let jar_url = parse_url(&format!("{JAVA_DEBUG_BASE}/{version}/{file}"))?;
    let expected = match parse_url(&format!("{JAVA_DEBUG_BASE}/{version}/{file}.sha256")) {
        Ok(u) => get_text(&client, &u, 4096).await.ok().and_then(|t| parse_sha256(&t)),
        Err(_) => None,
    };

    let dir = adapters_dir(data).join("java-debug");
    tokio::fs::create_dir_all(&dir).await.map_err(|e| e.to_string())?;
    let part = dir.join(format!("{file}.part"));
    let (sum, _) = match download(&client, &jar_url, &part, "java", &file, emit).await {
        Ok(x) => x,
        Err(e) => {
            let _ = tokio::fs::remove_file(&part).await;
            return Err(e);
        }
    };
    let part2 = part.clone();
    let check = verify(expected.clone(), &sum, &file)
        .and_then(|_| check_java_debug_jar(&part2));
    if let Err(e) = check {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(e);
    }
    // Quita versiones anteriores y deja solo la nueva.
    for old in java_debug_jars(data) {
        let _ = tokio::fs::remove_file(old).await;
    }
    tokio::fs::rename(&part, dir.join(&file)).await.map_err(|e| e.to_string())?;
    let note = if expected.is_some() { "SHA-256 verificado" } else { "Maven Central no publica SHA-256; se verificó tamaño y manifiesto" };
    // jdtls es el servidor que ejecuta java-debug: si no está (copia propia, JDTLS_HOME, VS Code o PATH) se descarga.
    let have_jdtls = crate::lsp::jdtls::find_dist(data).is_some() || which::which("jdtls").is_ok();
    let jdtls = if have_jdtls {
        String::new()
    } else {
        step(emit, "java", "Descargando jdtls (servidor de Java, ~50 MB)");
        match crate::lsp::jdtls::install(data).await {
            Ok(_) => " jdtls instalado.".to_string(),
            Err(e) => format!(" No se pudo instalar jdtls: {e}"),
        }
    };
    Ok(format!("java-debug {version} instalado ({note}).{jdtls}"))
}

pub async fn install(adapter: &str, data: &Path, emit: &Emit) -> Result<String, String> {
    match adapter {
        "python" => install_python(data, emit).await,
        "node" => install_node(data, emit).await,
        "java" => install_java(data, emit).await,
        other => Err(format!("adaptador desconocido: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn only_trusted_https_hosts() {
        assert!(url_allowed(&u("https://github.com/microsoft/vscode-js-debug/releases/download/v1/x.tar.gz"), false));
        assert!(url_allowed(&u("https://api.github.com/repos/a/b/releases/latest"), false));
        assert!(url_allowed(&u("https://repo.maven.apache.org/maven2/a/b.jar"), false));
        assert!(!url_allowed(&u("http://github.com/x"), false));
        assert!(!url_allowed(&u("https://evil.com/github.com"), false));
        assert!(!url_allowed(&u("https://github.com.evil.com/x"), false));
        assert!(!url_allowed(&u("https://user@github.com/x"), false));
        assert!(!url_allowed(&u("https://github.com:8443/x"), false));
        // El CDN de GitHub solo vale como destino de una redirección.
        let cdn = u("https://objects.githubusercontent.com/x");
        assert!(!url_allowed(&cdn, false));
        assert!(url_allowed(&cdn, true));
        assert!(!url_allowed(&u("https://evilgithubusercontent.com/x"), true));
        assert!(parse_url("https://example.com/x").is_err());
    }

    #[test]
    fn parses_sha256_forms() {
        let h = "a".repeat(64);
        assert_eq!(parse_sha256(&format!("sha256:{h}")), Some(h.clone()));
        assert_eq!(parse_sha256(&format!("{}  file.jar\n", h.to_uppercase())), Some(h));
        assert_eq!(parse_sha256("abc"), None);
        assert_eq!(parse_sha256(&"z".repeat(64)), None);
        assert!(verify(Some("a".repeat(64)), &"b".repeat(64), "x").is_err());
        assert!(verify(None, "b", "x").is_ok());
    }

    #[test]
    fn picks_the_dap_asset() {
        let rel = serde_json::json!({"assets": [
            {"name": "js-debug-vsix-1.0.0.vsix", "browser_download_url": "https://github.com/a"},
            {"name": "js-debug-dap-v1.99.0.tar.gz", "browser_download_url": "https://github.com/b", "size": 42,
             "digest": format!("sha256:{}", "c".repeat(64))}
        ]});
        let (n, url, size, d) = pick_js_debug_asset(&rel).unwrap();
        assert_eq!((n.as_str(), url.as_str(), size), ("js-debug-dap-v1.99.0.tar.gz", "https://github.com/b", Some(42)));
        assert_eq!(d, Some("c".repeat(64)));
        assert!(pick_js_debug_asset(&serde_json::json!({"assets": []})).is_none());
    }

    #[test]
    fn reads_maven_release() {
        let xml = "<metadata><versioning><latest>0.53.2</latest><release>0.53.1</release></versioning></metadata>";
        assert_eq!(maven_latest(xml).as_deref(), Some("0.53.1"));
        assert_eq!(maven_latest("<latest>1.2</latest>").as_deref(), Some("1.2"));
        assert_eq!(maven_latest("<release>../../x</release>"), None);
        assert_eq!(maven_latest("nada"), None);
    }

    fn make_tgz(path: &Path, entries: &[(&str, &[u8])]) {
        let f = std::fs::File::create(path).unwrap();
        let gz = flate2::write::GzEncoder::new(f, flate2::Compression::fast());
        let mut b = tar::Builder::new(gz);
        for (name, data) in entries {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            b.append_data(&mut h, name, *data).unwrap();
        }
        b.into_inner().unwrap().finish().unwrap();
    }

    #[test]
    fn unpacks_tar_gz_inside_dest() {
        let d = tempfile::tempdir().unwrap();
        let tgz = d.path().join("a.tar.gz");
        make_tgz(&tgz, &[("js-debug/src/dapDebugServer.js", b"//")]);
        let out = d.path().join("out");
        unpack_tar_gz(&tgz, &out).unwrap();
        assert!(out.join("js-debug/src/dapDebugServer.js").is_file());
    }

    #[test]
    fn rejects_path_traversal_in_tar() {
        let d = tempfile::tempdir().unwrap();
        // `append_data` valida la ruta; la escribimos a mano para simular un archivo hostil.
        let tgz = d.path().join("evil.tar.gz");
        {
            let f = std::fs::File::create(&tgz).unwrap();
            let gz = flate2::write::GzEncoder::new(f, flate2::Compression::fast());
            let mut b = tar::Builder::new(gz);
            let mut h = tar::Header::new_gnu();
            h.set_size(1);
            h.set_mode(0o644);
            let name = b"../escape.txt";
            h.as_old_mut().name[..name.len()].copy_from_slice(name);
            h.set_cksum();
            b.append(&h, &b"x"[..]).unwrap();
            b.into_inner().unwrap().finish().unwrap();
        }
        let out = d.path().join("out");
        assert!(unpack_tar_gz(&tgz, &out).is_err());
        assert!(!d.path().join("escape.txt").exists());
    }

    #[test]
    fn validates_java_debug_jar() {
        use std::io::Write;
        let d = tempfile::tempdir().unwrap();
        let mk = |name: &str, manifest: &str| {
            let p = d.path().join(name);
            let mut z = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
            z.start_file("META-INF/MANIFEST.MF", zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(manifest.as_bytes()).unwrap();
            z.finish().unwrap();
            p
        };
        assert!(check_java_debug_jar(&mk("ok.jar", "Bundle-SymbolicName: com.microsoft.java.debug.plugin;singleton:=true\n")).is_ok());
        assert!(check_java_debug_jar(&mk("bad.jar", "Bundle-SymbolicName: otro\n")).is_err());
        std::fs::write(d.path().join("x.jar"), b"no es un zip").unwrap();
        assert!(check_java_debug_jar(&d.path().join("x.jar")).is_err());
    }

    #[test]
    fn lists_managed_artifacts() {
        let d = tempfile::tempdir().unwrap();
        assert!(managed_python(d.path()).is_none());
        assert!(java_debug_jars(d.path()).is_empty());
        let j = adapters_dir(d.path()).join("java-debug");
        std::fs::create_dir_all(&j).unwrap();
        std::fs::write(j.join("a.jar"), "").unwrap();
        std::fs::write(j.join("b.jar.part"), "").unwrap();
        assert_eq!(java_debug_jars(d.path()).len(), 1);
        let py = adapters_dir(d.path()).join("debugpy-venv/Scripts");
        std::fs::create_dir_all(&py).unwrap();
        std::fs::write(py.join("python.exe"), "").unwrap();
        assert!(managed_python(d.path()).is_some());
    }
}
