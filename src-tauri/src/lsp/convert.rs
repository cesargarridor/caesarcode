//! Conversión de tipos `lsp-types` a los DTO del frontend. Posiciones UTF-16 (igual que CodeMirror).

use lsp_types::{
    CompletionItem, CompletionItemKind, CompletionResponse, CompletionTextEdit, Diagnostic, DiagnosticSeverity,
    Documentation, GotoDefinitionResponse, Hover, HoverContents, InsertTextFormat, Location, MarkedString, Range,
    Url,
};
use serde_json::Value;

use super::{
    CompletionDto, DiagSeverity, DiagnosticDto, HoverDto, LocationDto, ResolvedCompletionDto, SignatureDto, TextEditDto,
};

const MAX_COMPLETIONS: usize = 400;

pub fn file_path_of(uri: &Url) -> Option<String> {
    uri.to_file_path().ok().map(|p| p.to_string_lossy().into_owned())
}

/// Clave de comparación de rutas: barras unificadas, sin barra final y (en Windows) en minúsculas.
pub fn path_key(p: &str) -> String {
    let k = p.replace('\\', "/");
    let k = k.trim_end_matches('/');
    if cfg!(windows) { k.to_lowercase() } else { k.to_string() }
}

/// Windows: la letra de unidad en mayúscula (`c:\x` → `C:\x`), como la guarda el frontend.
pub fn normalize_drive(p: String) -> String {
    let b = p.as_bytes();
    if cfg!(windows) && b.len() >= 2 && b[1] == b':' && b[0].is_ascii_lowercase() {
        let mut s = p;
        s[..1].make_ascii_uppercase();
        s
    } else {
        p
    }
}

pub fn diagnostic_dto(d: Diagnostic) -> DiagnosticDto {
    let severity = match d.severity {
        Some(DiagnosticSeverity::WARNING) => DiagSeverity::Warning,
        Some(DiagnosticSeverity::INFORMATION) => DiagSeverity::Info,
        Some(DiagnosticSeverity::HINT) => DiagSeverity::Hint,
        _ => DiagSeverity::Error,
    };
    DiagnosticDto {
        from_line: d.range.start.line,
        from_char: d.range.start.character,
        to_line: d.range.end.line,
        to_char: d.range.end.character,
        severity,
        message: d.message,
        source: d.source,
    }
}

fn kind_name(k: Option<CompletionItemKind>) -> Option<String> {
    let k = k?;
    let name = if k == CompletionItemKind::FUNCTION || k == CompletionItemKind::CONSTRUCTOR {
        "function"
    } else if k == CompletionItemKind::METHOD {
        "method"
    } else if k == CompletionItemKind::VARIABLE {
        "variable"
    } else if k == CompletionItemKind::CLASS || k == CompletionItemKind::STRUCT {
        "class"
    } else if k == CompletionItemKind::INTERFACE {
        "interface"
    } else if k == CompletionItemKind::KEYWORD {
        "keyword"
    } else if k == CompletionItemKind::PROPERTY || k == CompletionItemKind::FIELD {
        "property"
    } else if k == CompletionItemKind::MODULE {
        "namespace"
    } else if k == CompletionItemKind::CONSTANT {
        "constant"
    } else if k == CompletionItemKind::ENUM || k == CompletionItemKind::ENUM_MEMBER {
        "enum"
    } else if k == CompletionItemKind::SNIPPET {
        "snippet"
    } else {
        "text"
    };
    Some(name.to_string())
}

fn edit_dto(range: Range, new_text: String) -> TextEditDto {
    TextEditDto {
        from_line: range.start.line,
        from_char: range.start.character,
        to_line: range.end.line,
        to_char: range.end.character,
        new_text,
    }
}

/// jdtls pone la firma en la etiqueta: `find(String, String) : Modelo`, `campo : Tipo`, `Clase - pkg`.
/// Devuelve (nombre, firma). Para otros servidores la etiqueta ya es el nombre y no hay firma.
pub fn split_label(label: &str) -> (String, Option<String>) {
    let strip_decl = |s: &str| -> String {
        // «… - Clase» al final es el tipo declarante; no es parte del retorno.
        match s.rfind(" - ") {
            Some(i) => s[..i].trim().to_string(),
            None => s.trim().to_string(),
        }
    };
    if let Some(p) = label.find('(') {
        let name = label[..p].trim();
        if !name.is_empty() && !name.contains(' ') {
            let rest = &label[p..];
            // Cierre de la lista de parámetros (balanceado, por los genéricos y paréntesis anidados).
            let mut depth = 0i32;
            let mut end = None;
            for (i, ch) in rest.char_indices() {
                match ch {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            end = Some(i);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if let Some(e) = end {
                let params = &rest[..=e];
                let tail = rest[e + 1..].trim();
                let ret = tail.strip_prefix(':').map(|r| strip_decl(r));
                let sig = match ret {
                    Some(r) if !r.is_empty() => format!("{params} -> {r}"),
                    _ => params.to_string(),
                };
                return (name.to_string(), Some(sig));
            }
        }
    }
    if let Some(i) = label.find(" : ") {
        let name = label[..i].trim();
        if !name.is_empty() && !name.contains(' ') {
            return (name.to_string(), Some(format!(": {}", strip_decl(&label[i + 3..]))));
        }
    }
    if let Some(i) = label.find(" - ") {
        let name = label[..i].trim();
        if !name.is_empty() && !name.contains(' ') {
            return (name.to_string(), Some(label[i + 3..].trim().to_string()));
        }
    }
    (label.to_string(), None)
}

fn doc_text(d: Documentation) -> String {
    match d {
        Documentation::String(s) => s,
        Documentation::MarkupContent(m) => m.value,
    }
}

fn edits_dto(edits: Option<Vec<lsp_types::TextEdit>>) -> Vec<TextEditDto> {
    edits.unwrap_or_default().into_iter().map(|e| edit_dto(e.range, e.new_text)).collect()
}

fn completion_dto(item: CompletionItem) -> CompletionDto {
    let raw = serde_json::to_value(&item).ok();
    let (name, signature) = split_label(&item.label);
    let text_edit = match item.text_edit {
        Some(CompletionTextEdit::Edit(e)) => Some(edit_dto(e.range, e.new_text)),
        Some(CompletionTextEdit::InsertAndReplace(e)) => Some(edit_dto(e.replace, e.new_text)),
        None => None,
    };
    let insert_text = text_edit
        .as_ref()
        .map(|e| e.new_text.clone())
        .or(item.insert_text)
        .unwrap_or_else(|| name.clone());
    let deprecated = item.deprecated == Some(true)
        || item.tags.as_ref().is_some_and(|t| t.contains(&lsp_types::CompletionItemTag::DEPRECATED));
    CompletionDto {
        kind: kind_name(item.kind),
        detail: item.detail,
        documentation: item.documentation.map(doc_text),
        insert_text,
        is_snippet: item.insert_text_format == Some(InsertTextFormat::SNIPPET),
        // El filtrado usa el nombre limpio si el servidor no dio `filterText`.
        filter_text: item.filter_text.or_else(|| signature.as_ref().map(|_| name.clone())),
        sort_text: item.sort_text,
        text_edit,
        signature,
        additional_edits: edits_dto(item.additional_text_edits),
        raw,
        deprecated,
        label: name,
    }
}

/// `completionItem/resolve` → documentación, detalle e imports.
pub fn resolved_from(v: Value) -> ResolvedCompletionDto {
    match serde_json::from_value::<CompletionItem>(v) {
        Ok(it) => ResolvedCompletionDto {
            documentation: it.documentation.map(doc_text),
            detail: it.detail,
            additional_edits: edits_dto(it.additional_text_edits),
        },
        Err(_) => ResolvedCompletionDto::default(),
    }
}

/// `textDocument/signatureHelp` → firma activa y parámetros (como subcadenas de la etiqueta).
pub fn signature_from(v: Value) -> Option<SignatureDto> {
    let h = serde_json::from_value::<Option<lsp_types::SignatureHelp>>(v).ok()??;
    let idx = h.active_signature.unwrap_or(0) as usize;
    let sig = h.signatures.into_iter().nth(idx)?;
    let units: Vec<u16> = sig.label.encode_utf16().collect();
    let parameters = sig
        .parameters
        .unwrap_or_default()
        .into_iter()
        .map(|p| match p.label {
            lsp_types::ParameterLabel::Simple(s) => s,
            lsp_types::ParameterLabel::LabelOffsets([a, b]) => {
                let (a, b) = (a as usize, (b as usize).min(units.len()));
                String::from_utf16_lossy(units.get(a..b).unwrap_or(&[]))
            }
        })
        .collect();
    Some(SignatureDto {
        label: sig.label,
        documentation: sig.documentation.map(doc_text),
        parameters,
        active_parameter: sig.active_parameter.or(h.active_parameter),
    })
}

/// `textDocument/completion` (array, `CompletionList` o `null`) → DTOs (máx. 400, tras ordenar por `sortText`).
pub fn completion_from(v: Value) -> Vec<CompletionDto> {
    let items = match serde_json::from_value::<Option<CompletionResponse>>(v) {
        Ok(Some(CompletionResponse::Array(a))) => a,
        Ok(Some(CompletionResponse::List(l))) => l.items,
        _ => return Vec::new(),
    };
    let mut items = items;
    // Se ordena ANTES de recortar: si no, un servidor con cientos de miembros pierde los más relevantes.
    items.sort_by(|a, b| {
        a.sort_text.as_deref().unwrap_or(&a.label).cmp(b.sort_text.as_deref().unwrap_or(&b.label))
    });
    items.into_iter().take(MAX_COMPLETIONS).map(completion_dto).collect()
}

fn marked(m: MarkedString) -> String {
    match m {
        MarkedString::String(s) => s,
        MarkedString::LanguageString(ls) => format!("```{}\n{}\n```", ls.language, ls.value),
    }
}

/// `textDocument/hover` → markdown.
pub fn hover_from(v: Value) -> Option<HoverDto> {
    let h = serde_json::from_value::<Option<Hover>>(v).ok()??;
    let markdown = match h.contents {
        HoverContents::Scalar(m) => marked(m),
        HoverContents::Array(a) => a.into_iter().map(marked).collect::<Vec<_>>().join("\n\n"),
        HoverContents::Markup(m) => m.value,
    };
    if markdown.trim().is_empty() {
        None
    } else {
        Some(HoverDto { markdown })
    }
}

fn location_dto(uri: &Url, range: Range) -> Option<LocationDto> {
    let (path, uri_s) = match file_path_of(uri) {
        Some(p) => (p, None),
        // `jdt://contents/...` (clases dentro de jars): se conserva la URI para decompilar.
        None if uri.scheme() == "jdt" => (String::new(), Some(uri.to_string())),
        None => return None,
    };
    Some(LocationDto {
        path,
        line: range.start.line,
        character: range.start.character,
        end_line: range.end.line,
        end_character: range.end.character,
        uri: uri_s,
    })
}

/// `textDocument/definition` (Location | Location[] | LocationLink[] | null) → ubicaciones en disco.
pub fn locations_from(v: Value) -> Vec<LocationDto> {
    match serde_json::from_value::<Option<GotoDefinitionResponse>>(v) {
        Ok(Some(GotoDefinitionResponse::Scalar(l))) => location_dto(&l.uri, l.range).into_iter().collect(),
        Ok(Some(GotoDefinitionResponse::Array(a))) => {
            a.iter().filter_map(|l: &Location| location_dto(&l.uri, l.range)).collect()
        }
        Ok(Some(GotoDefinitionResponse::Link(links))) => links
            .iter()
            .filter_map(|l| location_dto(&l.target_uri, l.target_selection_range))
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn path_key_ignores_slashes_and_trailing() {
        let bs = char::from(92);
        assert_eq!(super::path_key("a/b/"), super::path_key(&format!("a{bs}b")));
        let (lo, up) = (format!("c:{bs}x"), format!("C:{bs}x"));
        assert_eq!(super::normalize_drive(lo.clone()), if cfg!(windows) { up } else { lo });
    }

    use super::*;
    use serde_json::json;

    #[test]
    fn jdt_locations_keep_uri() {
        let v = json!([{"uri": "jdt://contents/a.jar/p/B.class?=x/%3Cp(B.class",
            "range": {"start": {"line": 3, "character": 1}, "end": {"line": 3, "character": 4}}}]);
        let r = locations_from(v);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].path, "");
        assert!(r[0].uri.as_deref().unwrap().starts_with("jdt://contents/"));
        assert!(locations_from(json!([{"uri": "http://x/y", "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}}])).is_empty());
    }

    #[test]
    fn completion_list_with_snippet_and_text_edit() {
        let v = json!({"isIncomplete": false, "items": [
            {"label": "push", "kind": 2, "detail": "fn(x)", "insertText": "push($0)", "insertTextFormat": 2,
             "documentation": {"kind": "markdown", "value": "docs"}},
            {"label": "len", "kind": 3, "textEdit": {"range": {"start": {"line": 1, "character": 2}, "end": {"line": 1, "character": 4}}, "newText": "len()"}},
            {"label": "plain"}
        ]});
        let mut r = completion_from(v);
        assert_eq!(r.len(), 3);
        // Ordenados por sortText (o etiqueta): len, plain, push.
        r.sort_by_key(|c| match c.label.as_str() { "push" => 0, "len" => 1, _ => 2 });
        assert_eq!(r[0].kind.as_deref(), Some("method"));
        assert!(r[0].is_snippet);
        assert_eq!(r[0].insert_text, "push($0)");
        assert_eq!(r[0].documentation.as_deref(), Some("docs"));
        assert_eq!(r[1].kind.as_deref(), Some("function"));
        assert_eq!(r[1].insert_text, "len()");
        assert_eq!(r[1].text_edit.as_ref().unwrap().from_char, 2);
        assert_eq!(r[2].insert_text, "plain");
        assert!(r[2].text_edit.is_none());
        assert!(completion_from(Value::Null).is_empty());
    }

    #[test]
    fn splits_jdtls_labels() {
        let (n, s) = split_label("findUsersByIdUserPoolAndClientId(String, String) : ClientsUsersModel");
        assert_eq!(n, "findUsersByIdUserPoolAndClientId");
        assert_eq!(s.as_deref(), Some("(String, String) -> ClientsUsersModel"));
        let (n, s) = split_label("get(Map<String, List<Integer>> m) : Optional<X> - Repo");
        assert_eq!((n.as_str(), s.as_deref()), ("get", Some("(Map<String, List<Integer>> m) -> Optional<X>")));
        assert_eq!(split_label("size() : int"), ("size".into(), Some("() -> int".into())));
        assert_eq!(split_label("name : String"), ("name".into(), Some(": String".into())));
        assert_eq!(split_label("List - java.util"), ("List".into(), Some("java.util".into())));
        assert_eq!(split_label("plain"), ("plain".into(), None));
        // snippets de otros servidores: etiqueta con espacios, intacta
        assert_eq!(split_label("for each loop"), ("for each loop".into(), None));
    }

    #[test]
    fn completion_keeps_raw_filter_and_additional_edits() {
        let v = json!([{"label": "List - java.util", "kind": 7, "data": {"id": 7},
            "additionalTextEdits": [{"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}, "newText": "import java.util.List;\n"}]}]);
        let r = completion_from(v);
        assert_eq!(r[0].label, "List");
        assert_eq!(r[0].filter_text.as_deref(), Some("List"));
        assert_eq!(r[0].additional_edits.len(), 1);
        assert_eq!(r[0].raw.as_ref().unwrap()["data"]["id"], 7);
    }

    #[test]
    fn resolve_and_signature_conversion() {
        let r = resolved_from(json!({"label": "x", "documentation": {"kind": "markdown", "value": "Doc"},
            "additionalTextEdits": [{"range": {"start": {"line": 1, "character": 0}, "end": {"line": 1, "character": 0}}, "newText": "import a.B;\n"}]}));
        assert_eq!(r.documentation.as_deref(), Some("Doc"));
        assert_eq!(r.additional_edits.len(), 1);
        let s = signature_from(json!({"signatures": [{"label": "f(String a, int b)", "parameters": [{"label": [2, 10]}, {"label": "int b"}]}], "activeParameter": 1})).unwrap();
        assert_eq!(s.parameters, vec!["String a", "int b"]);
        assert_eq!(s.active_parameter, Some(1));
        assert!(signature_from(Value::Null).is_none());
    }

    #[test]
    fn completion_is_capped() {
        let items: Vec<Value> = (0..600).map(|i| json!({"label": format!("a{i}")})).collect();
        assert_eq!(completion_from(Value::Array(items)).len(), MAX_COMPLETIONS);
    }

    #[test]
    fn hover_variants() {
        let m = hover_from(json!({"contents": {"kind": "markdown", "value": "```py\nx: int\n```"}})).unwrap();
        assert!(m.markdown.contains("x: int"));
        let a = hover_from(json!({"contents": [{"language": "rust", "value": "fn f()"}, "texto"]})).unwrap();
        assert_eq!(a.markdown, "```rust\nfn f()\n```\n\ntexto");
        assert!(hover_from(Value::Null).is_none());
        assert!(hover_from(json!({"contents": ""})).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn definition_variants() {
        let rng = json!({"start": {"line": 3, "character": 4}, "end": {"line": 3, "character": 9}});
        let one = locations_from(json!({"uri": "file:///tmp/a.py", "range": rng}));
        assert_eq!(one[0].path, "/tmp/a.py");
        assert_eq!((one[0].line, one[0].character, one[0].end_character), (3, 4, 9));
        let link =
            locations_from(json!([{"targetUri": "file:///tmp/b.rs", "targetRange": rng, "targetSelectionRange": rng}]));
        assert_eq!(link[0].path, "/tmp/b.rs");
        assert!(locations_from(Value::Null).is_empty());
        assert!(locations_from(json!({"uri": "http://x/y", "range": rng})).is_empty());
    }

    #[test]
    fn diagnostic_severity_mapping() {
        let d = |s: Option<DiagnosticSeverity>| {
            diagnostic_dto(Diagnostic { severity: s, message: "m".into(), ..Default::default() }).severity
        };
        assert_eq!(d(None), DiagSeverity::Error);
        assert_eq!(d(Some(DiagnosticSeverity::WARNING)), DiagSeverity::Warning);
        assert_eq!(d(Some(DiagnosticSeverity::INFORMATION)), DiagSeverity::Info);
        assert_eq!(d(Some(DiagnosticSeverity::HINT)), DiagSeverity::Hint);
    }
}
