//! AWS Lambda en Python: carpetas con un `.py` que define `lambda_handler` (o `handler(event, context)`).
//! Se ejecutan como script (igual que PyCharm); el intérprete es el `.venv` más cercano.

use std::path::Path;

use super::util::Found;
use crate::services::{ServiceKind, Tech};

const MAX_FILE: u64 = 512 * 1024;
const ENV_CANDIDATES: &[&str] = &["configAWS/.env", ".env", "config/.env"];

/// Intérprete de la carpeta o de sus ancestros hasta `root`; si no hay venv, `python`/`python3`.
pub fn interpreter(dir: &Path, root: &Path) -> String {
    let rel: &[&str] = if cfg!(windows) { &["Scripts", "python.exe"] } else { &["bin", "python"] };
    let mut cur = Some(dir);
    while let Some(d) = cur {
        for v in [".venv", "venv", "env"] {
            let mut p = d.join(v);
            for s in rel {
                p.push(s);
            }
            if p.is_file() {
                return p.strip_prefix(dir).map(|r| r.to_string_lossy().into_owned()).unwrap_or_else(|_| p.to_string_lossy().into_owned());
            }
        }
        if d == root {
            break;
        }
        cur = d.parent();
    }
    if cfg!(windows) { "python".into() } else { "python3".into() }
}

fn has_handler(src: &str) -> bool {
    src.contains("def lambda_handler(") || src.lines().any(|l| l.starts_with("def handler(") && l.contains("event"))
}

/// `(entrada, env_file relativo)` por cada archivo handler de la carpeta.
pub fn detect(dir: &Path, root: &Path) -> Vec<(Found, Option<String>)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<String> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "py") && e.metadata().map(|m| m.is_file() && m.len() <= MAX_FILE).unwrap_or(false))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    files.sort();
    // `lambda_function.py` primero: es el nombre por defecto de AWS.
    files.sort_by_key(|f| f != "lambda_function.py");
    let Some(file) = files.into_iter().find(|f| std::fs::read_to_string(dir.join(f)).map(|s| has_handler(&s)).unwrap_or(false)) else {
        return Vec::new();
    };
    let env = ENV_CANDIDATES.iter().find(|c| dir.join(c).is_file()).map(|s| s.to_string());
    let py = interpreter(dir, root);
    let q = if py.contains(' ') { format!("\"{py}\"") } else { py };
    vec![(
        Found {
            name: None,
            command: format!("{q} {file}"),
            kind: ServiceKind::Python,
            tech: Tech::Python,
            framework: Some("aws-lambda".into()),
            port: None,
        },
        env,
    )]
}
