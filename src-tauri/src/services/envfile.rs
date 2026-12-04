//! Lectura de ficheros `.env` que NO traga errores en silencio: devuelve las variables válidas y un aviso
//! por cada línea que se ha ignorado (sin incluir su valor: puede ser un secreto).

use std::path::Path;

/// `(variables, avisos)`. Un `.env` ilegible da cero variables y un aviso.
pub fn parse_env_file(path: &Path) -> (Vec<(String, String)>, Vec<String>) {
    let mut vars = Vec::new();
    let mut warns = Vec::new();
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            warns.push(format!("aviso: no se pudo leer {}: {e}", path.display()));
            return (vars, warns);
        }
    };
    // Un BOM UTF-8 (Notepad/PowerShell) hace que dotenvy rechace la PRIMERA línea del fichero.
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(&bytes);
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    for item in dotenvy::Iter::new(body) {
        match item {
            Ok(kv) => vars.push(kv),
            Err(dotenvy::Error::LineParse(line, _)) => {
                let key = line.split('=').next().unwrap_or("").trim();
                let key: String = key.chars().take(40).collect();
                warns.push(format!("aviso: {name}: línea ignorada (sintaxis inválida) cerca de «{key}»"));
            }
            Err(dotenvy::Error::Io(e)) => {
                warns.push(format!("aviso: {name}: error de lectura ({e}); ¿el fichero no es UTF-8?"));
                break;
            }
            Err(e) => warns.push(format!("aviso: {name}: {e}")),
        }
    }
    (vars, warns)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str, content: &[u8]) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("cc-envfile-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join(".env");
        std::fs::write(&p, content).unwrap();
        p
    }

    #[test]
    fn malformed_line_warns_without_value_and_keeps_the_rest() {
        let p = tmp("bad", b"AWS_PROFILE=gpsdev\nthis is not valid secret123\nAWS_REGION=eu-west-1\n");
        let (vars, warns) = parse_env_file(&p);
        assert_eq!(vars, vec![("AWS_PROFILE".into(), "gpsdev".into()), ("AWS_REGION".into(), "eu-west-1".into())]);
        assert_eq!(warns.len(), 1, "{warns:?}");
        assert!(warns[0].contains("línea ignorada"));
    }

    #[test]
    fn utf8_bom_does_not_drop_the_first_variable() {
        let mut c = vec![0xEF, 0xBB, 0xBF];
        c.extend_from_slice(b"AWS_PROFILE=gpsdev\nX=1\n");
        let (vars, warns) = parse_env_file(&tmp("bom", &c));
        assert!(warns.is_empty(), "{warns:?}");
        assert_eq!(vars[0], ("AWS_PROFILE".into(), "gpsdev".into()));
    }

    #[test]
    fn missing_file_warns() {
        let (vars, warns) = parse_env_file(Path::new("Z:/nope/.env"));
        assert!(vars.is_empty());
        assert!(warns[0].contains("no se pudo leer"));
    }
}
