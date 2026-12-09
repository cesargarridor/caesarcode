//! Localización, arranque e instalación de Eclipse JDT Language Server (`jdtls`).
//!
//! `jdtls` casi nunca está en el PATH (en Windows no hay paquete): sin él no hay diagnósticos de Java.
//! Orden de búsqueda: `jdtls` en el PATH → `JDTLS_HOME` → copia instalada por CaesarCode
//! (`<app data>/jdtls/dist`) → extensión «Redhat Java» de VS Code/Cursor/Windsurf. Si es una distribución
//! (no el script), se arranca directamente con `java -jar org.eclipse.equinox.launcher_*.jar`.

use std::path::{Path, PathBuf};

use crate::error::{AppError, AppResult};

/// Distribución oficial «latest» (tar.gz, ~50 MB).
pub const JDTLS_URL: &str = "https://download.eclipse.org/jdtls/snapshots/jdt-language-server-latest.tar.gz";
const MAX_DOWNLOAD: usize = 300 * 1024 * 1024;

/// Directorios que no se recorren al buscar módulos Maven/Gradle.
const SKIP_DIRS: &[&str] =
    &["node_modules", ".git", "target", "build", "out", ".gradle", ".idea", ".mvn", "dist", ".settings", "bin"];
const BUILD_FILES: &[&str] =
    &["pom.xml", "build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts"];
const SCAN_DEPTH: usize = 5;
const SCAN_MAX_DIRS: usize = 20_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JdtlsDist {
    pub home: PathBuf,
    pub launcher: PathBuf,
    pub config: PathBuf,
}

fn config_dir_name() -> &'static str {
    if cfg!(windows) {
        "config_win"
    } else if cfg!(target_os = "macos") {
        if cfg!(target_arch = "aarch64") {
            "config_mac_arm"
        } else {
            "config_mac"
        }
    } else {
        "config_linux"
    }
}

/// `home` contiene `plugins/org.eclipse.equinox.launcher_*.jar` y `config_<so>/`.
pub fn dist_from_home(home: &Path) -> Option<JdtlsDist> {
    let launcher = std::fs::read_dir(home.join("plugins"))
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .map(|n| {
                    let n = n.to_string_lossy();
                    n.starts_with("org.eclipse.equinox.launcher_") && n.ends_with(".jar")
                })
                .unwrap_or(false)
        })
        .min()?;
    let config = home.join(config_dir_name());
    config.is_dir().then(|| JdtlsDist { home: home.to_path_buf(), launcher, config })
}

/// Carpeta donde instala CaesarCode su copia de jdtls.
pub fn install_dir(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("jdtls").join("dist")
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from)
}

/// Carpetas `server` de la extensión de Java de editores basados en VS Code (la más reciente primero).
fn editor_extension_homes() -> Vec<PathBuf> {
    let Some(home) = home_dir() else { return Vec::new() };
    let mut out = Vec::new();
    for ed in [".vscode", ".vscode-insiders", ".cursor", ".windsurf", ".vscode-oss"] {
        let Ok(rd) = std::fs::read_dir(home.join(ed).join("extensions")) else { continue };
        let mut found: Vec<PathBuf> = rd
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("redhat.java-"))
            .map(|e| e.path().join("server"))
            .collect();
        found.sort();
        found.reverse();
        out.extend(found);
    }
    out
}

pub fn find_dist(app_data_dir: &Path) -> Option<JdtlsDist> {
    let mut homes: Vec<PathBuf> = Vec::new();
    if let Some(h) = std::env::var_os("JDTLS_HOME") {
        homes.push(PathBuf::from(h));
    }
    homes.push(install_dir(app_data_dir));
    homes.extend(editor_extension_homes());
    homes.iter().find_map(|h| dist_from_home(h))
}

/// `java` de `JAVA_HOME` o del PATH.
pub fn find_java() -> Option<PathBuf> {
    if let Some(jh) = std::env::var_os("JAVA_HOME") {
        let exe = PathBuf::from(jh).join("bin").join(if cfg!(windows) { "java.exe" } else { "java" });
        if exe.is_file() {
            return Some(exe);
        }
    }
    which::which("java").ok()
}

/// Argumentos de `java` para arrancar la distribución. `config` debe ser una copia escribible.
pub fn launch_args(dist: &JdtlsDist, config: &Path, data: &Path, lombok: Option<&Path>) -> Vec<String> {
    let s = |p: &Path| p.to_string_lossy().into_owned();
    let mut args = vec![
        "-Declipse.application=org.eclipse.jdt.ls.core.id1".into(),
        "-Dosgi.bundles.defaultStartLevel=4".into(),
        "-Declipse.product=org.eclipse.jdt.ls.core.product".into(),
        "-Dlog.level=WARNING".into(),
        // Flags de jdtls oficial: heap inicial pequeño y GC con pocos hilos (el defecto de la JVM reserva más).
        "-XX:+UseParallelGC".into(),
        "-XX:GCTimeRatio=4".into(),
        "-XX:AdaptiveSizePolicyWeight=90".into(),
        "-Xms100m".into(),
        "-Xmx1G".into(),
        "--add-modules=ALL-SYSTEM".into(),
        "--add-opens".into(),
        "java.base/java.util=ALL-UNNAMED".into(),
        "--add-opens".into(),
        "java.base/java.lang=ALL-UNNAMED".into(),
        "-jar".into(),
        s(&dist.launcher),
        "-configuration".into(),
        s(config),
        "-data".into(),
        s(data),
    ];
    if let Some(l) = lombok {
        // Las opciones de JVM van antes de `-jar`.
        let at = args.iter().position(|a| a == "-jar").unwrap_or(0);
        args.insert(at, format!("-javaagent:{}", s(l)));
    }
    args
}

/// Versión «1.18.34» → clave comparable numéricamente.
fn version_key(v: &str) -> Vec<u32> {
    v.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).map(|p| p.parse().unwrap_or(0)).collect()
}

/// `lombok-<versión>.jar` más reciente del repositorio Maven local (`~/.m2`). Es lo que hace la extensión de
/// VS Code: usa el Lombok que ya descargó el proyecto como `-javaagent` de jdtls.
pub fn find_lombok() -> Option<PathBuf> {
    let m2 = std::env::var_os("M2_REPO")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|h| h.join(".m2").join("repository")))?;
    find_lombok_in(&m2)
}

pub fn find_lombok_in(m2_repo: &Path) -> Option<PathBuf> {
    let base = m2_repo.join("org").join("projectlombok").join("lombok");
    let mut vers: Vec<(Vec<u32>, PathBuf)> = std::fs::read_dir(&base)
        .ok()?
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let v = e.file_name().to_string_lossy().into_owned();
            let jar = e.path().join(format!("lombok-{v}.jar"));
            jar.is_file().then(|| (version_key(&v), jar))
        })
        .collect();
    vers.sort();
    vers.pop().map(|(_, j)| j)
}

/// Copia `config_<so>` a `<data>/config` (jdtls escribe en su carpeta de configuración y la de la
/// extensión/instalación puede ser de solo lectura o compartida entre workspaces).
pub fn prepare_config(dist: &JdtlsDist, data: &Path) -> std::io::Result<PathBuf> {
    let dst = data.join("config");
    if !dst.join("config.ini").is_file() {
        copy_dir(&dist.config, &dst)?;
    }
    Ok(dst)
}

fn copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let to = dst.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &to)?;
        } else {
            std::fs::copy(e.path(), to)?;
        }
    }
    Ok(())
}

/// Carpetas con `pom.xml`/`build.gradle*`/`settings.gradle*` bajo `root` (incluida), para saber
/// cuántos módulos de un monorepo importará jdtls. Acotado en profundidad y nº de carpetas.
pub fn scan_build_modules(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    let mut visited = 0usize;
    while let Some((dir, depth)) = stack.pop() {
        visited += 1;
        if visited > SCAN_MAX_DIRS {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let mut has_build = false;
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if depth < SCAN_DEPTH && !SKIP_DIRS.contains(&name.as_str()) && !name.starts_with('.') {
                    stack.push((e.path(), depth + 1));
                }
            } else if BUILD_FILES.contains(&name.as_str()) {
                has_build = true;
            }
        }
        if has_build {
            found.push(dir);
        }
    }
    found.sort();
    found
}

/// Mensaje corto para la barra de estado al arrancar jdtls sobre `root`.
pub fn import_message(root: &Path) -> String {
    let n = scan_build_modules(root).len();
    match n {
        0 => "Sin pom.xml/build.gradle: solo se analizan los archivos sueltos".into(),
        1 => "Importando 1 proyecto Maven/Gradle…".into(),
        n => format!("Importando {n} módulos Maven/Gradle…"),
    }
}

/// Por qué no se puede arrancar jdtls (para el aviso de la barra de estado).
pub fn unavailable_reason(app_data_dir: &Path) -> String {
    if find_dist(app_data_dir).is_some() && find_java().is_none() {
        "Se encontró jdtls pero falta Java (JDK 21+): define JAVA_HOME o añade java al PATH".into()
    } else {
        "jdtls no está instalado: instálalo con «Instalar jdtls» (descarga ~50 MB) o define JDTLS_HOME".into()
    }
}

/// Descarga y descomprime jdtls en `<app data>/jdtls/dist`. Devuelve la carpeta instalada.
pub async fn install(app_data_dir: &Path) -> AppResult<PathBuf> {
    let err = |e: &dyn std::fmt::Display| AppError::Other(format!("Descarga de jdtls: {e}"));
    let mut resp = reqwest::Client::new()
        .get(JDTLS_URL)
        .header("User-Agent", "CaesarCode")
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| err(&e))?;
    let mut data: Vec<u8> = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| err(&e))? {
        data.extend_from_slice(&chunk);
        if data.len() > MAX_DOWNLOAD {
            return Err(AppError::Other("jdtls: archivo demasiado grande".into()));
        }
    }
    let dest = install_dir(app_data_dir);
    crate::util::run_blocking(move || {
        if !data.starts_with(&[0x1f, 0x8b]) {
            return Err(AppError::Other("jdtls: el archivo descargado no es un tar.gz".into()));
        }
        let tmp = dest.with_extension("part");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp)?;
        let gz = flate2::read::GzDecoder::new(std::io::Cursor::new(data));
        // `unpack` rechaza rutas con `..` o absolutas.
        if let Err(e) = tar::Archive::new(gz).unpack(&tmp) {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(AppError::Other(format!("jdtls: no se pudo descomprimir: {e}")));
        }
        if dist_from_home(&tmp).is_none() {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(AppError::Other("jdtls: la distribución descargada está incompleta".into()));
        }
        let _ = std::fs::remove_dir_all(&dest);
        std::fs::rename(&tmp, &dest)?;
        Ok(dest)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "").unwrap();
    }

    #[test]
    fn dist_needs_launcher_and_config() {
        let d = tempfile::tempdir().unwrap();
        assert!(dist_from_home(d.path()).is_none());
        touch(&d.path().join("plugins/org.eclipse.equinox.launcher_1.6.900.v2024.jar"));
        assert!(dist_from_home(d.path()).is_none());
        std::fs::create_dir_all(d.path().join(config_dir_name())).unwrap();
        let dist = dist_from_home(d.path()).unwrap();
        assert!(dist.launcher.to_string_lossy().contains("equinox.launcher_"));
        let args = launch_args(&dist, Path::new("/c"), Path::new("/d"), Some(Path::new("/m/lombok.jar")));
        let agent = args.iter().position(|a| a.starts_with("-javaagent:")).unwrap();
        assert!(agent < args.iter().position(|a| a == "-jar").unwrap());
        assert!(args.windows(2).any(|w| w[0] == "-jar" && w[1].contains("equinox.launcher_")));
        assert!(args.windows(2).any(|w| w[0] == "-data" && w[1] == "/d"));
    }

    #[test]
    fn picks_newest_lombok_numerically() {
        let d = tempfile::tempdir().unwrap();
        for v in ["1.18.9", "1.18.34", "1.18.30"] {
            touch(&d.path().join(format!("org/projectlombok/lombok/{v}/lombok-{v}.jar")));
        }
        std::fs::create_dir_all(d.path().join("org/projectlombok/lombok/1.99.0")).unwrap(); // sin jar
        let j = find_lombok_in(d.path()).unwrap();
        assert!(j.to_string_lossy().contains("1.18.34"), "{j:?}");
        assert!(find_lombok_in(&d.path().join("nada")).is_none());
    }

    #[test]
    fn prepare_config_copies_once() {
        let d = tempfile::tempdir().unwrap();
        touch(&d.path().join("home/plugins/org.eclipse.equinox.launcher_1.jar"));
        touch(&d.path().join(format!("home/{}/config.ini", config_dir_name())));
        let dist = dist_from_home(&d.path().join("home")).unwrap();
        let data = d.path().join("data");
        let cfg = prepare_config(&dist, &data).unwrap();
        assert!(cfg.join("config.ini").is_file());
    }

    #[test]
    fn scans_multi_module_monorepo() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        touch(&r.join("USERS-COGNITO-SERVICE/pom.xml"));
        touch(&r.join("ORDERS/build.gradle"));
        touch(&r.join("ORDERS/sub/pom.xml"));
        touch(&r.join("node_modules/x/pom.xml"));
        touch(&r.join("USERS-COGNITO-SERVICE/target/pom.xml"));
        let mods = scan_build_modules(r);
        assert_eq!(mods.len(), 3, "{mods:?}");
        assert!(import_message(r).contains("3 módulos"));
        assert!(import_message(&r.join("empty")).contains("Sin pom.xml"));
    }
}
