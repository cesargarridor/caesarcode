//! Parseo de URIs `jdt://contents/...` que devuelve jdtls para clases dentro de jars.

use std::path::{Path, PathBuf};

/// Clase a decompilar: jar (o su nombre, si no venía la ruta) y nombre cualificado de la clase exterior.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct JdtClass {
    /// Ruta absoluta del jar si la URI la traía; si no, solo el nombre del archivo.
    pub jar: String,
    pub jar_is_path: bool,
    pub fqcn: String,
}

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(Ok(v)) = s.get(i + 1..i + 3).map(|h| u8::from_str_radix(h, 16)) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Extrae `(jar, fqcn)` de una URI `jdt://contents/<jar>/<pkg>/<Clase>.class?=<proj>/<ruta jar escapada>...`.
pub fn parse_jdt_uri(uri: &str) -> Option<JdtClass> {
    let rest = uri.strip_prefix("jdt://contents/")?;
    let (path_part, query) = match rest.split_once('?') {
        Some((p, q)) => (p, q),
        None => (rest, ""),
    };
    let path_part = pct_decode(path_part);
    let mut segs = path_part.split('/');
    let jar_name = segs.next()?.to_string();
    let pkg = segs.next()?.to_string();
    let class_file = segs.next()?;
    let simple = class_file.strip_suffix(".class")?;
    let outer = simple.split('$').next().filter(|s| !s.is_empty())?;
    // Paquete por defecto: jdtls pone `(default package)`.
    let fqcn = if pkg.is_empty() || pkg.starts_with('(') { outer.to_string() } else { format!("{pkg}.{outer}") };

    let jar_path = jar_from_query(query);
    Some(match jar_path {
        Some(p) => JdtClass { jar: p, jar_is_path: true, fqcn },
        None => JdtClass { jar: jar_name, jar_is_path: false, fqcn },
    })
}

/// Ruta del jar dentro de la parte `?=<proj>/<ruta con escapes \>=/maven...`.
fn jar_from_query(query: &str) -> Option<String> {
    let q = pct_decode(query);
    let q = q.strip_prefix('=').unwrap_or(&q);
    let (_proj, after) = q.split_once('/')?;
    let end = after.find("=/").or_else(|| after.find('<')).unwrap_or(after.len());
    let raw = &after[..end];
    let clean: String = raw.chars().filter(|c| *c != '\\').collect();
    let lower = clean.to_ascii_lowercase();
    if lower.ends_with(".jar") || lower.ends_with(".zip") || lower.ends_with(".jmod") {
        Some(clean)
    } else {
        None
    }
}

/// Busca `<jar>` por nombre en los repositorios locales (`~/.m2/repository`, caché de Gradle).
pub fn find_jar_by_name(name: &str, home: &Path) -> Option<PathBuf> {
    let roots = [home.join(".m2").join("repository"), home.join(".gradle").join("caches").join("modules-2").join("files-2.1")];
    for r in roots {
        if let Some(p) = search(&r, name, 0) {
            return Some(p);
        }
    }
    None
}

fn search(dir: &Path, name: &str, depth: u32) -> Option<PathBuf> {
    if depth > 8 {
        return None;
    }
    let rd = std::fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            subdirs.push(p);
        } else if e.file_name().to_string_lossy() == name {
            return Some(p);
        }
    }
    subdirs.into_iter().find_map(|d| search(&d, name, depth + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_uri() {
        let u = "jdt://contents/spring-core-6.1.2.jar/org.springframework.util/StringUtils.class?=demo/C%5C:%5C/Users%5C/me%5C/.m2%5C/repository%5C/org%5C/springframework%5C/spring-core%5C/6.1.2%5C/spring-core-6.1.2.jar=/maven.pomderived=/true=/=/maven.groupId=/org.springframework=/=/maven.artifactId=/spring-core=/=/maven.version=/6.1.2=/=/=/%3Corg.springframework.util(StringUtils.class";
        let c = parse_jdt_uri(u).unwrap();
        assert_eq!(c.fqcn, "org.springframework.util.StringUtils");
        assert!(c.jar_is_path);
        assert_eq!(c.jar, "C:/Users/me/.m2/repository/org/springframework/spring-core/6.1.2/spring-core-6.1.2.jar");
    }

    #[test]
    fn unix_uri_inner_class() {
        let u = "jdt://contents/guava-33.0.jar/com.google.common.collect/ImmutableMap$Builder.class?=app/%5C/home%5C/ana%5C/.m2%5C/repository%5C/com%5C/google%5C/guava%5C/guava%5C/33.0%5C/guava-33.0.jar=/maven.groupId=/com.google.guava=/=/=/%3Ccom.google.common.collect(ImmutableMap$Builder.class";
        let c = parse_jdt_uri(u).unwrap();
        assert_eq!(c.fqcn, "com.google.common.collect.ImmutableMap");
        assert_eq!(c.jar, "/home/ana/.m2/repository/com/google/guava/guava/33.0/guava-33.0.jar");
    }

    #[test]
    fn without_jar_path_falls_back_to_name() {
        let u = "jdt://contents/lombok-1.18.30.jar/lombok/Value.class?=x/%3Clombok(Value.class";
        let c = parse_jdt_uri(u).unwrap();
        assert_eq!(c.fqcn, "lombok.Value");
        assert!(!c.jar_is_path);
        assert_eq!(c.jar, "lombok-1.18.30.jar");
    }

    #[test]
    fn rejects_other_schemes() {
        assert!(parse_jdt_uri("file:///a/B.java").is_none());
        assert!(parse_jdt_uri("jdt://contents/a.jar/p/B.txt").is_none());
    }
}
