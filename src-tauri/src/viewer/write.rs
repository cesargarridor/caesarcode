//! Escritura de tablas: csv/tsv completos y edición de celdas de .xlsx parcheando el XML de la
//! hoja (se conservan estilos, anchos, fórmulas de otras celdas, otras hojas, etc.).

use std::io::{Read, Write};
use std::path::Path;

use quick_xml::events::{BytesEnd, BytesStart, BytesText, Event};
use quick_xml::{Reader, Writer};
use serde::Deserialize;

use super::xlsx_style::{attr, parse_ref};
use crate::error::{AppError, AppResult};

#[derive(Deserialize, Clone, Debug)]
pub struct CellEdit {
    /// Fila ABSOLUTA de la hoja, 0-based.
    pub row: usize,
    /// Columna ABSOLUTA de la hoja, 0-based.
    pub col: usize,
    pub value: String,
}

fn tmp_path(p: &Path) -> std::path::PathBuf {
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    p.with_file_name(format!("{name}.cc-tmp-{}", uuid::Uuid::new_v4().simple()))
}

fn replace_file(tmp: &Path, dest: &Path) -> AppResult<()> {
    // Se conserva el modo de permisos del original (en Unix).
    if let Ok(meta) = std::fs::metadata(dest) {
        let _ = std::fs::set_permissions(tmp, meta.permissions());
    }
    std::fs::rename(tmp, dest).map_err(|e| {
        let _ = std::fs::remove_file(tmp);
        AppError::Io(e)
    })
}

/// Escribe `headers` + `rows` como csv/tsv con el separador indicado (atómico).
pub fn write_csv(path: &Path, headers: &[String], rows: &[Vec<String>], delimiter: &str) -> AppResult<()> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if !matches!(ext.as_str(), "csv" | "tsv" | "txt") {
        return Err(AppError::InvalidArgument("solo se puede guardar csv, tsv o txt".into()));
    }
    let d = match delimiter {
        "\t" => b'\t',
        ";" => b';',
        "," => b',',
        _ => return Err(AppError::InvalidArgument("separador no válido".into())),
    };
    let tmp = tmp_path(path);
    let res = (|| -> AppResult<()> {
        let f = std::fs::File::create(&tmp)?;
        let mut w = csv::WriterBuilder::new().delimiter(d).flexible(true).from_writer(std::io::BufWriter::new(f));
        w.write_record(headers).map_err(|e| AppError::Other(format!("csv: {e}")))?;
        for r in rows {
            w.write_record(r).map_err(|e| AppError::Other(format!("csv: {e}")))?;
        }
        let inner = w.into_inner().map_err(|e| AppError::Other(format!("csv: {e}")))?;
        let f = inner.into_inner().map_err(|e| AppError::Other(format!("csv: {e}")))?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = res {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    replace_file(&tmp, path)
}

fn col_letters(mut c: usize) -> String {
    let mut s = Vec::new();
    loop {
        s.push(b'A' + (c % 26) as u8);
        if c < 26 {
            break;
        }
        c = c / 26 - 1;
    }
    s.reverse();
    String::from_utf8(s).unwrap_or_default()
}

fn cell_events(rf: &str, style: Option<&str>, value: &str) -> Vec<Event<'static>> {
    let mut start = BytesStart::new("c");
    start.push_attribute(("r", rf));
    if let Some(s) = style {
        start.push_attribute(("s", s));
    }
    if value.is_empty() {
        return vec![Event::Empty(start)];
    }
    // Número "limpio" (sin ceros a la izquierda ni espacios) → celda numérica; el resto, texto en línea.
    let is_num = value.parse::<f64>().is_ok_and(|n| n.is_finite())
        && value.trim() == value
        && !(value.len() > 1 && value.starts_with('0') && !value.starts_with("0."))
        && !value.starts_with('+')
        && !value.to_ascii_lowercase().contains("inf")
        && !value.to_ascii_lowercase().contains("nan");
    if is_num {
        return vec![
            Event::Start(start),
            Event::Start(BytesStart::new("v")),
            Event::Text(BytesText::new(value).into_owned()),
            Event::End(BytesEnd::new("v")),
            Event::End(BytesEnd::new("c")),
        ];
    }
    start.push_attribute(("t", "inlineStr"));
    let mut t = BytesStart::new("t");
    t.push_attribute(("xml:space", "preserve"));
    vec![
        Event::Start(start),
        Event::Start(BytesStart::new("is")),
        Event::Start(t),
        Event::Text(BytesText::new(value).into_owned()),
        Event::End(BytesEnd::new("t")),
        Event::End(BytesEnd::new("is")),
        Event::End(BytesEnd::new("c")),
    ]
}

fn err<E: std::fmt::Display>(e: E) -> AppError {
    AppError::Other(format!("xlsx: {e}"))
}

/// Aplica `edits` al XML de una hoja. Devuelve el XML nuevo.
pub fn patch_sheet_xml(xml: &str, edits: &[CellEdit]) -> AppResult<String> {
    use std::collections::BTreeMap;
    let mut pending: BTreeMap<usize, BTreeMap<usize, String>> = BTreeMap::new();
    for e in edits {
        pending.entry(e.row).or_default().insert(e.col, e.value.clone());
    }
    let mut r = Reader::from_str(xml);
    let mut w = Writer::new(Vec::new());
    let mut cur_row: Option<usize> = None;
    let mut skip_depth = 0usize;
    let flush_row = |w: &mut Writer<Vec<u8>>, row: usize, cells: BTreeMap<usize, String>| -> std::io::Result<()> {
        let mut rs = BytesStart::new("row");
        rs.push_attribute(("r", (row + 1).to_string().as_str()));
        w.write_event(Event::Start(rs))?;
        for (c, v) in cells {
            for ev in cell_events(&format!("{}{}", col_letters(c), row + 1), None, &v) {
                w.write_event(ev)?;
            }
        }
        w.write_event(Event::End(BytesEnd::new("row")))
    };
    loop {
        let ev = r.read_event().map_err(err)?;
        if skip_depth > 0 {
            match ev {
                Event::Start(_) => skip_depth += 1,
                Event::End(_) => skip_depth -= 1,
                Event::Eof => break,
                _ => {}
            }
            continue;
        }
        match &ev {
            Event::Eof => break,
            Event::Start(e) if e.local_name().as_ref() == b"row" => {
                let rn = attr(e, "r").and_then(|v| v.parse::<usize>().ok()).map(|n| n.saturating_sub(1));
                if let Some(rn) = rn {
                    // Filas nuevas que deben ir antes de ésta.
                    let before: Vec<usize> = pending.range(..rn).map(|(k, _)| *k).collect();
                    for k in before {
                        if let Some(cells) = pending.remove(&k) {
                            flush_row(&mut w, k, cells).map_err(err)?;
                        }
                    }
                }
                cur_row = rn;
                w.write_event(ev.clone()).map_err(err)?;
            }
            Event::Empty(e) if e.local_name().as_ref() == b"row" => {
                // Fila vacía `<row r="5"/>`: si tiene ediciones se abre y se rellena.
                let rn = attr(e, "r").and_then(|v| v.parse::<usize>().ok()).map(|n| n.saturating_sub(1));
                if let Some(rn) = rn {
                    let before: Vec<usize> = pending.range(..rn).map(|(k, _)| *k).collect();
                    for k in before {
                        if let Some(cells) = pending.remove(&k) {
                            flush_row(&mut w, k, cells).map_err(err)?;
                        }
                    }
                    if let Some(cells) = pending.remove(&rn) {
                        w.write_event(Event::Start(e.clone())).map_err(err)?;
                        for (c, v) in cells {
                            for cev in cell_events(&format!("{}{}", col_letters(c), rn + 1), None, &v) {
                                w.write_event(cev).map_err(err)?;
                            }
                        }
                        w.write_event(Event::End(BytesEnd::new("row"))).map_err(err)?;
                        continue;
                    }
                }
                w.write_event(ev.clone()).map_err(err)?;
            }
            Event::End(e) if e.local_name().as_ref() == b"row" => {
                if let Some(rn) = cur_row.take() {
                    if let Some(cells) = pending.remove(&rn) {
                        for (c, v) in cells {
                            for cev in cell_events(&format!("{}{}", col_letters(c), rn + 1), None, &v) {
                                w.write_event(cev).map_err(err)?;
                            }
                        }
                    }
                }
                w.write_event(ev.clone()).map_err(err)?;
            }
            Event::End(e) if e.local_name().as_ref() == b"sheetData" => {
                let rest: Vec<usize> = pending.keys().copied().collect();
                for k in rest {
                    if let Some(cells) = pending.remove(&k) {
                        flush_row(&mut w, k, cells).map_err(err)?;
                    }
                }
                w.write_event(ev.clone()).map_err(err)?;
            }
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == b"c" => {
                let is_empty = matches!(ev, Event::Empty(_));
                let rf = attr(e, "r").and_then(|v| parse_ref(&v));
                let rn = rf.map(|p| p.0).or(cur_row);
                if let (Some((row, col)), Some(rn)) = (rf, rn) {
                    // Celdas nuevas que van antes de ésta en la misma fila.
                    let lower: Vec<usize> = pending.get(&rn).map(|m| m.range(..col).map(|(k, _)| *k).collect()).unwrap_or_default();
                    for c in lower {
                        let v = pending.get_mut(&rn).and_then(|m| m.remove(&c)).unwrap_or_default();
                        for cev in cell_events(&format!("{}{}", col_letters(c), rn + 1), None, &v) {
                            w.write_event(cev).map_err(err)?;
                        }
                    }
                    let hit = pending.get_mut(&row).and_then(|m| m.remove(&col));
                    if let Some(v) = hit {
                        let style = attr(e, "s");
                        for cev in cell_events(&format!("{}{}", col_letters(col), row + 1), style.as_deref(), &v) {
                            w.write_event(cev).map_err(err)?;
                        }
                        if !is_empty {
                            skip_depth = 1;
                        }
                        continue;
                    }
                }
                w.write_event(ev.clone()).map_err(err)?;
            }
            _ => {
                w.write_event(ev.clone()).map_err(err)?;
            }
        }
    }
    String::from_utf8(w.into_inner()).map_err(|e| AppError::Other(format!("xlsx: {e}")))
}

/// Parchea celdas de una hoja de un .xlsx/.xlsm y reescribe el archivo (atómico).
pub fn write_xlsx_cells(path: &Path, sheet_name: &str, edits: &[CellEdit]) -> AppResult<()> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if !matches!(ext.as_str(), "xlsx" | "xlsm") {
        return Err(AppError::InvalidArgument("solo se pueden editar archivos .xlsx / .xlsm".into()));
    }
    if edits.is_empty() {
        return Ok(());
    }
    let src = std::fs::File::open(path)?;
    let mut zin = zip::ZipArchive::new(src).map_err(|e| AppError::Other(format!("xlsx: {e}")))?;
    let sp = super::xlsx_style::sheet_part(&mut zin, sheet_name).ok_or_else(|| AppError::NotFound(format!("hoja {sheet_name}")))?;
    let mut xml = String::new();
    zin.by_name(&sp)
        .map_err(|e| AppError::Other(format!("xlsx: {e}")))?
        .take(200 * 1024 * 1024)
        .read_to_string(&mut xml)?;
    let patched = patch_sheet_xml(&xml, edits)?;

    let tmp = tmp_path(path);
    let res = (|| -> AppResult<()> {
        let out = std::fs::File::create(&tmp)?;
        let mut zout = zip::ZipWriter::new(out);
        for i in 0..zin.len() {
            let f = zin.by_index_raw(i).map_err(|e| AppError::Other(format!("xlsx: {e}")))?;
            if f.name() == sp {
                let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
                zout.start_file(sp.clone(), opts).map_err(|e| AppError::Other(format!("xlsx: {e}")))?;
                zout.write_all(patched.as_bytes())?;
            } else {
                zout.raw_copy_file(f).map_err(|e| AppError::Other(format!("xlsx: {e}")))?;
            }
        }
        let f = zout.finish().map_err(|e| AppError::Other(format!("xlsx: {e}")))?;
        f.sync_all()?;
        Ok(())
    })();
    drop(zin);
    if let Err(e) = res {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    replace_file(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ed(row: usize, col: usize, v: &str) -> CellEdit {
        CellEdit { row, col, value: v.into() }
    }

    #[test]
    fn csv_roundtrip_with_quotes_and_delimiters() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.csv");
        write_csv(&p, &["id".into(), "n".into()], &[vec!["1".into(), "a,\"b\"".into()]], ",").unwrap();
        let t = super::super::tabular::read(&p, None, 10).unwrap();
        assert_eq!(t.headers, vec!["id", "n"]);
        assert_eq!(t.rows[0], vec!["1", "a,\"b\""]);
        assert!(write_csv(&d.path().join("x.exe"), &[], &[], ",").is_err());
        assert!(write_csv(&p, &[], &[], "|").is_err());
    }

    #[test]
    fn patch_keeps_style_and_inserts_cells_and_rows() {
        let xml = r#"<worksheet><sheetData><row r="1"><c r="A1" s="3" t="s"><v>0</v></c><c r="C1"><v>5</v></c></row><row r="3"><c r="A3"><v>1</v></c></row></sheetData></worksheet>"#;
        let out = patch_sheet_xml(xml, &[ed(0, 0, "hola"), ed(0, 1, "7"), ed(1, 0, "nueva"), ed(2, 0, "")]).unwrap();
        assert!(out.contains(r#"<c r="A1" s="3" t="inlineStr"><is><t xml:space="preserve">hola</t></is></c>"#), "{out}");
        assert!(out.contains(r#"<c r="B1"><v>7</v></c>"#), "{out}");
        assert!(out.contains(r#"<row r="2"><c r="A2" t="inlineStr">"#), "{out}");
        assert!(out.contains(r#"<c r="A3"/>"#), "{out}");
        // orden: A1, B1, C1
        assert!(out.find("r=\"A1\"").unwrap() < out.find("r=\"B1\"").unwrap());
        assert!(out.find("r=\"B1\"").unwrap() < out.find("r=\"C1\"").unwrap());
        assert!(out.find("<row r=\"2\">").unwrap() < out.find("<row r=\"3\">").unwrap());
    }

    #[test]
    fn text_is_escaped() {
        let xml = r#"<worksheet><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData></worksheet>"#;
        let out = patch_sheet_xml(xml, &[ed(0, 0, "a<b>&c")]).unwrap();
        assert!(out.contains("a&lt;b&gt;&amp;c"), "{out}");
    }

    #[test]
    fn column_letters() {
        assert_eq!(col_letters(0), "A");
        assert_eq!(col_letters(25), "Z");
        assert_eq!(col_letters(26), "AA");
        assert_eq!(col_letters(27), "AB");
    }
}
