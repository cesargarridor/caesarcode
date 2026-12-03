//! Perfiles de Spring y AWS (paquete D): detecta `application-<p>.yml|yaml|properties` y las
//! secciones de `~/.aws/config`.
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProfilesInfo {
    pub spring: Vec<String>,
    pub aws: Vec<String>,
}

/// `application-dev.yml` -> `dev`.
pub fn spring_profile_of(file_name: &str) -> Option<String> {
    let rest = file_name.strip_prefix("application-")?;
    let p = [".yml", ".yaml", ".properties"].iter().find_map(|ext| rest.strip_suffix(ext))?;
    if p.is_empty() || !p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')) {
        return None;
    }
    Some(p.to_string())
}

/// Perfiles Spring bajo `src/main/resources` de la raíz y sus módulos (profundidad ≤ 4).
pub fn detect_spring(root: &Path) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let walker = ignore::WalkBuilder::new(root)
        .max_depth(Some(7))
        .filter_entry(|e| {
            let n = e.file_name().to_string_lossy();
            !matches!(n.as_ref(), "node_modules" | "target" | ".git" | "dist" | "build" | ".venv" | "venv")
        })
        .build();
    for entry in walker.flatten() {
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let Some(p) = spring_profile_of(&entry.file_name().to_string_lossy()) else { continue };
        let path = entry.path();
        // .../src/main/resources/application-x.yml con el módulo a profundidad ≤ 4 desde la raíz.
        let Some(parent) = path.parent() else { continue };
        if !parent.ends_with(Path::new("src").join("main").join("resources")) {
            continue;
        }
        let depth = parent.strip_prefix(root).map(|r| r.components().count()).unwrap_or(99);
        if depth > 3 + 4 {
            continue;
        }
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out.sort();
    out
}

/// Nombres de perfil de un `~/.aws/config` (`[default]`, `[profile x]`) y `credentials` (`[x]`).
pub fn parse_aws_profiles(text: &str, is_config: bool) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        let Some(inner) = l.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else { continue };
        let inner = inner.trim();
        let name = if let Some(n) = inner.strip_prefix("profile ") {
            n.trim()
        } else if inner == "default" {
            "default"
        } else if is_config {
            continue; // [sso-session x], [services x]...
        } else {
            inner
        };
        if !name.is_empty() && !out.iter().any(|x| x == name) {
            out.push(name.to_string());
        }
    }
    out
}

fn aws_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(|h| PathBuf::from(h).join(".aws"))
}

pub fn detect_aws() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(dir) = aws_dir() {
        for (f, is_config) in [("config", true), ("credentials", false)] {
            if let Ok(t) = std::fs::read_to_string(dir.join(f)) {
                for p in parse_aws_profiles(&t, is_config) {
                    if !out.contains(&p) {
                        out.push(p);
                    }
                }
            }
        }
    }
    out.sort();
    out
}

pub fn detect(root: &Path) -> ProfilesInfo {
    ProfilesInfo { spring: detect_spring(root), aws: detect_aws() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn perfil_spring_por_nombre() {
        assert_eq!(spring_profile_of("application-dev.yml"), Some("dev".into()));
        assert_eq!(spring_profile_of("application-prod.properties"), Some("prod".into()));
        assert_eq!(spring_profile_of("application-local.yaml"), Some("local".into()));
        assert_eq!(spring_profile_of("application.yml"), None);
        assert_eq!(spring_profile_of("application-.yml"), None);
        assert_eq!(spring_profile_of("application-dev.txt"), None);
    }

    #[test]
    fn aws_config() {
        let t = "[default]\nregion=us-east-1\n\n[profile dev]\nregion=eu\n[sso-session corp]\nx=1\n[profile  prod ]\n";
        assert_eq!(parse_aws_profiles(t, true), vec!["default", "dev", "prod"]);
    }

    #[test]
    fn aws_credentials() {
        let t = "[default]\naws_access_key_id=x\n[work]\naws_access_key_id=y\n";
        assert_eq!(parse_aws_profiles(t, false), vec!["default", "work"]);
    }

    #[test]
    fn spring_en_disco() {
        let d = std::env::temp_dir().join(format!("cc-prof-{}", std::process::id()));
        let res = d.join("svc").join("src").join("main").join("resources");
        std::fs::create_dir_all(&res).unwrap();
        std::fs::write(res.join("application-dev.yml"), "a: 1").unwrap();
        std::fs::write(res.join("application-prod.properties"), "a=1").unwrap();
        std::fs::write(res.join("application.yml"), "a: 1").unwrap();
        assert_eq!(detect_spring(&d), vec!["dev", "prod"]);
        let _ = std::fs::remove_dir_all(&d);
    }
}
