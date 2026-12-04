//! Estilos de celda de un .xlsx (relleno, color de letra, negrita/cursiva) leídos del XML.
//! calamine solo da valores; aquí se parsean `styles.xml`, el tema y la hoja para que el visor
//! muestre los colores como Excel. Es una lectura de solo texto: nada se ejecuta.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use serde::Serialize;

/// Límite de celdas con estilo devueltas (protege la memoria con hojas enormes).
const MAX_STYLED: usize = 200_000;
/// Límite de tamaño de cada parte XML leída del zip.
const MAX_PART: u64 = 200 * 1024 * 1024;

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct CellStyle {
    /// Fila relativa al rango de datos (0 = cabecera).
    pub r: usize,
    pub c: usize,
    pub bg: Option<String>,
    pub fg: Option<String>,
    pub bold: bool,
    pub italic: bool,
}

#[derive(Clone, Default, Debug)]
struct Xf {
    bg: Option<String>,
    fg: Option<String>,
    bold: bool,
    italic: bool,
}

fn read_part(z: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Option<String> {
    let f = z.by_name(name).ok()?;
    let mut s = String::new();
    f.take(MAX_PART).read_to_string(&mut s).ok()?;
    Some(s)
}

pub fn unesc(raw: &[u8]) -> String {
    let s = String::from_utf8_lossy(raw);
    if !s.contains('&') {
        return s.into_owned();
    }
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

pub fn attr(e: &BytesStart, key: &str) -> Option<String> {
    e.attributes().flatten().find(|a| a.key.as_ref() == key.as_bytes()).map(|a| unesc(&a.value))
}

/// "A1" → (fila 0-based, columna 0-based).
pub fn parse_ref(r: &str) -> Option<(usize, usize)> {
    let letters: String = r.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    let digits = &r[letters.len()..];
    if letters.is_empty() || digits.is_empty() {
        return None;
    }
    let col = letters.to_ascii_uppercase().bytes().fold(0usize, |a, b| a * 26 + (b - b'A' + 1) as usize);
    let row: usize = digits.parse().ok()?;
    Some((row.checked_sub(1)?, col.checked_sub(1)?))
}

const INDEXED: [&str; 64] = [
    "000000", "FFFFFF", "FF0000", "00FF00", "0000FF", "FFFF00", "FF00FF", "00FFFF", "000000", "FFFFFF", "FF0000", "00FF00",
    "0000FF", "FFFF00", "FF00FF", "00FFFF", "800000", "008000", "000080", "808000", "800080", "008080", "C0C0C0", "808080",
    "9999FF", "993366", "FFFFCC", "CCFFFF", "660066", "FF8080", "0066CC", "CCCCFF", "000080", "FF00FF", "FFFF00", "00FFFF",
    "800080", "800000", "008080", "0000FF", "00CCFF", "CCFFFF", "CCFFCC", "FFFF99", "99CCFF", "FF99CC", "CC99FF", "FFCC99",
    "3366FF", "33CCCC", "99CC00", "FFCC00", "FF9900", "FF6600", "666699", "969696", "003366", "339966", "003300", "333300",
    "993300", "993366", "333399", "333333",
];

fn hex(rgb: (u8, u8, u8)) -> String {
    format!("#{:02X}{:02X}{:02X}", rgb.0, rgb.1, rgb.2)
}

fn parse_hex6(s: &str) -> Option<(u8, u8, u8)> {
    let t = s.trim_start_matches('#');
    let t = if t.len() == 8 { &t[2..] } else { t };
    if t.len() != 6 {
        return None;
    }
    Some((u8::from_str_radix(&t[0..2], 16).ok()?, u8::from_str_radix(&t[2..4], 16).ok()?, u8::from_str_radix(&t[4..6], 16).ok()?))
}

fn tint(c: (u8, u8, u8), t: f64) -> (u8, u8, u8) {
    let f = |v: u8| -> u8 {
        let v = v as f64;
        let r = if t >= 0.0 { v + (255.0 - v) * t } else { v * (1.0 + t) };
        r.round().clamp(0.0, 255.0) as u8
    };
    (f(c.0), f(c.1), f(c.2))
}

/// Resuelve un elemento `<color|fgColor rgb|theme|indexed|tint>` a `#RRGGBB`.
fn resolve_color(e: &BytesStart, theme: &[(u8, u8, u8)]) -> Option<String> {
    let t = attr(e, "tint").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
    if let Some(rgb) = attr(e, "rgb") {
        return parse_hex6(&rgb).map(|c| hex(tint(c, t)));
    }
    if let Some(i) = attr(e, "theme").and_then(|v| v.parse::<usize>().ok()) {
        // Orden de Excel: 0 = lt1, 1 = dk1, 2 = lt2, 3 = dk2; el resto coincide con el XML del tema.
        let idx = match i {
            0 => 1,
            1 => 0,
            2 => 3,
            3 => 2,
            n => n,
        };
        return theme.get(idx).map(|c| hex(tint(*c, t)));
    }
    if let Some(i) = attr(e, "indexed").and_then(|v| v.parse::<usize>().ok()) {
        return INDEXED.get(i).and_then(|h| parse_hex6(h)).map(|c| hex(tint(c, t)));
    }
    None
}

fn parse_theme(xml: &str) -> Vec<(u8, u8, u8)> {
    let mut out = Vec::new();
    let mut r = Reader::from_str(xml);
    let mut in_scheme = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                let name = e.local_name();
                let n = name.as_ref();
                if n == b"clrScheme" {
                    in_scheme = true;
                } else if in_scheme {
                    let v = if n == b"sysClr" { attr(&e, "lastClr") } else if n == b"srgbClr" { attr(&e, "val") } else { None };
                    if let Some(c) = v.and_then(|s| parse_hex6(&s)) {
                        out.push(c);
                    }
                }
            }
            Ok(Event::End(e)) if e.local_name().as_ref() == b"clrScheme" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

/// `cellXfs` resueltos (relleno + fuente) en el orden de `s="N"`.
fn parse_styles(xml: &str, theme: &[(u8, u8, u8)]) -> Vec<Xf> {
    #[derive(PartialEq, Clone, Copy)]
    enum Sec {
        None,
        Fonts,
        Fills,
        Xfs,
    }
    let mut sec = Sec::None;
    let mut fonts: Vec<Xf> = Vec::new();
    let mut fills: Vec<Option<String>> = Vec::new();
    let mut xfs: Vec<(usize, usize)> = Vec::new();
    let mut cur_font: Option<Xf> = None;
    let mut cur_fill: Option<Option<String>> = None;
    let mut solid = false;
    let mut r = Reader::from_str(xml);
    loop {
        let ev = r.read_event();
        match &ev {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                let name = e.local_name();
                match name.as_ref() {
                    b"fonts" => sec = Sec::Fonts,
                    b"fills" => sec = Sec::Fills,
                    b"cellXfs" => sec = Sec::Xfs,
                    b"cellStyleXfs" => sec = Sec::None,
                    b"font" if sec == Sec::Fonts => {
                        cur_font = Some(Xf::default());
                        if matches!(ev, Ok(Event::Empty(_))) {
                            fonts.push(cur_font.take().unwrap_or_default());
                        }
                    }
                    b"b" if sec == Sec::Fonts => {
                        if let Some(f) = cur_font.as_mut() {
                            f.bold = attr(e, "val").map(|v| v != "0" && v != "false").unwrap_or(true);
                        }
                    }
                    b"i" if sec == Sec::Fonts => {
                        if let Some(f) = cur_font.as_mut() {
                            f.italic = attr(e, "val").map(|v| v != "0" && v != "false").unwrap_or(true);
                        }
                    }
                    b"color" if sec == Sec::Fonts => {
                        if let Some(f) = cur_font.as_mut() {
                            f.fg = resolve_color(e, theme);
                        }
                    }
                    b"fill" if sec == Sec::Fills => {
                        cur_fill = Some(None);
                        solid = false;
                        if matches!(ev, Ok(Event::Empty(_))) {
                            fills.push(None);
                            cur_fill = None;
                        }
                    }
                    b"patternFill" if sec == Sec::Fills => {
                        solid = attr(e, "patternType").as_deref() == Some("solid");
                    }
                    b"fgColor" if sec == Sec::Fills && solid => {
                        if let Some(f) = cur_fill.as_mut() {
                            *f = resolve_color(e, theme);
                        }
                    }
                    b"xf" if sec == Sec::Xfs => {
                        let fid = attr(e, "fontId").and_then(|v| v.parse().ok()).unwrap_or(0);
                        let fill = attr(e, "fillId").and_then(|v| v.parse().ok()).unwrap_or(0);
                        xfs.push((fid, fill));
                    }
                    _ => {}
                }
            }
            Ok(Event::End(e)) => match e.local_name().as_ref() {
                b"font" if sec == Sec::Fonts => fonts.push(cur_font.take().unwrap_or_default()),
                b"fill" if sec == Sec::Fills => fills.push(cur_fill.take().unwrap_or(None)),
                b"fonts" | b"fills" | b"cellXfs" => sec = Sec::None,
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    xfs.into_iter()
        .map(|(fid, fill)| {
            let f = fonts.get(fid).cloned().unwrap_or_default();
            Xf { bg: fills.get(fill).cloned().flatten(), fg: f.fg, bold: f.bold, italic: f.italic }
        })
        .collect()
}

/// Ruta de la parte XML de la hoja `sheet_name` dentro del zip.
pub fn sheet_part(z: &mut zip::ZipArchive<std::fs::File>, sheet_name: &str) -> Option<String> {
    sheet_path(z, sheet_name)
}

fn sheet_path(z: &mut zip::ZipArchive<std::fs::File>, sheet_name: &str) -> Option<String> {
    let wb = read_part(z, "xl/workbook.xml")?;
    let rels = read_part(z, "xl/_rels/workbook.xml.rels")?;
    let mut rid: Option<String> = None;
    let mut r = Reader::from_str(&wb);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) if e.local_name().as_ref() == b"sheet" => {
                if attr(&e, "name").as_deref() == Some(sheet_name) {
                    rid = e.attributes().flatten().find(|a| a.key.local_name().as_ref() == b"id").and_then(|a| Some(unesc(&a.value)));
                    break;
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    let rid = rid?;
    let mut r = Reader::from_str(&rels);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) if e.local_name().as_ref() == b"Relationship" => {
                if attr(&e, "Id").as_deref() == Some(rid.as_str()) {
                    let t = attr(&e, "Target")?;
                    let t = t.trim_start_matches('/');
                    return Some(if t.starts_with("xl/") { t.to_string() } else { format!("xl/{t}") });
                }
            }
            Ok(Event::Eof) | Err(_) => return None,
            _ => {}
        }
    }
}

/// Estilos de la hoja (solo .xlsx/.xlsm). `origin` = (fila, columna) 0-based de la primera celda
/// del rango de datos de calamine; `max_row` = filas relativas máximas a devolver (inclusive).
pub fn read_styles(path: &Path, sheet_name: &str, origin: (usize, usize), max_row: usize) -> Vec<CellStyle> {
    let Ok(file) = std::fs::File::open(path) else { return Vec::new() };
    let Ok(mut z) = zip::ZipArchive::new(file) else { return Vec::new() };
    let theme = read_part(&mut z, "xl/theme/theme1.xml").map(|x| parse_theme(&x)).unwrap_or_default();
    let Some(styles_xml) = read_part(&mut z, "xl/styles.xml") else { return Vec::new() };
    let xfs = parse_styles(&styles_xml, &theme);
    let interesting: HashMap<usize, &Xf> =
        xfs.iter().enumerate().filter(|(_, x)| x.bg.is_some() || x.fg.is_some() || x.bold || x.italic).collect();
    if interesting.is_empty() {
        return Vec::new();
    }
    let Some(sp) = sheet_path(&mut z, sheet_name) else { return Vec::new() };
    let Some(xml) = read_part(&mut z, &sp) else { return Vec::new() };
    let mut out = Vec::new();
    let mut r = Reader::from_str(&xml);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) if e.local_name().as_ref() == b"c" => {
                let (Some(rf), Some(s)) = (attr(&e, "r"), attr(&e, "s").and_then(|v| v.parse::<usize>().ok())) else { continue };
                let Some(x) = interesting.get(&s) else { continue };
                let Some((row, col)) = parse_ref(&rf) else { continue };
                let (Some(rr), Some(cc)) = (row.checked_sub(origin.0), col.checked_sub(origin.1)) else { continue };
                if rr > max_row {
                    continue;
                }
                out.push(CellStyle { r: rr, c: cc, bg: x.bg.clone(), fg: x.fg.clone(), bold: x.bold, italic: x.italic });
                if out.len() >= MAX_STYLED {
                    break;
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refs_and_colors() {
        assert_eq!(parse_ref("A1"), Some((0, 0)));
        assert_eq!(parse_ref("AB12"), Some((11, 27)));
        assert_eq!(parse_ref("12"), None);
        assert_eq!(parse_hex6("FFFF0000"), Some((255, 0, 0)));
        assert_eq!(tint((100, 100, 100), 0.5), (178, 178, 178));
    }

    #[test]
    fn styles_resolve_fill_and_font() {
        let xml = r#"<styleSheet><fonts><font/><font><b/><color rgb="FFFF0000"/></font></fonts>
          <fills><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill>
          <fill><patternFill patternType="solid"><fgColor rgb="FFFFFF00"/></patternFill></fill></fills>
          <cellStyleXfs><xf fontId="0" fillId="0"/></cellStyleXfs>
          <cellXfs><xf fontId="0" fillId="0"/><xf fontId="1" fillId="2"/></cellXfs></styleSheet>"#;
        let xfs = parse_styles(xml, &[]);
        assert_eq!(xfs.len(), 2);
        assert!(xfs[0].bg.is_none() && !xfs[0].bold);
        assert_eq!(xfs[1].bg.as_deref(), Some("#FFFF00"));
        assert_eq!(xfs[1].fg.as_deref(), Some("#FF0000"));
        assert!(xfs[1].bold);
    }
}
