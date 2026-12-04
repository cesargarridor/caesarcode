//! Spring Boot / Java "al estilo IntelliJ": JDK + módulo (`-cp`) + clase main + opciones de VM,
//! perfiles y argumentos. Compila con Maven, resuelve el classpath y arranca `java -cp … Main`
//! (con "Shorten command line": JAR manifest / argfile / ninguno).

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use super::RunConfig;
use crate::error::{AppError, AppResult};
use crate::services::config::bad_cwd;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum Shorten {
    /// `java -cp classpath.jar Main` (funciona en Java 8+).
    #[default]
    Jar,
    /// `java @argfile Main` (Java 9+).
    Argfile,
    /// `java -cp a;b;c Main` (puede superar el límite de Windows).
    None,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct JavaRun {
    /// Clase con `main` (FQCN).
    #[serde(default)]
    pub main_class: String,
    /// Carpeta del módulo Maven, relativa al root ("" = root). Equivale al `-cp <módulo>` de IntelliJ.
    #[serde(default)]
    pub module: String,
    /// JDK (JAVA_HOME). None = el `java` del PATH / JAVA_HOME del sistema.
    #[serde(default)]
    pub java_home: Option<String>,
    /// Opciones de VM (`-Xmx512m -Dx=y`), se pasan tal cual.
    #[serde(default)]
    pub vm_options: String,
    /// Perfiles activos separados por coma (`-Dspring.profiles.active`).
    #[serde(default)]
    pub active_profiles: String,
    #[serde(default)]
    pub shorten: Shorten,
    /// "Add dependencies with provided scope to classpath".
    #[serde(default)]
    pub include_provided: bool,
}

fn valid_class(s: &str) -> bool {
    !s.is_empty()
        && s.split('.').all(|p| {
            let mut cs = p.chars();
            cs.next().is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$') && cs.all(|c| c.is_alphanumeric() || c == '_' || c == '$')
        })
}

pub fn validate(j: &JavaRun) -> AppResult<()> {
    if !valid_class(j.main_class.trim()) {
        return Err(AppError::InvalidArgument(format!("clase main inválida: '{}'", j.main_class)));
    }
    if bad_cwd(&j.module) {
        return Err(AppError::InvalidArgument("el módulo debe ser una carpeta relativa al workspace".into()));
    }
    if !j.active_profiles.chars().all(|c| c.is_alphanumeric() || matches!(c, ',' | '-' | '_' | '.' | ' ')) {
        return Err(AppError::InvalidArgument("perfiles activos: solo nombres separados por comas".into()));
    }
    if j.vm_options.contains(['\n', '\r']) {
        return Err(AppError::InvalidArgument("las opciones de VM van en una sola línea".into()));
    }
    Ok(())
}

fn exe(home: &Path) -> PathBuf {
    home.join("bin").join(if cfg!(windows) { "java.exe" } else { "java" })
}

fn q(p: &Path) -> String {
    format!("\"{}\"", p.to_string_lossy())
}

/// `mvnw(.cmd)` del módulo o del root; si no hay wrapper, `mvn` del PATH.
fn maven(root: &Path, module_dir: &Path) -> AppResult<PathBuf> {
    let w = if cfg!(windows) { "mvnw.cmd" } else { "mvnw" };
    for d in [module_dir, root] {
        let p = d.join(w);
        if p.is_file() {
            return Ok(p);
        }
    }
    which::which("mvn").map_err(|_| AppError::Service("no encuentro Maven: añade `mvnw` al proyecto o instala `mvn` en el PATH".into()))
}

/// Contexto de la preparación (compilar/resolver): entorno efectivo, salida visible y cancelación.
pub struct Prep<'a> {
    pub env: &'a std::collections::HashMap<String, String>,
    pub log: &'a mut dyn FnMut(&str),
    pub cancelled: &'a dyn Fn() -> bool,
}

/// Ejecuta Maven/Gradle volcando su salida al log línea a línea; error con las últimas líneas si falla.
fn run_build_tool(tool: &str, cmd: Command, prep: &mut Prep) -> AppResult<()> {
    let shown = format!(
        "{} {}",
        cmd.get_program().to_string_lossy(),
        cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ")
    );
    let jh = cmd.get_envs().find(|(k, _)| *k == "JAVA_HOME").and_then(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()));
    (prep.log)(&format!(
        "[CaesarCode] $ {shown}  (cwd: {}, JAVA_HOME: {})",
        cmd.get_current_dir().map(|d| d.display().to_string()).unwrap_or_default(),
        jh.or_else(|| std::env::var("JAVA_HOME").ok()).unwrap_or_else(|| "(del PATH)".into())
    ));
    let cancelled = prep.cancelled;
    let r = crate::util::proc::run_streaming(cmd, &mut *prep.log, cancelled).map_err(|e| AppError::Service(format!("no pude ejecutar {tool}: {e}")))?;
    if r.cancelled {
        return Err(AppError::Service("cancelado".into()));
    }
    if r.code != Some(0) {
        return Err(AppError::Service(format!(
            "{tool} falló (código {}) al compilar/resolver el módulo:\n{}",
            r.code.map(|c| c.to_string()).unwrap_or_else(|| "?".into()),
            tail(&r.tail.join("\n"), 25)
        )));
    }
    Ok(())
}

fn tail(s: &str, n: usize) -> String {
    let lines: Vec<&str> = s.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

fn is_gradle(root: &Path, module_dir: &Path) -> bool {
    !module_dir.join("pom.xml").is_file() && [module_dir, root].iter().any(|d| d.join("build.gradle").is_file() || d.join("build.gradle.kts").is_file())
}

/// `gradlew(.bat)` del módulo o del root; si no hay wrapper, `gradle` del PATH.
fn gradle(root: &Path, module_dir: &Path) -> AppResult<PathBuf> {
    let w = if cfg!(windows) { "gradlew.bat" } else { "gradlew" };
    for d in [module_dir, root] {
        let p = d.join(w);
        if p.is_file() {
            return Ok(p);
        }
    }
    which::which("gradle").map_err(|_| AppError::Service("no encuentro Gradle: añade `gradlew` al proyecto o instala `gradle` en el PATH".into()))
}

const GRADLE_INIT: &str = "allprojects { p -> p.afterEvaluate { if (p.plugins.hasPlugin('java')) { p.tasks.register('caesarClasspath') { dependsOn 'classes'; doLast { new File(System.getProperty('caesar.cp.out')).text = p.sourceSets.main.runtimeClasspath.asPath } } } } }
";

/// Gradle: compila y vuelca `runtimeClasspath` (clases + recursos + dependencias) con un init script.
fn resolve_classpath_gradle(root: &Path, module_dir: &Path, java_home: Option<&Path>, prep: &mut Prep, out: &Path) -> AppResult<Vec<PathBuf>> {
    let gw = gradle(root, module_dir)?;
    let init = out.with_file_name("caesar-init.gradle");
    std::fs::write(&init, GRADLE_INIT)?;
    let mut cmd = Command::new(&gw);
    crate::util::proc::no_window(&mut cmd);
    cmd.current_dir(module_dir).args(["--console=plain", "-I"]).arg(&init);
    cmd.arg(format!("-Dcaesar.cp.out={}", out.to_string_lossy())).arg("caesarClasspath");
    cmd.envs(prep.env);
    if let Some(h) = java_home {
        cmd.env("JAVA_HOME", h);
    }
    run_build_tool("Gradle", cmd, prep)?;
    let raw = std::fs::read_to_string(out).map_err(|e| AppError::Service(format!("Gradle no generó el classpath: {e}")))?;
    Ok(std::env::split_paths(raw.trim()).filter(|p| !p.as_os_str().is_empty()).collect())
}

/// Compila el módulo y devuelve el classpath (clases del módulo primero).
fn resolve_classpath(root: &Path, module_dir: &Path, java_home: Option<&Path>, prep: &mut Prep, out: &Path, j: &JavaRun) -> AppResult<Vec<PathBuf>> {
    if is_gradle(root, module_dir) {
        return resolve_classpath_gradle(root, module_dir, java_home, prep, out);
    }
    let mvn = maven(root, module_dir)?;
    let mut cmd = Command::new(&mvn);
    crate::util::proc::no_window(&mut cmd);
    cmd.current_dir(module_dir).args(["-B", "compile", "dependency:build-classpath"]);
    cmd.arg(format!("-Dmdep.outputFile={}", out.to_string_lossy()));
    if !j.include_provided {
        cmd.arg("-Dmdep.includeScope=runtime");
    }
    cmd.envs(prep.env);
    if let Some(h) = java_home {
        cmd.env("JAVA_HOME", h);
    }
    run_build_tool("Maven", cmd, prep)?;
    let raw = std::fs::read_to_string(out).map_err(|e| AppError::Service(format!("Maven no generó el classpath: {e}")))?;
    let mut cp = vec![module_dir.join("target").join("classes")];
    cp.extend(std::env::split_paths(raw.trim()).filter(|p| !p.as_os_str().is_empty()));
    Ok(cp)
}

/// Escribe un JAR cuyo manifest lleva el classpath (Class-Path, líneas de ≤72 bytes).
fn write_manifest_jar(path: &Path, cp: &[PathBuf]) -> AppResult<()> {
    let urls: Vec<String> = cp
        .iter()
        .filter_map(|p| {
            if p.is_dir() {
                url::Url::from_directory_path(p).ok()
            } else {
                url::Url::from_file_path(p).ok()
            }
        })
        .map(|u| u.to_string())
        .collect();
    let line = format!("Class-Path: {}", urls.join(" "));
    let mut mf = String::from("Manifest-Version: 1.0\r\n");
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut first = true;
    while i < bytes.len() {
        let room = if first { 72 } else { 71 };
        let end = (i + room).min(bytes.len());
        if !first {
            mf.push(' ');
        }
        mf.push_str(&line[i..end]); // URLs en ASCII (percent-encoded): corte seguro por byte
        mf.push_str("\r\n");
        i = end;
        first = false;
    }
    mf.push_str("\r\n");
    let f = std::fs::File::create(path)?;
    let mut z = zip::ZipWriter::new(f);
    z.start_file("META-INF/MANIFEST.MF", zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored))
        .map_err(|e| AppError::Service(e.to_string()))?;
    z.write_all(mf.as_bytes())?;
    z.finish().map_err(|e| AppError::Service(e.to_string()))?;
    Ok(())
}

/// Resuelve classpath y devuelve la línea final `java … Main args`. Bloquea (Maven): llamar fuera del hilo async.
/// La salida de Maven/Gradle va a `prep.log` y se usa el entorno efectivo de `prep`.
pub fn build_command_logged(root: &Path, c: &RunConfig, j: &JavaRun, prep: &mut Prep) -> AppResult<String> {
    validate(j)?;
    let module_dir = root.join(&j.module);
    if !module_dir.is_dir() {
        return Err(AppError::NotFound(format!("módulo '{}'", j.module)));
    }
    let java_home = j.java_home.as_deref().filter(|s| !s.trim().is_empty()).map(PathBuf::from);
    let java = match &java_home {
        Some(h) if exe(h).is_file() => q(&exe(h)),
        Some(h) => return Err(AppError::NotFound(format!("el JDK {} no tiene bin/java", h.display()))),
        None => "java".to_string(),
    };
    let dir = root.join(".caesar").join("run").join(&c.id);
    std::fs::create_dir_all(&dir)?;
    let cp = resolve_classpath(root, &module_dir, java_home.as_deref(), prep, &dir.join("cp.txt"), j)?;

    let mut parts = vec![java];
    if !j.vm_options.trim().is_empty() {
        parts.push(j.vm_options.trim().to_string());
    }
    let profiles: Vec<&str> = j.active_profiles.split([',', ' ']).filter(|s| !s.is_empty()).collect();
    if !profiles.is_empty() {
        parts.push(format!("-Dspring.profiles.active={}", profiles.join(",")));
    }
    match j.shorten {
        Shorten::Jar => {
            let jar = dir.join("classpath.jar");
            write_manifest_jar(&jar, &cp)?;
            parts.push(format!("-cp {}", q(&jar)));
        }
        Shorten::Argfile => {
            let af = dir.join("classpath.argfile");
            let joined = std::env::join_paths(&cp).map_err(|e| AppError::Service(e.to_string()))?;
            let esc = joined.to_string_lossy().replace('\\', "\\\\");
            std::fs::write(&af, format!("-cp\n\"{esc}\"\n"))?;
            parts.push(format!("\"@{}\"", af.to_string_lossy()));
        }
        Shorten::None => {
            let joined = std::env::join_paths(&cp).map_err(|e| AppError::Service(e.to_string()))?;
            parts.push(format!("-cp \"{}\"", joined.to_string_lossy()));
        }
    }
    parts.push(j.main_class.trim().to_string());
    if !c.args.trim().is_empty() {
        parts.push(c.args.trim().to_string());
    }
    Ok(parts.join(" "))
}

// ---------------------------------------------------------------------------------------------
// Inspección para la UI: JDKs instalados, módulos Maven y clases con `main`.
// ---------------------------------------------------------------------------------------------

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JdkInfo {
    pub home: String,
    /// "17.0.9" / "1.8.0_392"
    pub version: String,
    pub label: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JavaModule {
    /// Relativa al root ("" = root).
    pub dir: String,
    pub name: String,
    /// FQCN de clases con `@SpringBootApplication` o `public static void main`, las Spring primero.
    pub mains: Vec<String>,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct JavaInspect {
    pub sdks: Vec<JdkInfo>,
    pub modules: Vec<JavaModule>,
}

fn jdk_version(home: &Path) -> Option<String> {
    let text = std::fs::read_to_string(home.join("release")).ok()?;
    let l = text.lines().find(|l| l.starts_with("JAVA_VERSION="))?;
    Some(l.trim_start_matches("JAVA_VERSION=").trim_matches('"').to_string())
}

fn push_jdk(out: &mut Vec<JdkInfo>, home: PathBuf) {
    if !exe(&home).is_file() {
        return;
    }
    let key = home.to_string_lossy().to_string();
    if out.iter().any(|j| j.home == key) {
        return;
    }
    let version = jdk_version(&home).unwrap_or_default();
    let name = home.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let label = if version.is_empty() { name } else { format!("{version} — {name}") };
    out.push(JdkInfo { home: key, version, label });
}

pub fn find_jdks() -> Vec<JdkInfo> {
    let mut out = Vec::new();
    if let Ok(h) = std::env::var("JAVA_HOME") {
        push_jdk(&mut out, PathBuf::from(h));
    }
    let mut parents: Vec<PathBuf> = Vec::new();
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
    if let Some(h) = &home {
        parents.push(h.join(".jdks"));
        parents.push(h.join(".sdkman").join("candidates").join("java"));
        parents.push(h.join(".gradle").join("jdks"));
    }
    if cfg!(windows) {
        for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Some(pf) = std::env::var_os(var).map(PathBuf::from) {
                for v in ["Java", "Eclipse Adoptium", "Microsoft", "Amazon Corretto", "Zulu", "BellSoft", "Semeru", "Programs/Eclipse Adoptium"] {
                    parents.push(pf.join(v));
                }
            }
        }
    } else {
        for p in ["/usr/lib/jvm", "/Library/Java/JavaVirtualMachines", "/opt/homebrew/opt", "/usr/local/opt"] {
            parents.push(PathBuf::from(p));
        }
    }
    for parent in parents {
        let Ok(rd) = std::fs::read_dir(&parent) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_dir() {
                continue;
            }
            push_jdk(&mut out, p.clone());
            push_jdk(&mut out, p.join("Contents").join("Home")); // macOS
        }
    }
    out.sort_by(|a, b| b.version.cmp(&a.version));
    out
}

const SKIP_DIRS: &[&str] = &["node_modules", "target", "build", ".git", ".idea", ".caesar", "dist", ".gradle"];

fn modules(root: &Path, dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if dir.join("pom.xml").is_file() || dir.join("build.gradle").is_file() || dir.join("build.gradle.kts").is_file() {
        out.push(dir.to_path_buf());
    }
    if depth == 0 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let n = e.file_name().to_string_lossy().into_owned();
        if p.is_dir() && !n.starts_with('.') && !SKIP_DIRS.contains(&n.as_str()) {
            modules(root, &p, depth - 1, out);
        }
    }
}

fn collect_java(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth == 0 || out.len() > 4000 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_java(&p, depth - 1, out);
        } else if p.extension().is_some_and(|x| x == "java") {
            out.push(p);
        }
    }
}

/// FQCN de la clase si el archivo tiene `main`; `(fqcn, es_spring)`.
fn main_class_of(file: &Path) -> Option<(String, bool)> {
    let meta = std::fs::metadata(file).ok()?;
    if meta.len() > 512 * 1024 {
        return None;
    }
    let text = std::fs::read_to_string(file).ok()?;
    let spring = text.contains("@SpringBootApplication");
    if !spring && !text.contains("static void main") {
        return None;
    }
    let pkg = text.lines().map(str::trim).find_map(|l| l.strip_prefix("package ").map(|r| r.trim_end_matches(';').trim().to_string()));
    let stem = file.file_stem()?.to_string_lossy().into_owned();
    Some((match pkg {
        Some(p) if !p.is_empty() => format!("{p}.{stem}"),
        _ => stem,
    }, spring))
}

/// Comando estilo IntelliJ para un servicio Spring Boot/Maven autodetectado (módulo = su `cwd`).
/// `None` si no se encuentra la clase main: entonces se conserva el `mvnw spring-boot:run` detectado.
/// `None` = no hay módulo/clase main reconocibles (se usa el comando detectado tal cual);
/// `Some(Err)` = Maven/Gradle falló (el error ya está en el log).
pub fn detected_spring_command_logged(root: &Path, svc: &crate::services::ServiceConfig, prep: &mut Prep) -> Option<AppResult<String>> {
    let module = svc.cwd.replace('\u{5c}', "/");
    let info = inspect(root);
    let main = info.modules.iter().find(|m| m.dir == module)?.mains.first()?.clone();
    let j = JavaRun { main_class: main, module, ..Default::default() };
    let c = super::RunConfig {
        id: svc.id.clone(),
        name: svc.name.clone(),
        kind: super::RunKind::SpringBoot,
        cwd: svc.cwd.clone(),
        command: "java".into(),
        args: String::new(),
        env: Default::default(),
        env_file: None,
        port: svc.port,
        show_in_services: true,
        java: Some(j.clone()),
        python: None,
        detected_id: None,
    };
    Some(build_command_logged(root, &c, &j, prep))
}

pub fn inspect(root: &Path) -> JavaInspect {
    let mut dirs = Vec::new();
    modules(root, root, 4, &mut dirs);
    let mods = dirs
        .into_iter()
        .map(|d| {
            let mut files = Vec::new();
            collect_java(&d.join("src").join("main").join("java"), 12, &mut files);
            let mut found: Vec<(String, bool)> = files.iter().filter_map(|f| main_class_of(f)).collect();
            found.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            let rel = d.strip_prefix(root).unwrap_or(&d).to_string_lossy().replace('\\', "/");
            let name = d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            JavaModule { dir: rel, name, mains: found.into_iter().map(|f| f.0).collect() }
        })
        .collect();
    JavaInspect { sdks: find_jdks(), modules: mods }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_and_option_validation() {
        let ok = JavaRun { main_class: "com.service.ClienteService.ClienteServiceApplication".into(), ..Default::default() };
        assert!(validate(&ok).is_ok());
        for bad in ["", "a b", "com..X", "x;rm -rf /", "1abc"] {
            assert!(validate(&JavaRun { main_class: bad.into(), ..ok.clone() }).is_err(), "{bad}");
        }
        assert!(validate(&JavaRun { module: "../x".into(), ..ok.clone() }).is_err());
        assert!(validate(&JavaRun { active_profiles: "dev;calc".into(), ..ok.clone() }).is_err());
        assert!(validate(&JavaRun { vm_options: "-Xmx1g\n&calc".into(), ..ok }).is_err());
    }

    #[test]
    fn manifest_jar_wraps_class_path_lines() {
        let d = std::env::temp_dir().join(format!("cc-java-jar-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let mut cp = vec![d.clone()];
        for i in 0..20 {
            let f = d.join(format!("lib con espacio {i}.jar"));
            std::fs::write(&f, "").unwrap();
            cp.push(f);
        }
        let jar = d.join("cp.jar");
        write_manifest_jar(&jar, &cp).unwrap();
        let mut z = zip::ZipArchive::new(std::fs::File::open(&jar).unwrap()).unwrap();
        let mut s = String::new();
        std::io::Read::read_to_string(&mut z.by_name("META-INF/MANIFEST.MF").unwrap(), &mut s).unwrap();
        assert!(s.lines().all(|l| l.len() <= 72), "{s}");
        let joined = s.replace("\r\n ", "");
        assert!(joined.contains("%20") && joined.contains("Class-Path: file:///"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn finds_spring_main() {
        let d = std::env::temp_dir().join(format!("cc-java-ins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let src = d.join("svc").join("src/main/java/com/x");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(d.join("svc/pom.xml"), "<project/>").unwrap();
        std::fs::write(src.join("App.java"), "package com.x;\n@SpringBootApplication\npublic class App { public static void main(String[] a){} }").unwrap();
        std::fs::write(src.join("Tool.java"), "package com.x;\npublic class Tool { public static void main(String[] a){} }").unwrap();
        let i = inspect(&d);
        assert_eq!(i.modules.len(), 1);
        assert_eq!(i.modules[0].dir, "svc");
        assert_eq!(i.modules[0].mains, ["com.x.App", "com.x.Tool"]);
        let _ = std::fs::remove_dir_all(&d);
    }
}

#[cfg(test)]
mod gradle_tests {
    use super::*;

    #[test]
    fn gradle_modules_are_listed_and_detected() {
        let d = std::env::temp_dir().join(format!("caesar-gradle-{}", std::process::id()));
        let m = d.join("svc");
        std::fs::create_dir_all(m.join("src/main/java/app")).unwrap();
        std::fs::write(m.join("build.gradle"), "plugins { id 'java' }").unwrap();
        std::fs::write(m.join("src/main/java/app/App.java"), "package app;
@SpringBootApplication\npublic class App { public static void main(String[] a) {} }").unwrap();
        let info = inspect(&d);
        assert!(info.modules.iter().any(|x| x.dir == "svc" && x.mains.iter().any(|c| c == "app.App")));
        assert!(is_gradle(&d, &m));
        std::fs::remove_dir_all(&d).ok();
    }
}
