//! Docker Compose (paquete D): descubre archivos compose, lista sus servicios con su estado y
//! ejecuta start/stop/restart sobre un servicio. El YAML lo lee el propio CLI de docker.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::util::proc::no_window;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ComposeService {
    pub name: String,
    /// running|exited|created|...
    pub state: String,
    pub status: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ComposeProject {
    pub file: String,
    pub dir: String,
    pub services: Vec<ComposeService>,
}

const COMPOSE_FILES: [&str; 4] = ["docker-compose.yml", "docker-compose.yaml", "compose.yaml", "compose.yml"];

/// Nombre de servicio válido: `^[A-Za-z0-9._-]+$`.
pub fn valid_service_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

pub fn valid_action(a: &str) -> bool {
    matches!(a, "start" | "stop" | "restart")
}

/// Servicios de `docker compose config --services` (una línea por servicio).
pub fn parse_config_services(out: &str) -> Vec<String> {
    out.lines().map(str::trim).filter(|l| valid_service_name(l)).map(String::from).collect()
}

/// `docker compose ps -a --format json`: según la versión es un JSON por línea o un array.
/// Devuelve `(servicio, state, status)`.
pub fn parse_ps_json(out: &str) -> Vec<(String, String, String)> {
    let mut values: Vec<serde_json::Value> = Vec::new();
    let trimmed = out.trim();
    if trimmed.starts_with('[') {
        if let Ok(serde_json::Value::Array(a)) = serde_json::from_str(trimmed) {
            values = a;
        }
    } else {
        for line in trimmed.lines().map(str::trim).filter(|l| l.starts_with('{')) {
            if let Ok(v) = serde_json::from_str(line) {
                values.push(v);
            }
        }
    }
    values
        .iter()
        .filter_map(|v| {
            let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
            let mut name = s("Service");
            if name.is_empty() {
                name = s("Name");
            }
            if name.is_empty() {
                return None;
            }
            Some((name, s("State").to_lowercase(), s("Status")))
        })
        .collect()
}

/// Une los servicios declarados con el estado de los contenedores.
pub fn merge_services(declared: &[String], ps: &[(String, String, String)]) -> Vec<ComposeService> {
    let mut by: HashMap<&str, (&str, &str)> = HashMap::new();
    for (n, st, status) in ps {
        // Con varias réplicas gana la que esté en ejecución.
        let e = by.entry(n.as_str()).or_insert((st.as_str(), status.as_str()));
        if st == "running" {
            *e = (st.as_str(), status.as_str());
        }
    }
    let mut out: Vec<ComposeService> = declared
        .iter()
        .map(|n| match by.get(n.as_str()) {
            Some((st, status)) => ComposeService { name: n.clone(), state: (*st).into(), status: (*status).into() },
            None => ComposeService { name: n.clone(), state: "created".into(), status: String::new() },
        })
        .collect();
    for (n, st, status) in ps {
        if !out.iter().any(|s| &s.name == n) {
            out.push(ComposeService { name: n.clone(), state: st.clone(), status: status.clone() });
        }
    }
    out
}

/// Archivos compose de una raíz (profundidad ≤ 3, respetando .gitignore).
pub fn find_compose_files(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let walker = ignore::WalkBuilder::new(root)
        .max_depth(Some(3))
        .filter_entry(|e| {
            let n = e.file_name().to_string_lossy();
            !matches!(n.as_ref(), "node_modules" | "target" | ".git" | "dist" | "build" | ".venv" | "venv")
        })
        .build();
    for entry in walker.flatten() {
        if entry.file_type().is_some_and(|t| t.is_file()) {
            let n = entry.file_name().to_string_lossy();
            if COMPOSE_FILES.contains(&n.as_ref()) {
                found.push(entry.path().to_path_buf());
            }
        }
    }
    found.sort();
    found
}

fn docker(file: &Path, args: &[&str]) -> std::io::Result<std::process::Output> {
    let mut cmd = Command::new("docker");
    cmd.arg("compose").arg("-f").arg(file).args(args);
    if let Some(dir) = file.parent() {
        cmd.current_dir(dir);
    }
    no_window(&mut cmd);
    cmd.output()
}

/// Lista los proyectos compose de las raíces dadas. Sin docker instalado devuelve lo reunido (vacío).
pub fn list(roots: &[PathBuf]) -> Vec<ComposeProject> {
    let mut out = Vec::new();
    for root in roots {
        for file in find_compose_files(root) {
            let Ok(cfg) = docker(&file, &["config", "--services"]) else {
                return out; // docker no disponible
            };
            if !cfg.status.success() {
                continue;
            }
            let declared = parse_config_services(&String::from_utf8_lossy(&cfg.stdout));
            let ps = docker(&file, &["ps", "-a", "--format", "json"])
                .ok()
                .filter(|o| o.status.success())
                .map(|o| parse_ps_json(&String::from_utf8_lossy(&o.stdout)))
                .unwrap_or_default();
            out.push(ComposeProject {
                file: file.to_string_lossy().into_owned(),
                dir: file.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
                services: merge_services(&declared, &ps),
            });
        }
    }
    out
}

/// Ejecuta `docker compose -f <file> <action> <service>`.
pub fn run_action(file: &Path, service: &str, action: &str) -> AppResult<()> {
    if !valid_action(action) {
        return Err(AppError::InvalidArgument(format!("acción de compose no válida: {action}")));
    }
    if !valid_service_name(service) {
        return Err(AppError::InvalidArgument(format!("nombre de servicio no válido: {service}")));
    }
    let out = docker(file, &[action, service]).map_err(|e| AppError::Service(format!("no se pudo ejecutar docker: {e}")))?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(AppError::Service(format!("docker compose {action} falló: {}", err.trim())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nombres_validos() {
        assert!(valid_service_name("db-1_a.b"));
        assert!(!valid_service_name(""));
        assert!(!valid_service_name("a b"));
        assert!(!valid_service_name("a;rm"));
        assert!(!valid_service_name("$(x)"));
    }

    #[test]
    fn acciones() {
        assert!(valid_action("restart"));
        assert!(!valid_action("down"));
    }

    #[test]
    fn ps_lineas() {
        let o = "{\"Service\":\"db\",\"State\":\"running\",\"Status\":\"Up 2 hours\"}\n{\"Service\":\"web\",\"State\":\"exited\",\"Status\":\"Exited (0) 1 minute ago\"}\n";
        let r = parse_ps_json(o);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0], ("db".into(), "running".into(), "Up 2 hours".into()));
        assert_eq!(r[1].1, "exited");
    }

    #[test]
    fn ps_array() {
        let o = "[{\"Service\":\"db\",\"State\":\"Running\",\"Status\":\"Up\"}]";
        let r = parse_ps_json(o);
        assert_eq!(r, vec![("db".to_string(), "running".to_string(), "Up".to_string())]);
    }

    #[test]
    fn ps_vacio_o_basura() {
        assert!(parse_ps_json("").is_empty());
        assert!(parse_ps_json("no json").is_empty());
    }

    #[test]
    fn config_servicios() {
        assert_eq!(parse_config_services("db\nweb\n\n"), vec!["db", "web"]);
    }

    #[test]
    fn merge_declarados_y_estado() {
        let declared = vec!["db".to_string(), "web".to_string()];
        let ps = vec![("db".to_string(), "running".to_string(), "Up".to_string())];
        let m = merge_services(&declared, &ps);
        assert_eq!(m[0].state, "running");
        assert_eq!(m[1].state, "created");
    }
}
