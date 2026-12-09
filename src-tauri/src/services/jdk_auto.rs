//! JDK automático para servicios Maven/Gradle/Java: lee la versión de Java que pide el proyecto
//! (`java.version`, `maven.compiler.source|release`, `<source>`/`<release>` del compilador o
//! `sourceCompatibility`/`JavaVersion`/`languageVersion` de Gradle) y elige un JDK instalado con esa
//! versión mayor. Solo se usa si el usuario no fijó `JAVA_HOME` a mano.
use std::path::Path;

use crate::run::java::JdkInfo;

/// `1.8` -> 8, `8` -> 8, `17` -> 17, `JavaVersion.VERSION_11` / `VERSION_1_8` -> 11 / 8.
pub fn parse_major(raw: &str) -> Option<u32> {
    let s = raw.trim().trim_matches(|c| c == '"' || c == '\'');
    let s = s.strip_prefix("JavaVersion.").unwrap_or(s);
    let s = s.strip_prefix("VERSION_").unwrap_or(s).replace('_', ".");
    let mut parts = s.split('.');
    let first: u32 = parts.next()?.trim().parse().ok()?;
    if first == 1 {
        let second: u32 = parts.next()?.trim().parse().ok()?;
        return Some(second);
    }
    (6..=40).contains(&first).then_some(first)
}

/// Texto entre `<tag>` y `</tag>` (primera aparición).
fn xml_tag(text: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let i = text.find(&open)? + open.len();
    let j = text[i..].find(&format!("</{tag}>"))? + i;
    Some(text[i..j].trim().to_string())
}

pub fn major_from_pom(pom: &str) -> Option<u32> {
    for tag in ["java.version", "maven.compiler.release", "maven.compiler.source", "maven.compiler.target", "release", "source"] {
        if let Some(v) = xml_tag(pom, tag).and_then(|v| parse_major(&v)) {
            return Some(v);
        }
    }
    None
}

pub fn major_from_gradle(text: &str) -> Option<u32> {
    for line in text.lines() {
        let l = line.trim();
        for key in ["sourceCompatibility", "targetCompatibility", "languageVersion", "jvmTarget"] {
            let Some(rest) = l.strip_prefix(key) else { continue };
            let Some(val) = rest.split_once('=').map(|(_, v)| v.trim()) else { continue };
            let v = val.strip_prefix("JavaLanguageVersion.of(").unwrap_or(val).trim_end_matches(|c: char| c == ')' || c.is_whitespace());
            if let Some(m) = parse_major(v) {
                return Some(m);
            }
        }
    }
    None
}

/// Versión de Java requerida, buscando `pom.xml` / `build.gradle(.kts)` en `dir` y sus 3 carpetas padre.
pub fn required_major(dir: &Path) -> Option<u32> {
    let mut cur = Some(dir);
    for _ in 0..4 {
        let d = cur?;
        if let Ok(t) = std::fs::read_to_string(d.join("pom.xml")) {
            if let Some(m) = major_from_pom(&t) {
                return Some(m);
            }
        }
        for g in ["build.gradle", "build.gradle.kts"] {
            if let Ok(t) = std::fs::read_to_string(d.join(g)) {
                if let Some(m) = major_from_gradle(&t) {
                    return Some(m);
                }
            }
        }
        cur = d.parent();
    }
    None
}

/// `1.8.0_492` -> 8, `21.0.8` -> 21.
pub fn jdk_major(version: &str) -> Option<u32> {
    parse_major(version.split(['-', '+']).next().unwrap_or(version))
}

/// JDK instalado cuya versión mayor coincide con la pedida (el primero de la lista, que ya viene ordenada).
pub fn pick<'a>(major: u32, jdks: &'a [JdkInfo]) -> Option<&'a JdkInfo> {
    jdks.iter().find(|j| jdk_major(&j.version) == Some(major))
}

/// `JAVA_HOME` automático para un servicio en `dir`, con el motivo para el log.
pub fn auto_java_home(dir: &Path, jdks: &[JdkInfo]) -> Option<(String, u32)> {
    let major = required_major(dir)?;
    pick(major, jdks).map(|j| (j.home.clone(), major))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn majors() {
        assert_eq!(parse_major("1.8"), Some(8));
        assert_eq!(parse_major("17"), Some(17));
        assert_eq!(parse_major("1.8.0_492"), Some(8));
        assert_eq!(parse_major("JavaVersion.VERSION_1_8"), Some(8));
        assert_eq!(parse_major("JavaVersion.VERSION_21"), Some(21));
        assert_eq!(parse_major("${java.version}"), None);
        assert_eq!(jdk_major("21.0.8"), Some(21));
    }

    #[test]
    fn pom_and_gradle() {
        assert_eq!(major_from_pom("<properties><java.version>1.8</java.version></properties>"), Some(8));
        assert_eq!(major_from_pom("<maven.compiler.release>21</maven.compiler.release>"), Some(21));
        assert_eq!(major_from_pom("<project></project>"), None);
        assert_eq!(major_from_gradle("sourceCompatibility = '11'\n"), Some(11));
        assert_eq!(major_from_gradle("sourceCompatibility = JavaVersion.VERSION_1_8\n"), Some(8));
        assert_eq!(major_from_gradle("    languageVersion = JavaLanguageVersion.of(17)\n"), Some(17));
    }

    #[test]
    fn picks_matching_jdk() {
        let j = |home: &str, v: &str| JdkInfo { home: home.into(), version: v.into(), label: String::new() };
        let l = vec![j("a", "23"), j("b", "1.8.0_492"), j("c", "21.0.8")];
        assert_eq!(pick(8, &l).map(|x| x.home.as_str()), Some("b"));
        assert_eq!(pick(21, &l).map(|x| x.home.as_str()), Some("c"));
        assert!(pick(11, &l).is_none());
    }
}
