use std::io::Write;
use std::path::{Path, PathBuf};

use super::FileContent;
use crate::error::{AppError, AppResult};

const MAX_FILE_BYTES: u64 = 10 * 1024 * 1024;
/// Por encima de esto solo se lee el principio (`truncated`).
const TRUNCATE_BYTES: u64 = 5 * 1024 * 1024;

/// Valida un nombre de archivo/carpeta (sin separadores, sin `..`, no vacío).
pub fn validate_name(name: &str) -> AppResult<()> {
    let t = name.trim();
    if t.is_empty()
        || t != name
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || name == "."
        || name == ".."
    {
        return Err(AppError::InvalidArgument(format!("nombre no válido: {name:?}")));
    }
    Ok(())
}

/// Decodifica `bytes`; si `cut` y el final parte un carácter UTF-8, descarta la cola incompleta.
fn decode(bytes: Vec<u8>, cut: bool) -> String {
    if cut {
        if let Err(e) = std::str::from_utf8(&bytes) {
            if e.error_len().is_none() {
                let ok = e.valid_up_to();
                return String::from_utf8_lossy(&bytes[..ok]).into_owned();
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

pub fn read_file(path: &Path) -> AppResult<FileContent> {
    use std::io::Read;
    let p = path.to_string_lossy().into_owned();
    let meta = std::fs::metadata(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => AppError::NotFound(p.clone()),
        _ => AppError::Io(e),
    })?;
    if meta.is_dir() {
        return Err(AppError::InvalidArgument(format!("es una carpeta: {p}")));
    }
    if meta.len() > MAX_FILE_BYTES {
        return Ok(FileContent { path: p, text: String::new(), is_binary: false, too_large: true, truncated: false });
    }
    let truncated = meta.len() > TRUNCATE_BYTES;
    let mut bytes = Vec::new();
    if truncated {
        std::fs::File::open(path)?.take(TRUNCATE_BYTES).read_to_end(&mut bytes)?;
    } else {
        bytes = std::fs::read(path)?;
    }
    if bytes.iter().take(8192).any(|b| *b == 0) {
        return Ok(FileContent { path: p, text: String::new(), is_binary: true, too_large: false, truncated: false });
    }
    Ok(FileContent { path: p, text: decode(bytes, truncated), is_binary: false, too_large: false, truncated })
}

/// Escritura atómica: temporal en el mismo directorio + rename.
pub fn write_file(path: &Path, text: &str) -> AppResult<()> {
    let parent = path
        .parent()
        .ok_or_else(|| AppError::InvalidArgument(path.display().to_string()))?;
    let name = path
        .file_name()
        .ok_or_else(|| AppError::InvalidArgument(path.display().to_string()))?
        .to_string_lossy();
    let tmp = parent.join(format!("{name}.cc-tmp-{}", uuid::Uuid::new_v4().simple()));
    let result = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        if let Ok(meta) = std::fs::metadata(path) {
            let _ = std::fs::set_permissions(&tmp, meta.permissions());
        }
        std::fs::rename(&tmp, path)
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(AppError::Io(e));
    }
    Ok(())
}

fn new_child(parent: &Path, name: &str) -> AppResult<PathBuf> {
    validate_name(name)?;
    if !parent.is_dir() {
        return Err(AppError::NotFound(parent.display().to_string()));
    }
    let target = parent.join(name);
    if target.symlink_metadata().is_ok() {
        return Err(AppError::AlreadyExists(target.display().to_string()));
    }
    Ok(target)
}

pub fn create_file(parent: &Path, name: &str) -> AppResult<PathBuf> {
    let target = new_child(parent, name)?;
    std::fs::OpenOptions::new().write(true).create_new(true).open(&target)?;
    Ok(target)
}

pub fn create_dir(parent: &Path, name: &str) -> AppResult<PathBuf> {
    let target = new_child(parent, name)?;
    std::fs::create_dir(&target)?;
    Ok(target)
}

pub fn rename(path: &Path, new_name: &str) -> AppResult<PathBuf> {
    validate_name(new_name)?;
    let parent = path
        .parent()
        .ok_or_else(|| AppError::InvalidArgument(path.display().to_string()))?;
    let target = parent.join(new_name);
    if target == path {
        return Ok(target);
    }
    // Cambio solo de mayúsculas en FS insensibles: el destino "existe" pero es el mismo archivo.
    let case_only = path.to_string_lossy().to_lowercase() == target.to_string_lossy().to_lowercase();
    if !case_only && target.symlink_metadata().is_ok() {
        return Err(AppError::AlreadyExists(target.display().to_string()));
    }
    std::fs::rename(path, &target)?;
    Ok(target)
}

/// Qué hacer si el destino ya existe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conflict {
    Fail,
    Overwrite,
    /// Genera un nombre libre estilo IntelliJ (`ArchivoCopy.java`, `ArchivoCopy2.java`).
    Rename,
}

impl Conflict {
    pub fn parse(s: &str) -> AppResult<Self> {
        match s {
            "fail" => Ok(Self::Fail),
            "overwrite" => Ok(Self::Overwrite),
            "rename" => Ok(Self::Rename),
            other => Err(AppError::InvalidArgument(format!("conflicto desconocido: {other}"))),
        }
    }
}

fn split_ext(name: &str, is_dir: bool) -> (&str, &str) {
    if is_dir {
        return (name, "");
    }
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

/// Nombre sin colisión en `dir`: `Foo.java` -> `FooCopy.java`, `FooCopy2.java`…; con snake_case `foo_copy.rs`, `foo_copy2.rs`.
pub fn unique_name(dir: &Path, name: &str, is_dir: bool) -> String {
    let (stem, ext) = split_ext(name, is_dir);
    let snake = stem.contains('_') || (stem.chars().any(|c| c.is_alphabetic()) && stem == stem.to_lowercase() && stem.contains('-'));
    let sep = if stem.contains('-') && !stem.contains('_') { "-copy" } else if snake { "_copy" } else { "Copy" };
    let mut n = 1u32;
    loop {
        let suffix = if n == 1 { sep.to_string() } else { format!("{sep}{n}") };
        let cand = format!("{stem}{suffix}{ext}");
        if dir.join(&cand).symlink_metadata().is_err() {
            return cand;
        }
        n += 1;
    }
}

fn copy_tree(src: &Path, dst: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(src)?;
    let ft = meta.file_type();
    if ft.is_symlink() {
        #[cfg(unix)]
        {
            return std::os::unix::fs::symlink(std::fs::read_link(src)?, dst);
        }
        #[cfg(not(unix))]
        {
            // Windows: los enlaces a archivo se copian como archivo; los de carpeta se omiten.
            if std::fs::metadata(src).map(|m| m.is_file()).unwrap_or(false) {
                std::fs::copy(src, dst)?;
            }
            return Ok(());
        }
    }
    if ft.is_dir() {
        std::fs::create_dir(dst)?;
        for e in std::fs::read_dir(src)? {
            let e = e?;
            copy_tree(&e.path(), &dst.join(e.file_name()))?;
        }
        let _ = std::fs::set_permissions(dst, meta.permissions());
        Ok(())
    } else {
        std::fs::copy(src, dst).map(|_| ())
    }
}

fn remove_any(p: &Path) -> std::io::Result<()> {
    let m = std::fs::symlink_metadata(p)?;
    if m.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) }
}

/// Valida origen/destino y resuelve el destino final aplicando la política de conflicto.
/// `None` = no hay nada que hacer (mover a su propia carpeta).
fn plan_target(src: &Path, dest_dir: &Path, name: Option<&str>, conflict: Conflict, moving: bool) -> AppResult<Option<PathBuf>> {
    let meta = src
        .symlink_metadata()
        .map_err(|_| AppError::NotFound(src.display().to_string()))?;
    let is_dir = meta.is_dir();
    if !dest_dir.is_dir() {
        return Err(AppError::InvalidArgument(format!("el destino no es una carpeta: {}", dest_dir.display())));
    }
    let file_name = match name {
        Some(n) => n.to_string(),
        None => src
            .file_name()
            .ok_or_else(|| AppError::InvalidArgument(src.display().to_string()))?
            .to_string_lossy()
            .into_owned(),
    };
    validate_name(&file_name)?;
    if is_dir && dest_dir.starts_with(src) {
        return Err(AppError::InvalidArgument(format!(
            "no se puede {} la carpeta «{}» dentro de sí misma o de una de sus subcarpetas",
            if moving { "mover" } else { "copiar" },
            file_name
        )));
    }
    let mut target = dest_dir.join(&file_name);
    if moving && target == src {
        return Ok(None);
    }
    if target.symlink_metadata().is_ok() {
        let same = target == src;
        match conflict {
            Conflict::Rename => target = dest_dir.join(unique_name(dest_dir, &file_name, is_dir)),
            _ if same => {
                return Err(AppError::AlreadyExists(format!("{} (origen y destino coinciden)", target.display())))
            }
            Conflict::Fail => return Err(AppError::AlreadyExists(target.display().to_string())),
            Conflict::Overwrite => {
                if src.starts_with(&target) {
                    return Err(AppError::InvalidArgument(
                        "no se puede sobrescribir una carpeta que contiene el elemento de origen".into(),
                    ));
                }
                let tm = target.symlink_metadata()?;
                if tm.is_dir() != is_dir {
                    return Err(AppError::InvalidArgument(format!(
                        "no se puede sobrescribir {} con {}: {}",
                        if tm.is_dir() { "una carpeta" } else { "un archivo" },
                        if is_dir { "una carpeta" } else { "un archivo" },
                        target.display()
                    )));
                }
            }
        }
    }
    Ok(Some(target))
}

pub fn exists_in(dir: &Path, name: &str) -> AppResult<bool> {
    validate_name(name)?;
    Ok(dir.join(name).symlink_metadata().is_ok())
}

/// Copia (recursiva si es carpeta) `src` dentro de `dest_dir`. Devuelve la ruta creada.
pub fn copy_into(src: &Path, dest_dir: &Path, conflict: Conflict) -> AppResult<PathBuf> {
    let target = plan_target(src, dest_dir, None, conflict, false)?
        .ok_or_else(|| AppError::InvalidArgument("nada que copiar".into()))?;
    if conflict == Conflict::Overwrite && target.symlink_metadata().is_ok() {
        remove_any(&target).map_err(|e| AppError::Other(format!("no se pudo reemplazar {}: {e}", target.display())))?;
    }
    if let Err(e) = copy_tree(src, &target) {
        let _ = remove_any(&target);
        return Err(AppError::Other(format!("no se pudo copiar a {}: {e}", target.display())));
    }
    Ok(target)
}

fn is_cross_device(e: &std::io::Error) -> bool {
    // EXDEV (18) en Unix, ERROR_NOT_SAME_DEVICE (17) en Windows.
    matches!(e.raw_os_error(), Some(18) | Some(17))
}

/// Mueve `src` a `dest_dir` (rename atómico; entre volúmenes copia y borra). Devuelve la ruta final
/// (la propia `src` si ya estaba en esa carpeta).
pub fn move_into(src: &Path, dest_dir: &Path, conflict: Conflict) -> AppResult<PathBuf> {
    let Some(target) = plan_target(src, dest_dir, None, conflict, true)? else {
        return Ok(src.to_path_buf());
    };
    if conflict == Conflict::Overwrite && target.symlink_metadata().is_ok() {
        remove_any(&target).map_err(|e| AppError::Other(format!("no se pudo reemplazar {}: {e}", target.display())))?;
    }
    match std::fs::rename(src, &target) {
        Ok(()) => Ok(target),
        Err(e) if is_cross_device(&e) => {
            if let Err(e) = copy_tree(src, &target) {
                let _ = remove_any(&target);
                return Err(AppError::Other(format!("no se pudo mover a {}: {e}", target.display())));
            }
            remove_any(src).map_err(|e| {
                AppError::Other(format!("copiado a {}, pero no se pudo borrar el origen: {e}", target.display()))
            })?;
            Ok(target)
        }
        Err(e) => Err(AppError::Other(format!("no se pudo mover «{}»: {e}", src.display()))),
    }
}

pub fn delete(path: &Path) -> AppResult<()> {
    if path.symlink_metadata().is_err() {
        return Err(AppError::NotFound(path.display().to_string()));
    }
    trash::delete(path).map_err(|e| AppError::Other(format!("papelera: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_file_not_truncated_and_big_is_cut_on_utf8_boundary() {
        let d = tempfile::tempdir().unwrap();
        let small = d.path().join("s.txt");
        std::fs::write(&small, "hola").unwrap();
        let c = read_file(&small).unwrap();
        assert_eq!((c.text.as_str(), c.truncated, c.too_large), ("hola", false, false));

        // 6 MB de "€" (3 bytes): 5 MiB no es múltiplo de 3 -> parte un carácter.
        let big = d.path().join("b.txt");
        std::fs::write(&big, "€".repeat(2 * 1024 * 1024)).unwrap();
        let c = read_file(&big).unwrap();
        assert!(c.truncated && !c.too_large && !c.is_binary);
        assert!(!c.text.contains('\u{FFFD}'));
        assert!(c.text.len() as u64 <= TRUNCATE_BYTES && c.text.len() as u64 > TRUNCATE_BYTES - 3);

        let huge = d.path().join("h.txt");
        std::fs::write(&huge, vec![b'a'; 11 * 1024 * 1024]).unwrap();
        let c = read_file(&huge).unwrap();
        assert!(c.too_large && !c.truncated);
    }

    #[test]
    fn copy_move_and_guards() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        std::fs::create_dir_all(r.join("a/sub")).unwrap();
        std::fs::write(r.join("a/sub/f.txt"), "x").unwrap();
        std::fs::create_dir(r.join("b")).unwrap();
        // copia recursiva
        let c = copy_into(&r.join("a"), &r.join("b"), Conflict::Fail).unwrap();
        assert!(c.join("sub/f.txt").is_file());
        // colisión
        assert!(matches!(copy_into(&r.join("a"), &r.join("b"), Conflict::Fail), Err(AppError::AlreadyExists(_))));
        // copia en la misma carpeta => nombre libre
        std::fs::write(r.join("Foo.java"), "").unwrap();
        let c1 = copy_into(&r.join("Foo.java"), r, Conflict::Rename).unwrap();
        assert_eq!(c1.file_name().unwrap(), "FooCopy.java");
        let c2 = copy_into(&r.join("Foo.java"), r, Conflict::Rename).unwrap();
        assert_eq!(c2.file_name().unwrap(), "FooCopy2.java");
        std::fs::write(r.join("mi_archivo.rs"), "").unwrap();
        assert_eq!(copy_into(&r.join("mi_archivo.rs"), r, Conflict::Rename).unwrap().file_name().unwrap(), "mi_archivo_copy.rs");
        // dentro de sí misma
        assert!(copy_into(&r.join("a"), &r.join("a/sub"), Conflict::Fail).is_err());
        assert!(move_into(&r.join("a"), &r.join("a/sub"), Conflict::Fail).is_err());
        // mover al mismo padre: no-op
        assert_eq!(move_into(&r.join("Foo.java"), r, Conflict::Fail).unwrap(), r.join("Foo.java"));
        // mover con sobrescritura
        std::fs::write(r.join("b/Foo.java"), "old").unwrap();
        let m = move_into(&r.join("Foo.java"), &r.join("b"), Conflict::Overwrite).unwrap();
        assert_eq!(std::fs::read_to_string(m).unwrap(), "");
        assert!(!r.join("Foo.java").exists());
    }
}
