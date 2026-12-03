//! Registro de workspaces con nombre: `~/.caesar/workspaces/<id>.json` y `~/.caesar/app-state.json`
//! (`active_workspace_id`). Un workspace agrupa N raíces, variables de entorno por defecto y el estado
//! de la sesión (pestañas, pestaña activa, carpetas expandidas).
//!
//! Todas las funciones reciben el directorio base (`~/.caesar`) para poder testearse con un tempdir.
//! Escrituras atómicas (tmp + rename); ids estrictos (`[a-z0-9-]`, sin separadores ni `..`);
//! JSON corrupto → `.bak` y se ignora ese workspace.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::validate;
use crate::error::{AppError, AppResult};
use crate::util::paths::clean_canonicalize;

pub const COLORS: [&str; 5] = ["amber", "emerald", "crimson", "sky", "violet"];
pub const MAX_WORKSPACES: usize = 200;
const MAX_NAME: usize = 60;
const MAX_ENV: usize = 100;
const MAX_ENV_VALUE: usize = 4096;
const MAX_TABS: usize = 300;
const MAX_EXPANDED: usize = 3000;
const MAX_PATH_LEN: usize = 4096;

static LOCK: Mutex<()> = Mutex::new(());

fn lock_err<T>(_: T) -> AppError {
    AppError::Other("lock envenenado".into())
}

/// Directorio base `~/.caesar` (`CAESAR_HOME` lo sobrescribe, útil para pruebas).
pub fn caesar_home() -> PathBuf {
    if let Some(p) = std::env::var_os("CAESAR_HOME").filter(|s| !s.is_empty()) {
        return PathBuf::from(p);
    }
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    home.join(".caesar")
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceDef {
    pub id: String,
    pub name: String,
    pub color: String,
    /// `roots[0]` = raíz primaria (identidad de confianza). Rutas canónicas.
    #[serde(default)]
    pub roots: Vec<String>,
    #[serde(default)]
    pub default_env: HashMap<String, String>,
    #[serde(default)]
    pub open_tabs: Vec<String>,
    #[serde(default)]
    pub active_tab: Option<String>,
    #[serde(default)]
    pub expanded_folders: Vec<String>,
}

/// Estado de sesión que el frontend entrega al salir de un workspace.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct SessionSnapshot {
    #[serde(default)]
    pub open_tabs: Vec<String>,
    #[serde(default)]
    pub active_tab: Option<String>,
    #[serde(default)]
    pub expanded_folders: Vec<String>,
}

/// Entrada de creación/edición (todo opcional en edición).
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceInput {
    pub name: Option<String>,
    pub color: Option<String>,
    pub roots: Option<Vec<String>>,
    pub default_env: Option<HashMap<String, String>>,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
struct AppStateFile {
    #[serde(default)]
    active_workspace_id: Option<String>,
}

// ---------------------------------------------------------------- validación

/// Ids: 1–64 caracteres `[a-z0-9-]`, sin empezar/terminar en `-`. Nada de separadores, `..` ni mayúsculas.
pub fn validate_id(id: &str) -> AppResult<()> {
    let ok = !id.is_empty()
        && id.len() <= 64
        && !id.starts_with('-')
        && !id.ends_with('-')
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(AppError::InvalidArgument(format!("id de workspace inválido: {id:?}")))
    }
}

pub fn validate_name(name: &str) -> AppResult<String> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > MAX_NAME || n.chars().any(|c| c.is_control()) {
        return Err(AppError::InvalidArgument(format!("nombre inválido (1–{MAX_NAME} caracteres sin control)")));
    }
    Ok(n.to_string())
}

pub fn validate_color(color: &str) -> AppResult<()> {
    if COLORS.contains(&color) {
        Ok(())
    } else {
        Err(AppError::InvalidArgument(format!("color inválido: {color} (usa {})", COLORS.join("|"))))
    }
}

pub fn validate_env(env: &HashMap<String, String>) -> AppResult<()> {
    if env.len() > MAX_ENV {
        return Err(AppError::InvalidArgument(format!("máximo {MAX_ENV} variables de entorno")));
    }
    for (k, v) in env {
        let mut cs = k.chars();
        let first_ok = cs.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
        if !first_ok || k.len() > 128 || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(AppError::InvalidArgument(format!("nombre de variable inválido: {k:?}")));
        }
        if v.len() > MAX_ENV_VALUE || v.contains('\0') {
            return Err(AppError::InvalidArgument(format!("valor inválido para {k}")));
        }
    }
    Ok(())
}

/// Valida y canonicaliza las raíces (existentes, sin duplicados ni solapes). Vacío no vale.
pub fn validate_roots(roots: &[String]) -> AppResult<Vec<String>> {
    if roots.is_empty() {
        return Err(AppError::InvalidArgument("un workspace necesita al menos una carpeta".into()));
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for r in roots {
        if r.len() > MAX_PATH_LEN || r.contains('\0') {
            return Err(AppError::InvalidArgument("ruta inválida".into()));
        }
        let canon = validate::check_new_root(&out, Path::new(r))?;
        out.push(canon);
    }
    Ok(out.into_iter().map(|p| p.to_string_lossy().into_owned()).collect())
}

fn clean_list(v: Vec<String>, max: usize) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    v.into_iter()
        .filter(|s| !s.is_empty() && s.len() <= MAX_PATH_LEN && !s.contains('\0') && seen.insert(s.clone()))
        .take(max)
        .collect()
}

// ---------------------------------------------------------------- disco

fn ws_dir(base: &Path) -> PathBuf {
    base.join("workspaces")
}

fn ws_file(base: &Path, id: &str) -> AppResult<PathBuf> {
    validate_id(id)?;
    Ok(ws_dir(base).join(format!("{id}.json")))
}

fn app_state_file(base: &Path) -> PathBuf {
    base.join("app-state.json")
}

/// Escritura atómica: archivo temporal en la misma carpeta + rename.
fn atomic_write(path: &Path, text: &str) -> AppResult<()> {
    let dir = path.parent().ok_or_else(|| AppError::Other("ruta sin carpeta".into()))?;
    std::fs::create_dir_all(dir)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dir.join(format!("{name}.cc-tmp-{}", std::process::id()));
    std::fs::write(&tmp, text)?;
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(AppError::Io(e));
    }
    Ok(())
}

fn read_def(base: &Path, id: &str) -> AppResult<WorkspaceDef> {
    let p = ws_file(base, id)?;
    let text = std::fs::read_to_string(&p).map_err(|_| AppError::NotFound(format!("workspace {id}")))?;
    match serde_json::from_str::<WorkspaceDef>(&text) {
        // El id del contenido debe coincidir con el del archivo: evita suplantaciones.
        Ok(d) if d.id == id => Ok(d),
        _ => {
            let _ = std::fs::copy(&p, p.with_extension("json.bak"));
            Err(AppError::Other(format!("workspace {id} corrupto (copia en .bak)")))
        }
    }
}

fn write_def(base: &Path, d: &WorkspaceDef) -> AppResult<()> {
    let p = ws_file(base, &d.id)?;
    atomic_write(&p, &serde_json::to_string_pretty(d)?)
}

pub fn get(base: &Path, id: &str) -> AppResult<WorkspaceDef> {
    read_def(base, id)
}

/// Todos los workspaces legibles, ordenados por nombre. Los corruptos se omiten.
pub fn list(base: &Path) -> Vec<WorkspaceDef> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(ws_dir(base)) else { return out };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        let Some(id) = p.file_stem().and_then(|s| s.to_str()) else { continue };
        if let Ok(d) = read_def(base, id) {
            out.push(d);
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.id.cmp(&b.id)));
    out
}

pub fn active_id(base: &Path) -> Option<String> {
    let text = std::fs::read_to_string(app_state_file(base)).ok()?;
    let f: AppStateFile = serde_json::from_str(&text).ok()?;
    f.active_workspace_id.filter(|id| validate_id(id).is_ok())
}

pub fn set_active(base: &Path, id: Option<&str>) -> AppResult<()> {
    if let Some(i) = id {
        validate_id(i)?;
    }
    let f = AppStateFile { active_workspace_id: id.map(str::to_string) };
    atomic_write(&app_state_file(base), &serde_json::to_string_pretty(&f)?)
}

fn slug(name: &str) -> String {
    let mut s = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c);
        } else if !s.ends_with('-') && !s.is_empty() {
            s.push('-');
        }
    }
    let s = s.trim_matches('-').to_string();
    let s: String = s.chars().take(40).collect();
    let s = s.trim_matches('-').to_string();
    if s.is_empty() {
        "workspace".into()
    } else {
        s
    }
}

fn unique_id(base: &Path, name: &str) -> String {
    let s = slug(name);
    let mut id = s.clone();
    let mut n = 2;
    while ws_file(base, &id).map(|p| p.exists()).unwrap_or(true) {
        id = format!("{s}-{n}");
        n += 1;
    }
    id
}

// ---------------------------------------------------------------- operaciones

pub fn create(base: &Path, input: WorkspaceInput) -> AppResult<WorkspaceDef> {
    let _g = LOCK.lock().map_err(lock_err)?;
    let roots = validate_roots(&input.roots.unwrap_or_default())?;
    let name = validate_name(&input.name.unwrap_or_default())?;
    let color = input.color.unwrap_or_else(|| "sky".into());
    validate_color(&color)?;
    let env = input.default_env.unwrap_or_default();
    validate_env(&env)?;
    if list(base).len() >= MAX_WORKSPACES {
        return Err(AppError::InvalidArgument(format!("máximo {MAX_WORKSPACES} workspaces")));
    }
    let d = WorkspaceDef {
        id: unique_id(base, &name),
        name,
        color,
        roots,
        default_env: env,
        open_tabs: vec![],
        active_tab: None,
        expanded_folders: vec![],
    };
    write_def(base, &d)?;
    Ok(d)
}

pub fn update(base: &Path, id: &str, patch: WorkspaceInput) -> AppResult<WorkspaceDef> {
    let _g = LOCK.lock().map_err(lock_err)?;
    let mut d = read_def(base, id)?;
    if let Some(n) = patch.name {
        d.name = validate_name(&n)?;
    }
    if let Some(c) = patch.color {
        validate_color(&c)?;
        d.color = c;
    }
    if let Some(r) = patch.roots {
        d.roots = validate_roots(&r)?;
    }
    if let Some(e) = patch.default_env {
        validate_env(&e)?;
        d.default_env = e;
    }
    write_def(base, &d)?;
    Ok(d)
}

pub fn delete(base: &Path, id: &str) -> AppResult<()> {
    let _g = LOCK.lock().map_err(lock_err)?;
    let p = ws_file(base, id)?;
    if !p.exists() {
        return Err(AppError::NotFound(format!("workspace {id}")));
    }
    std::fs::remove_file(&p)?;
    if active_id(base).as_deref() == Some(id) {
        set_active(base, None)?;
    }
    Ok(())
}

pub fn save_session(base: &Path, id: &str, s: SessionSnapshot) -> AppResult<WorkspaceDef> {
    let _g = LOCK.lock().map_err(lock_err)?;
    let mut d = read_def(base, id)?;
    d.open_tabs = clean_list(s.open_tabs, MAX_TABS);
    d.active_tab = s.active_tab.filter(|t| !t.is_empty() && t.len() <= MAX_PATH_LEN && !t.contains('\0'));
    d.expanded_folders = clean_list(s.expanded_folders, MAX_EXPANDED);
    write_def(base, &d)?;
    Ok(d)
}

/// Compatibilidad: al abrir una carpeta suelta, reutiliza un workspace cuya raíz primaria sea esa
/// carpeta (prefiere el de 1 sola raíz) o crea uno de 1 raíz con el nombre de la carpeta.
/// `legacy_extra` = raíces adjuntas del antiguo `workspaces.json`, para migrarlas al crear.
pub fn ensure_for_folder(base: &Path, folder: &Path, legacy_extra: &[PathBuf]) -> AppResult<WorkspaceDef> {
    let key = folder.to_string_lossy().into_owned();
    let all = list(base);
    let mut cands: Vec<&WorkspaceDef> = all.iter().filter(|w| w.roots.first() == Some(&key)).collect();
    cands.sort_by_key(|w| w.roots.len());
    if let Some(w) = cands.first() {
        return Ok((*w).clone());
    }
    let name = folder
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| validate_name(n).is_ok())
        .unwrap_or_else(|| "Workspace".into());
    let mut roots = vec![key];
    for p in legacy_extra {
        if p.is_dir() {
            if let Ok(c) = clean_canonicalize(p) {
                roots.push(c.to_string_lossy().into_owned());
            }
        }
    }
    // Si alguna raíz heredada solapa, se ignora y queda solo la carpeta.
    let roots = validate_roots(&roots).or_else(|_| validate_roots(&roots[..1]))?;
    create(base, WorkspaceInput { name: Some(name), color: Some(pick_color(&all)), roots: Some(roots), default_env: None })
}

fn pick_color(existing: &[WorkspaceDef]) -> String {
    COLORS[existing.len() % COLORS.len()].to_string()
}

/// Sincroniza las raíces de un workspace con las del estado vivo (add/remove desde el árbol).
pub fn sync_roots(base: &Path, id: &str, roots: Vec<String>) -> AppResult<()> {
    let _g = LOCK.lock().map_err(lock_err)?;
    let mut d = read_def(base, id)?;
    d.roots = roots;
    write_def(base, &d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fx() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let b = clean_canonicalize(d.path()).unwrap();
        let (r1, r2) = (b.join("api"), b.join("web"));
        std::fs::create_dir_all(&r1).unwrap();
        std::fs::create_dir_all(&r2).unwrap();
        (d, b.join("home"), r1, r2)
    }

    fn input(name: &str, roots: &[&Path]) -> WorkspaceInput {
        WorkspaceInput {
            name: Some(name.into()),
            color: Some("amber".into()),
            roots: Some(roots.iter().map(|p| p.to_string_lossy().into_owned()).collect()),
            default_env: None,
        }
    }

    #[test]
    fn ids_reject_traversal_and_junk() {
        for bad in ["", "..", "../x", "a/b", "a\\b", "A", "a b", "-a", "a-", "a.json", &"x".repeat(65), "con\0"] {
            assert!(validate_id(bad).is_err(), "{bad:?}");
        }
        for ok in ["a", "mi-ws-2", "0"] {
            assert!(validate_id(ok).is_ok());
        }
        let (_d, home, ..) = fx();
        assert!(get(&home, "../../etc/passwd").is_err());
        assert!(delete(&home, "..").is_err());
        assert!(set_active(&home, Some("../x")).is_err());
    }

    #[test]
    fn create_roundtrip_list_update_delete() {
        let (_d, home, r1, r2) = fx();
        let a = create(&home, input("Mi API", &[&r1, &r2])).unwrap();
        assert_eq!(a.id, "mi-api");
        assert_eq!(a.roots.len(), 2);
        // mismo nombre → id único
        let b = create(&home, input("Mi API", &[&r1])).unwrap();
        assert_eq!(b.id, "mi-api-2");
        assert_eq!(list(&home).len(), 2);
        let mut env = HashMap::new();
        env.insert("DB_URL".to_string(), "x".to_string());
        let u = update(
            &home,
            &a.id,
            WorkspaceInput { name: Some("Otro".into()), color: Some("violet".into()), roots: None, default_env: Some(env.clone()) },
        )
        .unwrap();
        assert_eq!((u.name.as_str(), u.color.as_str(), u.default_env.clone()), ("Otro", "violet", env));
        assert_eq!(get(&home, &a.id).unwrap(), u);
        delete(&home, &a.id).unwrap();
        assert!(get(&home, &a.id).is_err());
        assert_eq!(list(&home).len(), 1);
        // sin restos de tmp
        assert!(std::fs::read_dir(ws_dir(&home)).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().contains("tmp")));
    }

    #[test]
    fn strict_validation() {
        let (_d, home, r1, _r2) = fx();
        let mut i = input("x", &[&r1]);
        i.color = Some("rosa".into());
        assert!(create(&home, i).is_err());
        assert!(create(&home, input("   ", &[&r1])).is_err());
        assert!(create(&home, input("x", &[])).is_err());
        assert!(create(&home, input("x", &[&r1.join("noexiste")])).is_err());
        assert!(create(&home, input("x", &[&r1, &r1])).is_err());
        assert!(create(&home, input("x", &[&r1, &r1.join("..").join("api")])).is_err());
        let mut i = input("x", &[&r1]);
        i.default_env = Some([("1BAD".to_string(), "v".to_string())].into());
        assert!(create(&home, i).is_err());
        let mut i = input("x", &[&r1]);
        i.default_env = Some([("A=B".to_string(), "v".to_string())].into());
        assert!(create(&home, i).is_err());
        let mut i = input("x", &[&r1]);
        i.default_env = Some([("OK".to_string(), "a\0b".to_string())].into());
        assert!(create(&home, i).is_err());
    }

    #[test]
    fn session_snapshot_is_cleaned_and_persisted() {
        let (_d, home, r1, _) = fx();
        let w = create(&home, input("s", &[&r1])).unwrap();
        let s = SessionSnapshot {
            open_tabs: vec!["a.rs".into(), "a.rs".into(), "".into(), "b.rs".into()],
            active_tab: Some("b.rs".into()),
            expanded_folders: vec!["/x".into()],
        };
        let d = save_session(&home, &w.id, s).unwrap();
        assert_eq!(d.open_tabs, vec!["a.rs", "b.rs"]);
        assert_eq!(get(&home, &w.id).unwrap().active_tab.as_deref(), Some("b.rs"));
    }

    #[test]
    fn ensure_for_folder_reuses_or_creates() {
        let (_d, home, r1, r2) = fx();
        let a = ensure_for_folder(&home, &r1, &[]).unwrap();
        assert_eq!(a.name, "api");
        assert_eq!(a.roots.len(), 1);
        let again = ensure_for_folder(&home, &r1, &[]).unwrap();
        assert_eq!(again.id, a.id);
        assert_eq!(list(&home).len(), 1);
        // raíces heredadas del store antiguo
        let b = ensure_for_folder(&home, &r2, &[r1.clone()]).unwrap();
        assert_eq!(b.roots.len(), 2);
    }

    #[test]
    fn active_id_roundtrip_and_delete_clears_it() {
        let (_d, home, r1, _) = fx();
        assert_eq!(active_id(&home), None);
        let w = create(&home, input("act", &[&r1])).unwrap();
        set_active(&home, Some(&w.id)).unwrap();
        assert_eq!(active_id(&home).as_deref(), Some("act"));
        delete(&home, &w.id).unwrap();
        assert_eq!(active_id(&home), None);
        // app-state manipulado con id malicioso → se ignora
        std::fs::write(app_state_file(&home), r#"{"active_workspace_id":"../x"}"#).unwrap();
        assert_eq!(active_id(&home), None);
    }

    #[test]
    fn corrupt_or_spoofed_file_is_skipped_with_backup() {
        let (_d, home, r1, _) = fx();
        let w = create(&home, input("ok", &[&r1])).unwrap();
        std::fs::write(ws_dir(&home).join("bad.json"), "{nope").unwrap();
        // archivo cuyo id interno no coincide con su nombre
        let spoof = serde_json::to_string(&WorkspaceDef { id: "other".into(), ..w.clone() }).unwrap();
        std::fs::write(ws_dir(&home).join("spoof.json"), spoof).unwrap();
        let l = list(&home);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].id, "ok");
        assert!(ws_dir(&home).join("bad.json.bak").is_file());
    }
}
