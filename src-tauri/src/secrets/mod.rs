//! Detección de secretos (claves de AWS, claves privadas, tokens) en el diff que se va a commitear.
//! Evita publicar credenciales por accidente. Nada sale de la máquina y los valores se enmascaran.

use std::sync::OnceLock;

use regex::Regex;
use serde::Serialize;
use tauri::State;

use crate::error::AppResult;
use crate::git::exec::{ctx_for, run_str};
use crate::state::AppState;

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SecretHit {
    pub file: String,
    pub line: u32,
    pub kind: String,
    /// Valor enmascarado (4 primeros caracteres + `…`).
    pub sample: String,
}

struct Rule {
    kind: &'static str,
    re: Regex,
}

fn rules() -> &'static Vec<Rule> {
    static R: OnceLock<Vec<Rule>> = OnceLock::new();
    R.get_or_init(|| {
        let mk = |kind, p: &str| Rule { kind, re: Regex::new(p).expect("regex de secretos") };
        vec![
            mk("AWS Access Key ID", r"\b(?:AKIA|ASIA|AGPA|AIDA|AROA|AIPA|ANPA|ANVA)[0-9A-Z]{16}\b"),
            mk("AWS Secret Access Key", r#"(?i)aws_?secret_?access_?key["']?\s*[=:]\s*["']?([A-Za-z0-9/+=]{40})\b"#),
            mk("AWS Session Token", r#"(?i)aws_?session_?token["']?\s*[=:]\s*["']?([A-Za-z0-9/+=]{100,})"#),
            mk("Clave privada", r"-----BEGIN (?:RSA |EC |DSA |OPENSSH |PGP |ENCRYPTED )?PRIVATE KEY"),
            mk("Token de GitHub", r"\bgh[pousr]_[A-Za-z0-9]{36,}\b"),
            mk("Token de Slack", r"\bxox[baprs]-[A-Za-z0-9-]{10,}"),
            mk("Google API key", r"\bAIza[0-9A-Za-z_\-]{35}\b"),
        ]
    })
}

fn mask(s: &str) -> String {
    let head: String = s.chars().take(4).collect();
    format!("{head}…")
}

/// Busca secretos en un texto. `line` es 1-based.
pub fn scan_text(file: &str, text: &str) -> Vec<SecretHit> {
    let mut out = Vec::new();
    for (i, l) in text.lines().enumerate() {
        if l.len() > 4000 {
            continue; // minificados / binarios en texto
        }
        for r in rules() {
            if let Some(m) = r.re.captures(l) {
                let v = m.get(1).or_else(|| m.get(0)).map(|x| x.as_str()).unwrap_or("");
                out.push(SecretHit { file: file.to_string(), line: (i + 1) as u32, kind: r.kind.to_string(), sample: mask(v) });
                break;
            }
        }
    }
    out
}

/// Busca secretos SOLO en las líneas añadidas de un diff unificado (`git diff --cached -U0`).
pub fn scan_diff(diff: &str) -> Vec<SecretHit> {
    let mut out = Vec::new();
    let mut file = String::new();
    let mut line_no: u32 = 0;
    for l in diff.lines() {
        if let Some(f) = l.strip_prefix("+++ b/") {
            file = f.to_string();
        } else if l.starts_with("+++ ") || l.starts_with("--- ") {
            continue;
        } else if let Some(h) = l.strip_prefix("@@ ") {
            // @@ -a,b +c,d @@
            line_no = h.split('+').nth(1).and_then(|s| s.split([',', ' ']).next()).and_then(|n| n.parse().ok()).unwrap_or(1);
        } else if let Some(added) = l.strip_prefix('+') {
            for mut h in scan_text(&file, added) {
                h.line = line_no;
                out.push(h);
            }
            line_no += 1;
        }
    }
    // Ficheros de credenciales típicos añadidos enteros.
    out
}

/// Secretos en lo que está en el área de preparación (staged) del repo.
#[tauri::command]
pub async fn git_scan_staged(state: State<'_, AppState>, repo: Option<String>) -> AppResult<Vec<SecretHit>> {
    let c = ctx_for(&state, repo.as_deref()).await?;
    let diff = run_str(&state, &c.top, &["diff", "--cached", "-U0", "--no-color", "--no-ext-diff"]).await?;
    let mut hits = scan_diff(&diff);
    hits.truncate(50);
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_aws_keys_and_masks_them() {
        let t = "key = AKIAIOSFODNN7EXAMPLE\naws_secret_access_key = wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY\nnada";
        let h = scan_text("a.env", t);
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].kind, "AWS Access Key ID");
        assert_eq!(h[0].sample, "AKIA…");
        assert_eq!(h[1].kind, "AWS Secret Access Key");
        assert!(!h[1].sample.contains("EXAMPLEKEY"));
    }

    #[test]
    fn diff_only_added_lines_with_line_numbers() {
        let d = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,2 +10,2 @@\n-AKIAIOSFODNN7EXAMPLE\n+ok\n+token ghp_abcdefghijklmnopqrstuvwxyz0123456789\n";
        let h = scan_diff(d);
        assert_eq!(h.len(), 1);
        assert_eq!((h[0].file.as_str(), h[0].line, h[0].kind.as_str()), ("x", 11, "Token de GitHub"));
    }

    #[test]
    fn private_key_header() {
        assert_eq!(scan_text("k", "-----BEGIN RSA PRIVATE KEY-----").len(), 1);
        assert!(scan_text("k", "texto normal con AKIA corto").is_empty());
    }
}
