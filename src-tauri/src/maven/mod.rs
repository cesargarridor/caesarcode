//! Panel Maven al estilo IntelliJ: detección de módulos (`pom.xml`), lectura del pom (perfiles,
//! plugins, dependencias) y construcción de la línea `mvn …` que se lanza como servicio efímero.

pub mod commands;

use std::path::{Path, PathBuf};
use std::time::Duration;

use quick_xml::events::Event;
use quick_xml::Reader;
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::services::config::bad_cwd;

const SKIP_DIRS: &[&str] = &["node_modules", "target", "build", ".git", ".idea", ".caesar", "dist", ".gradle"];
/// Profundidad máxima de búsqueda de `pom.xml` bajo la raíz.
const SCAN_DEPTH: usize = 4;
const MAX_MODULES: usize = 200;

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct MavenProfile {
    pub id: String,
    pub active_by_default: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MavenPlugin {
    pub group_id: String,
    pub artifact_id: String,
    pub version: String,
    /// Prefijo de goal (`spring-boot`, `surefire`…).
    pub prefix: String,
    /// Goals completos (`spring-boot:run`) conocidos para el plugin.
    pub goals: Vec<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MavenDependency {
    pub group_id: String,
    pub artifact_id: String,
    pub version: String,
    pub scope: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MavenModule {
    /// Carpeta del módulo relativa a la raíz ("" = raíz), separador `/`.
    pub dir: String,
    /// `artifactId` (o nombre de carpeta si el pom no lo declara).
    pub name: String,
    pub group_id: String,
    pub version: String,
    pub packaging: String,
    /// Carpetas (relativas a la raíz) de los submódulos declarados en `<modules>`.
    pub children: Vec<String>,
    pub profiles: Vec<MavenProfile>,
    pub plugins: Vec<MavenPlugin>,
    pub dependencies: Vec<MavenDependency>,
    pub spring_boot: bool,
    /// Hay `mvnw` en el módulo o la raíz.
    pub wrapper: bool,
    /// El pom no se pudo leer (XML roto): el nodo sigue apareciendo, sin detalle.
    pub error: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MavenProject {
    pub root: String,
    pub modules: Vec<MavenModule>,
}

#[derive(Default, Debug, PartialEq)]
pub struct PomInfo {
    pub group_id: String,
    pub artifact_id: String,
    pub version: String,
    pub packaging: String,
    pub parent_artifact: String,
    pub modules: Vec<String>,
    pub profiles: Vec<MavenProfile>,
    pub plugins: Vec<(String, String, String)>,
    pub dependencies: Vec<MavenDependency>,
}

/// Lee los datos útiles de un `pom.xml` sin resolver herencia ni propiedades.
pub fn parse_pom(text: &str) -> Result<PomInfo, String> {
    let mut r = Reader::from_str(text);
    r.config_mut().trim_text(true);
    let mut path: Vec<String> = Vec::new();
    let mut info = PomInfo::default();
    let mut plugin: Option<(String, String, String)> = None;
    let mut dep: Option<MavenDependency> = None;
    let mut profile: Option<MavenProfile> = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                path.push(name);
                match path.join("/").as_str() {
                    "project/build/plugins/plugin" => plugin = Some(Default::default()),
                    "project/dependencies/dependency" => {
                        dep = Some(MavenDependency { group_id: String::new(), artifact_id: String::new(), version: String::new(), scope: String::new() })
                    }
                    "project/profiles/profile" => profile = Some(MavenProfile::default()),
                    _ => {}
                }
            }
            Ok(Event::End(_)) => {
                match path.join("/").as_str() {
                    "project/build/plugins/plugin" => {
                        if let Some(p) = plugin.take() {
                            if !p.1.is_empty() {
                                info.plugins.push(p);
                            }
                        }
                    }
                    "project/dependencies/dependency" => {
                        if let Some(d) = dep.take() {
                            if !d.artifact_id.is_empty() {
                                info.dependencies.push(d);
                            }
                        }
                    }
                    "project/profiles/profile" => {
                        if let Some(p) = profile.take() {
                            if !p.id.is_empty() {
                                info.profiles.push(p);
                            }
                        }
                    }
                    _ => {}
                }
                path.pop();
            }
            Ok(Event::Text(t)) => {
                let v = t.unescape().map(|c| c.trim().to_string()).unwrap_or_default();
                if v.is_empty() {
                    continue;
                }
                match path.join("/").as_str() {
                    "project/groupId" => info.group_id = v,
                    "project/artifactId" => info.artifact_id = v,
                    "project/version" => info.version = v,
                    "project/packaging" => info.packaging = v,
                    "project/parent/artifactId" => info.parent_artifact = v,
                    "project/parent/groupId" if info.group_id.is_empty() => info.group_id = v,
                    "project/parent/version" if info.version.is_empty() => info.version = v,
                    "project/modules/module" => info.modules.push(v),
                    "project/build/plugins/plugin/groupId" => {
                        if let Some(p) = plugin.as_mut() {
                            p.0 = v;
                        }
                    }
                    "project/build/plugins/plugin/artifactId" => {
                        if let Some(p) = plugin.as_mut() {
                            p.1 = v;
                        }
                    }
                    "project/build/plugins/plugin/version" => {
                        if let Some(p) = plugin.as_mut() {
                            p.2 = v;
                        }
                    }
                    "project/dependencies/dependency/groupId" => {
                        if let Some(d) = dep.as_mut() {
                            d.group_id = v;
                        }
                    }
                    "project/dependencies/dependency/artifactId" => {
                        if let Some(d) = dep.as_mut() {
                            d.artifact_id = v;
                        }
                    }
                    "project/dependencies/dependency/version" => {
                        if let Some(d) = dep.as_mut() {
                            d.version = v;
                        }
                    }
                    "project/dependencies/dependency/scope" => {
                        if let Some(d) = dep.as_mut() {
                            d.scope = v;
                        }
                    }
                    "project/profiles/profile/id" => {
                        if let Some(p) = profile.as_mut() {
                            p.id = v;
                        }
                    }
                    "project/profiles/profile/activation/activeByDefault" => {
                        if let Some(p) = profile.as_mut() {
                            p.active_by_default = v == "true";
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("pom.xml inválido: {e}")),
            _ => {}
        }
    }
    Ok(info)
}

/// Prefijo de goal de un plugin: `spring-boot-maven-plugin` → `spring-boot`, `maven-surefire-plugin` → `surefire`.
pub fn plugin_prefix(artifact_id: &str) -> String {
    let a = artifact_id.strip_prefix("maven-").unwrap_or(artifact_id);
    let a = a.strip_suffix("-maven-plugin").or_else(|| a.strip_suffix("-plugin")).unwrap_or(a);
    a.to_string()
}

/// Goals habituales de plugins conocidos (los demás se muestran sin goals).
pub fn known_goals(prefix: &str) -> Vec<String> {
    let goals: &[&str] = match prefix {
        "spring-boot" => &["run", "repackage", "build-image", "start", "stop"],
        "compiler" => &["compile", "testCompile"],
        "surefire" => &["test"],
        "failsafe" => &["integration-test", "verify"],
        "jar" => &["jar"],
        "war" => &["war"],
        "install" => &["install"],
        "deploy" => &["deploy"],
        "clean" => &["clean"],
        "resources" => &["resources", "testResources"],
        "dependency" => &["tree", "resolve", "analyze", "go-offline"],
        "jacoco" => &["prepare-agent", "report"],
        "flyway" => &["migrate", "info", "clean"],
        "liquibase" => &["update", "status"],
        "checkstyle" => &["check", "checkstyle"],
        "versions" => &["display-dependency-updates", "display-plugin-updates"],
        "exec" => &["java", "exec"],
        "jib" => &["build", "dockerBuild"],
        _ => &[],
    };
    goals.iter().map(|g| format!("{prefix}:{g}")).collect()
}

fn read_module(root: &Path, dir: &Path, wrapper: bool) -> MavenModule {
    let rel = dir.strip_prefix(root).unwrap_or(dir).to_string_lossy().replace('\\', "/");
    let fallback = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let text = std::fs::read_to_string(dir.join("pom.xml"));
    let parsed = text.map_err(|e| e.to_string()).and_then(|t| parse_pom(&t));
    match parsed {
        Ok(p) => {
            let plugins: Vec<MavenPlugin> = p
                .plugins
                .iter()
                .map(|(g, a, v)| {
                    let prefix = plugin_prefix(a);
                    MavenPlugin { group_id: g.clone(), artifact_id: a.clone(), version: v.clone(), goals: known_goals(&prefix), prefix }
                })
                .collect();
            let spring_boot = plugins.iter().any(|x| x.artifact_id == "spring-boot-maven-plugin")
                || p.parent_artifact == "spring-boot-starter-parent"
                || p.dependencies.iter().any(|d| d.artifact_id.starts_with("spring-boot-starter"));
            let children = p
                .modules
                .iter()
                .filter(|m| !bad_cwd(m))
                .map(|m| {
                    let joined = if rel.is_empty() { m.clone() } else { format!("{rel}/{m}") };
                    normalize(&joined)
                })
                .collect();
            MavenModule {
                dir: rel,
                name: if p.artifact_id.is_empty() { fallback } else { p.artifact_id },
                group_id: p.group_id,
                version: p.version,
                packaging: if p.packaging.is_empty() { "jar".into() } else { p.packaging },
                children,
                profiles: p.profiles,
                plugins,
                dependencies: p.dependencies,
                spring_boot,
                wrapper,
                error: None,
            }
        }
        Err(e) => MavenModule {
            dir: rel,
            name: fallback,
            group_id: String::new(),
            version: String::new(),
            packaging: "jar".into(),
            children: vec![],
            profiles: vec![],
            plugins: vec![],
            dependencies: vec![],
            spring_boot: false,
            wrapper,
            error: Some(e),
        },
    }
}

/// Quita `.` y `//` de una ruta relativa con `/`.
fn normalize(p: &str) -> String {
    p.split('/').filter(|s| !s.is_empty() && *s != ".").collect::<Vec<_>>().join("/")
}

fn find_poms(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if out.len() >= MAX_MODULES {
        return;
    }
    if dir.join("pom.xml").is_file() {
        out.push(dir.to_path_buf());
    }
    if depth == 0 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut subs: Vec<PathBuf> = rd
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            e.path().is_dir() && !n.starts_with('.') && !SKIP_DIRS.contains(&n.as_str())
        })
        .map(|e| e.path())
        .collect();
    subs.sort();
    for s in subs {
        find_poms(&s, depth - 1, out);
    }
}

fn wrapper_name() -> &'static str {
    if cfg!(windows) {
        "mvnw.cmd"
    } else {
        "mvnw"
    }
}

/// Módulos Maven de una raíz (hasta `SCAN_DEPTH` niveles).
pub fn scan(root: &Path) -> Vec<MavenModule> {
    let mut dirs = Vec::new();
    find_poms(root, SCAN_DEPTH, &mut dirs);
    let root_wrapper = root.join(wrapper_name()).is_file();
    dirs.iter().map(|d| read_module(root, d, root_wrapper || d.join(wrapper_name()).is_file())).collect()
}

/// `mvnw(.cmd)` del módulo o de la raíz; si no hay wrapper, `mvn` del PATH. Devuelve el ejecutable ya
/// listo para la línea de comandos (ruta citada si es un wrapper).
pub fn maven_exe(root: &Path, module_dir: &Path) -> AppResult<String> {
    for d in [module_dir, root] {
        let p = d.join(wrapper_name());
        if p.is_file() {
            return Ok(format!("\"{}\"", p.to_string_lossy()));
        }
    }
    which::which("mvn")
        .map(|_| "mvn".to_string())
        .map_err(|_| AppError::Service("no encuentro Maven: añade `mvnw` al proyecto o instala `mvn` en el PATH".into()))
}

/// Opciones de una ejecución desde el panel.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct MavenRunRequest {
    /// Carpeta del módulo relativa a la raíz ("" = raíz).
    #[serde(default)]
    pub module: String,
    /// Goals/fases y argumentos extra; cada elemento puede traer varios separados por espacios.
    pub goals: Vec<String>,
    #[serde(default)]
    pub profiles: Vec<String>,
    #[serde(default)]
    pub skip_tests: bool,
    #[serde(default)]
    pub offline: bool,
}

fn safe_token(t: &str) -> bool {
    !t.is_empty() && t.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | ':' | '-' | '=' | ',' | '/' | '@' | '+' | '!' | '[' | ']'))
}

fn safe_profile(p: &str) -> bool {
    let p = p.strip_prefix('!').unwrap_or(p);
    !p.is_empty() && p.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// Divide por espacios y valida cada token (la línea va a un shell: nada de metacaracteres).
pub fn split_goals(goals: &[String]) -> AppResult<Vec<String>> {
    let mut out = Vec::new();
    for g in goals {
        for t in g.split_whitespace() {
            if !safe_token(t) {
                return Err(AppError::InvalidArgument(format!("argumento de Maven no permitido: '{t}'")));
            }
            out.push(t.to_string());
        }
    }
    if out.is_empty() {
        return Err(AppError::InvalidArgument("indica al menos un goal o fase".into()));
    }
    Ok(out)
}

/// Línea completa `mvn -B [-o] [-DskipTests] [-P a,b] goals…`.
pub fn build_command(exe: &str, req: &MavenRunRequest) -> AppResult<String> {
    let goals = split_goals(&req.goals)?;
    let mut parts: Vec<String> = vec![exe.to_string(), "-B".into()];
    if req.offline {
        parts.push("-o".into());
    }
    if req.skip_tests && !goals.iter().any(|g| g.starts_with("-DskipTests") || g.starts_with("-Dmaven.test.skip")) {
        parts.push("-DskipTests".into());
    }
    let profiles: Vec<&str> = req.profiles.iter().map(|p| p.trim()).filter(|p| !p.is_empty()).collect();
    if let Some(bad) = profiles.iter().find(|p| !safe_profile(p)) {
        return Err(AppError::InvalidArgument(format!("perfil inválido: '{bad}'")));
    }
    if !profiles.is_empty() {
        parts.push("-P".into());
        parts.push(profiles.join(","));
    }
    parts.extend(goals);
    Ok(parts.join(" "))
}

pub fn check_module(module: &str) -> AppResult<()> {
    if bad_cwd(module) {
        return Err(AppError::InvalidArgument("el módulo debe ser una carpeta relativa al workspace".into()));
    }
    Ok(())
}

/// Id del servicio efímero de un módulo: `maven:<ruta con _>`.
pub fn runtime_id(module: &str) -> String {
    let slug: String = normalize(module).chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '.') { c } else { '_' }).collect();
    format!("maven:{}", if slug.is_empty() { "root" } else { &slug })
}

/// Parsea la salida de `dependency:list` (`group:artifact:type:version:scope`).
pub fn parse_dependency_list(text: &str) -> Vec<MavenDependency> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            let parts: Vec<&str> = l.split(':').collect();
            // g:a:type:version:scope  |  g:a:type:classifier:version:scope
            let (g, a, v, s) = match parts.len() {
                5 => (parts[0], parts[1], parts[3], parts[4]),
                6 => (parts[0], parts[1], parts[4], parts[5]),
                _ => return None,
            };
            if g.contains(' ') || g.is_empty() {
                return None;
            }
            Some(MavenDependency { group_id: g.into(), artifact_id: a.into(), version: v.into(), scope: s.split_whitespace().next().unwrap_or("").into() })
        })
        .collect()
}


// ---------- builds rápidos (Maven / Gradle) ----------

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum BuildTool {
    Maven,
    Gradle,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BuildInfo {
    pub tool: BuildTool,
    /// Se usa el wrapper local (`mvnw`/`gradlew`) en lugar del binario global.
    pub wrapper: bool,
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum BuildAction {
    /// `clean` (con `force`: borra `target/` o `build/` aunque falle la tarea).
    Clean,
    /// `clean test-compile` / `clean classes testClasses`.
    CleanCompile,
    /// `clean install -DskipTests` / `clean build -x test`.
    CleanInstall,
    /// `clean package` / `clean build`.
    Build,
}

fn gradle_wrapper_name() -> &'static str {
    if cfg!(windows) {
        "gradlew.bat"
    } else {
        "gradlew"
    }
}

fn has_gradle_files(dir: &Path) -> bool {
    ["build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts"].iter().any(|f| dir.join(f).is_file())
}

/// Herramienta de build de una carpeta: pom.xml → Maven, build.gradle[.kts] → Gradle (Maven gana si hay ambos).
pub fn detect_build_tool(root: &Path, dir: &Path) -> Option<BuildInfo> {
    let local = |w: &str| dir.join(w).is_file() || root.join(w).is_file();
    if dir.join("pom.xml").is_file() {
        return Some(BuildInfo { tool: BuildTool::Maven, wrapper: local(wrapper_name()) });
    }
    if has_gradle_files(dir) {
        return Some(BuildInfo { tool: BuildTool::Gradle, wrapper: local(gradle_wrapper_name()) });
    }
    None
}

/// Ejecutable listo para la línea de comandos: wrapper local (citado) y, si no, el binario global.
pub fn build_exe(root: &Path, dir: &Path, tool: BuildTool) -> AppResult<String> {
    let (w, global, hint) = match tool {
        BuildTool::Maven => (wrapper_name(), "mvn", "añade `mvnw` al proyecto o instala `mvn` en el PATH"),
        BuildTool::Gradle => (gradle_wrapper_name(), "gradle", "añade `gradlew` al proyecto o instala `gradle` en el PATH"),
    };
    for d in [dir, root] {
        let p = d.join(w);
        if p.is_file() {
            return Ok(format!("\"{}\"", p.to_string_lossy()));
        }
    }
    which::which(global).map(|_| global.to_string()).map_err(|_| AppError::Service(format!("no encuentro {global}: {hint}")))
}

/// Línea completa de la acción rápida.
pub fn quick_build_command(exe: &str, tool: BuildTool, action: BuildAction) -> String {
    match tool {
        BuildTool::Maven => {
            let goals = match action {
                BuildAction::Clean => "clean",
                BuildAction::CleanCompile => "clean test-compile",
                BuildAction::CleanInstall => "clean install -DskipTests",
                BuildAction::Build => "clean package",
            };
            format!("{exe} -B {goals}")
        }
        BuildTool::Gradle => {
            let tasks = match action {
                BuildAction::Clean => "clean",
                BuildAction::CleanCompile => "clean classes testClasses",
                BuildAction::CleanInstall => "clean build -x test",
                BuildAction::Build => "clean build",
            };
            format!("{exe} --console=plain {tasks}")
        }
    }
}

pub fn action_label(action: BuildAction) -> &'static str {
    match action {
        BuildAction::Clean => "Clean",
        BuildAction::CleanCompile => "Clean & Compile",
        BuildAction::CleanInstall => "Clean & Install",
        BuildAction::Build => "Build",
    }
}

fn clear_readonly(p: &Path) {
    if let Ok(meta) = std::fs::symlink_metadata(p) {
        let mut perm = meta.permissions();
        if perm.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            perm.set_readonly(false);
            let _ = std::fs::set_permissions(p, perm);
        }
    }
    if p.is_dir() && !std::fs::symlink_metadata(p).map(|m| m.file_type().is_symlink()).unwrap_or(false) {
        if let Ok(rd) = std::fs::read_dir(p) {
            for e in rd.flatten() {
                clear_readonly(&e.path());
            }
        }
    }
}

/// Borra `target/` y `build/` del módulo (los que existan). Reintenta quitando el atributo de solo lectura;
/// si quedan archivos bloqueados (p. ej. un JAR en uso en Windows) devuelve sus rutas.
pub fn force_clean(dir: &Path) -> Result<Vec<String>, Vec<String>> {
    let mut removed = Vec::new();
    let mut locked = Vec::new();
    for name in ["target", "build"] {
        let p = dir.join(name);
        if !p.is_dir() {
            continue;
        }
        let mut last = Ok(());
        for attempt in 0..3 {
            clear_readonly(&p);
            last = std::fs::remove_dir_all(&p);
            if last.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(150 * (attempt + 1)));
        }
        match last {
            Ok(()) => removed.push(name.to_string()),
            Err(_) => collect_remaining(&p, &mut locked),
        }
    }
    if locked.is_empty() {
        Ok(removed)
    } else {
        Err(locked)
    }
}

fn collect_remaining(p: &Path, out: &mut Vec<String>) {
    if out.len() >= 8 {
        return;
    }
    if p.is_dir() {
        if let Ok(rd) = std::fs::read_dir(p) {
            for e in rd.flatten() {
                collect_remaining(&e.path(), out);
            }
        }
    } else {
        out.push(p.to_string_lossy().into_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const POM: &str = r#"<?xml version="1.0"?>
<project xmlns="http://maven.apache.org/POM/4.0.0">
  <parent><groupId>org.springframework.boot</groupId><artifactId>spring-boot-starter-parent</artifactId><version>2.7.0</version></parent>
  <artifactId>cliente-service</artifactId>
  <packaging>jar</packaging>
  <modules><module>api</module><module>./impl</module></modules>
  <dependencyManagement><dependencies><dependency><groupId>x</groupId><artifactId>managed</artifactId></dependency></dependencies></dependencyManagement>
  <dependencies>
    <dependency><groupId>org.springframework.boot</groupId><artifactId>spring-boot-starter-web</artifactId></dependency>
    <dependency><groupId>junit</groupId><artifactId>junit</artifactId><version>4.13</version><scope>test</scope></dependency>
  </dependencies>
  <build>
    <pluginManagement><plugins><plugin><artifactId>ignored</artifactId></plugin></plugins></pluginManagement>
    <plugins>
      <plugin><groupId>org.springframework.boot</groupId><artifactId>spring-boot-maven-plugin</artifactId></plugin>
      <plugin><artifactId>maven-surefire-plugin</artifactId><version>2.22</version></plugin>
    </plugins>
  </build>
  <profiles>
    <profile><id>dev</id><activation><activeByDefault>true</activeByDefault></activation><build><plugins><plugin><artifactId>in-profile</artifactId></plugin></plugins></build></profile>
    <profile><id>prod</id></profile>
  </profiles>
</project>"#;

    #[test]
    fn parses_pom() {
        let p = parse_pom(POM).unwrap();
        assert_eq!(p.artifact_id, "cliente-service");
        assert_eq!(p.group_id, "org.springframework.boot"); // heredado del parent
        assert_eq!(p.version, "2.7.0");
        assert_eq!(p.modules, vec!["api", "./impl"]);
        assert_eq!(p.dependencies.len(), 2);
        assert_eq!(p.dependencies[1].scope, "test");
        let plugs: Vec<&str> = p.plugins.iter().map(|x| x.1.as_str()).collect();
        assert_eq!(plugs, vec!["spring-boot-maven-plugin", "maven-surefire-plugin"]);
        assert_eq!(p.profiles, vec![MavenProfile { id: "dev".into(), active_by_default: true }, MavenProfile { id: "prod".into(), active_by_default: false }]);
        assert!(parse_pom("<project><a></project>").is_err());
    }

    #[test]
    fn prefixes_and_goals() {
        assert_eq!(plugin_prefix("spring-boot-maven-plugin"), "spring-boot");
        assert_eq!(plugin_prefix("maven-surefire-plugin"), "surefire");
        assert_eq!(plugin_prefix("jacoco-maven-plugin"), "jacoco");
        assert!(known_goals("spring-boot").contains(&"spring-boot:run".to_string()));
        assert!(known_goals("desconocido").is_empty());
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cc-maven-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::canonicalize(&d).unwrap()
    }

    #[test]
    fn scans_modules_skipping_junk() {
        let d = tmp("scan");
        std::fs::write(d.join("pom.xml"), POM).unwrap();
        for sub in ["api", "svc/impl", "node_modules/x", "target/y", "a/b/c/d/e/f"] {
            std::fs::create_dir_all(d.join(sub)).unwrap();
            std::fs::write(d.join(sub).join("pom.xml"), "<project><artifactId>m</artifactId></project>").unwrap();
        }
        std::fs::write(d.join("svc").join("pom.xml"), "<project><broken").unwrap();
        let mods = scan(&d);
        let dirs: Vec<&str> = mods.iter().map(|m| m.dir.as_str()).collect();
        assert_eq!(dirs, vec!["", "api", "svc", "svc/impl"]);
        assert!(mods[0].spring_boot);
        assert_eq!(mods[0].children, vec!["api", "impl"]);
        let svc = mods.iter().find(|m| m.dir == "svc").unwrap();
        assert!(svc.error.is_some());
    }

    #[test]
    fn builds_commands() {
        let req = MavenRunRequest { module: "a".into(), goals: vec!["clean install".into()], profiles: vec!["dev".into(), "prod".into()], skip_tests: true, offline: true };
        assert_eq!(build_command("mvn", &req).unwrap(), "mvn -B -o -DskipTests -P dev,prod clean install");
        let req = MavenRunRequest { goals: vec!["spring-boot:run".into(), "-Dspring-boot.run.profiles=dev".into()], ..Default::default() };
        assert_eq!(build_command("mvn", &req).unwrap(), "mvn -B spring-boot:run -Dspring-boot.run.profiles=dev");
        for bad in ["clean && calc", "x;y", "$(id)", "a|b", "\"q\"", "a>b"] {
            let r = MavenRunRequest { goals: vec![bad.into()], ..Default::default() };
            assert!(build_command("mvn", &r).is_err(), "{bad}");
        }
        assert!(build_command("mvn", &MavenRunRequest { goals: vec!["  ".into()], ..Default::default() }).is_err());
        let r = MavenRunRequest { goals: vec!["test".into()], profiles: vec!["a b".into()], ..Default::default() };
        assert!(build_command("mvn", &r).is_err());
        assert!(check_module("../x").is_err());
        assert!(check_module("a/b").is_ok());
    }

    #[test]
    fn runtime_ids_and_dependency_lists() {
        assert_eq!(runtime_id(""), "maven:root");
        assert_eq!(runtime_id("svc/my impl"), "maven:svc_my_impl");
        let deps = parse_dependency_list("\nThe following files have been resolved:\n   org.x:core:jar:1.0:compile\n   org.y:lib:jar:linux:2.0:test\n");
        assert_eq!(deps.len(), 2);
        assert_eq!(deps[1].version, "2.0");
        assert_eq!(deps[1].scope, "test");
    }

    #[test]
    fn detects_build_tools_and_commands() {
        let d = tmp("tool");
        assert!(detect_build_tool(&d, &d).is_none());
        std::fs::write(d.join("build.gradle.kts"), "").unwrap();
        assert_eq!(detect_build_tool(&d, &d), Some(BuildInfo { tool: BuildTool::Gradle, wrapper: false }));
        std::fs::write(d.join(gradle_wrapper_name()), "").unwrap();
        assert!(detect_build_tool(&d, &d).unwrap().wrapper);
        let sub = d.join("svc");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("pom.xml"), "<project/>").unwrap();
        // Maven gana sobre Gradle del root; el wrapper Gradle del root no cuenta para Maven.
        assert_eq!(detect_build_tool(&d, &sub), Some(BuildInfo { tool: BuildTool::Maven, wrapper: false }));
        std::fs::write(d.join(wrapper_name()), "").unwrap();
        assert!(detect_build_tool(&d, &sub).unwrap().wrapper);
        assert_eq!(build_exe(&d, &sub, BuildTool::Maven).unwrap(), format!("\"{}\"", d.join(wrapper_name()).to_string_lossy()));

        assert_eq!(quick_build_command("mvn", BuildTool::Maven, BuildAction::CleanCompile), "mvn -B clean test-compile");
        assert_eq!(quick_build_command("mvn", BuildTool::Maven, BuildAction::CleanInstall), "mvn -B clean install -DskipTests");
        assert_eq!(quick_build_command("mvn", BuildTool::Maven, BuildAction::Build), "mvn -B clean package");
        assert_eq!(quick_build_command("g", BuildTool::Gradle, BuildAction::Clean), "g --console=plain clean");
        assert_eq!(quick_build_command("g", BuildTool::Gradle, BuildAction::Build), "g --console=plain clean build");
    }

    #[test]
    fn force_clean_removes_target_and_build() {
        let d = tmp("force");
        for sub in ["target/classes", "build/libs", "src"] {
            std::fs::create_dir_all(d.join(sub)).unwrap();
            std::fs::write(d.join(sub).join("f.txt"), "x").unwrap();
        }
        let ro = d.join("target/classes/f.txt");
        let mut perm = std::fs::metadata(&ro).unwrap().permissions();
        perm.set_readonly(true);
        std::fs::set_permissions(&ro, perm).unwrap();
        assert_eq!(force_clean(&d).unwrap(), vec!["target", "build"]);
        assert!(!d.join("target").exists() && !d.join("build").exists() && d.join("src").exists());
        assert!(force_clean(&d).unwrap().is_empty());
    }
}
