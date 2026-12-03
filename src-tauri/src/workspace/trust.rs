//! Workspace Trust: ninguna carpeta puede ejecutar código (terminal, servicios, Run, LSP, agentes)
//! hasta que el usuario la marca como de confianza. Persistido en `<app_data>/trusted.json`
//! (rutas canónicas de la raíz primaria). Escritura atómica; JSON corrupto = nada confiable.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::error::{AppError, AppResult};

const MAX_ENTRIES: usize = 500;

fn file(dir: &Path) -> PathBuf {
    dir.join("trusted.json")
}

pub fn load(dir: &Path) -> HashSet<PathBuf> {
    let Ok(text) = std::fs::read_to_string(file(dir)) else { return HashSet::new() };
    serde_json::from_str::<Vec<String>>(&text)
        .map(|v| v.into_iter().take(MAX_ENTRIES).map(PathBuf::from).collect())
        .unwrap_or_default()
}

pub fn save(dir: &Path, set: &HashSet<PathBuf>) -> AppResult<()> {
    let mut v: Vec<String> = set.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    v.sort();
    v.truncate(MAX_ENTRIES);
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("trusted.json.cc-tmp-{}", std::process::id()));
    std::fs::write(&tmp, serde_json::to_string_pretty(&v)?)?;
    if let Err(e) = std::fs::rename(&tmp, file(dir)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(AppError::Io(e));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_corrupt_file_means_untrusted() {
        let d = tempfile::tempdir().unwrap();
        assert!(load(d.path()).is_empty());
        let mut s = HashSet::new();
        s.insert(PathBuf::from("/a/b"));
        save(d.path(), &s).unwrap();
        assert_eq!(load(d.path()), s);
        std::fs::write(file(d.path()), "{no es json").unwrap();
        assert!(load(d.path()).is_empty());
    }
}
