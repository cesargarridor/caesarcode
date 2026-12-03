//! Contexto Fill-In-the-Middle y limpieza de la respuesta del modelo.

/// Líneas de prefijo y sufijo que se envían como máximo.
pub const PREFIX_LINES: usize = 100;
pub const SUFFIX_LINES: usize = 30;

pub const SYSTEM_PROMPT: &str = "You are a code completion engine embedded in an editor. \
You receive a file with a <CURSOR> marker. Reply with ONLY the code that continues exactly at the cursor, \
so that it can be inserted verbatim at that position. It may span several lines. \
Do not repeat code that is already before or after the cursor. \
No markdown, no code fences, no explanations, no comments about the task. \
If nothing sensible can be added, reply with an empty string.";

/// Últimas `PREFIX_LINES` líneas del prefijo (la línea parcial del cursor cuenta como una).
pub fn clamp_prefix(prefix: &str) -> &str {
    let mut seen = 0;
    for (i, b) in prefix.bytes().enumerate().rev() {
        if b == b'\n' {
            seen += 1;
            if seen == PREFIX_LINES {
                return &prefix[i + 1..];
            }
        }
    }
    prefix
}

/// Primeras `SUFFIX_LINES` líneas del sufijo.
pub fn clamp_suffix(suffix: &str) -> &str {
    let mut seen = 0;
    for (i, b) in suffix.bytes().enumerate() {
        if b == b'\n' {
            seen += 1;
            if seen == SUFFIX_LINES {
                return &suffix[..i];
            }
        }
    }
    suffix
}

/// Mensaje de usuario para los proveedores de chat (Gemini, OpenAI, Claude).
pub fn user_prompt(path: &str, language: &str, prefix: &str, suffix: &str) -> String {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    format!(
        "File: {file}\nLanguage: {language}\n\n{}<CURSOR>{}",
        clamp_prefix(prefix),
        clamp_suffix(suffix)
    )
}

/// Quita vallas ```` ``` ````, normaliza saltos y descarta respuestas vacías o "explicativas" evidentes.
pub fn clean_completion(raw: &str) -> Option<String> {
    let mut s = raw.replace("\r\n", "\n");
    let t = s.trim_start_matches('\n');
    if t.trim_start().starts_with("```") {
        // Valla de apertura (con lenguaje opcional) y de cierre.
        let body = t.trim_start();
        let after = body.split_once('\n').map(|x| x.1).unwrap_or("");
        let inner = match after.rfind("```") {
            Some(i) => &after[..i],
            None => after,
        };
        s = inner.trim_end_matches('\n').to_string();
    }
    // Quita el marcador por si el modelo lo eco.
    s = s.replace("<CURSOR>", "");
    let s = s.trim_end().to_string();
    // Se conservan las sangrías iniciales de la primera línea (continúa a mitad de línea), pero no los saltos.
    let s = s.trim_start_matches('\n').to_string();
    if s.trim().is_empty() {
        None
    } else {
        Some(s)
    }
}

/// Convierte el `insertText` de Copilot (relativo al inicio de su `range`) en el texto que va tras el cursor.
/// `typed` = lo ya escrito entre el inicio del rango y el cursor. Si no es prefijo del texto, no hay sugerencia.
pub fn trim_to_cursor(insert_text: &str, typed: &str) -> Option<String> {
    let rest = insert_text.strip_prefix(typed)?;
    if rest.trim().is_empty() {
        None
    } else {
        Some(rest.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_to_100_prefix_and_30_suffix_lines() {
        let prefix: String = (0..200).map(|i| format!("l{i}\n")).collect::<String>() + "par";
        let p = clamp_prefix(&prefix);
        assert_eq!(p.lines().count(), 100); // 99 completas + la parcial del cursor
        assert!(p.starts_with("l101\n") && p.ends_with("par"));
        let suffix: String = (0..50).map(|i| format!("s{i}\n")).collect();
        let s = clamp_suffix(&suffix);
        assert_eq!(s.lines().count(), 30);
        assert!(s.ends_with("s29"));
        assert_eq!(clamp_prefix("a\nb"), "a\nb");
        assert_eq!(clamp_suffix("x"), "x");
    }

    #[test]
    fn user_prompt_has_file_language_and_cursor() {
        let p = user_prompt("C:\\proj\\src\\main.rs", "rust", "fn main() {\n    ", "\n}");
        assert!(p.contains("File: main.rs") && p.contains("Language: rust"));
        assert!(p.contains("    <CURSOR>\n}"));
    }

    #[test]
    fn cleans_fences_and_blank_output() {
        assert_eq!(clean_completion("```rust\nlet x = 1;\nlet y = 2;\n```\n").as_deref(), Some("let x = 1;\nlet y = 2;"));
        assert_eq!(clean_completion("```\nfoo()\n").as_deref(), Some("foo()"));
        assert_eq!(clean_completion("a\r\nb").as_deref(), Some("a\nb"));
        assert_eq!(clean_completion("  \n "), None);
        assert_eq!(clean_completion(""), None);
        assert_eq!(clean_completion("  indented").as_deref(), Some("  indented"));
    }

    #[test]
    fn trim_to_cursor_strips_typed_part() {
        assert_eq!(trim_to_cursor("println!(\"hi\");", "pri").as_deref(), Some("ntln!(\"hi\");"));
        assert_eq!(trim_to_cursor("abc", "").as_deref(), Some("abc"));
        assert_eq!(trim_to_cursor("abc", "abc"), None);
        assert_eq!(trim_to_cursor("abc", "x"), None);
    }
}
