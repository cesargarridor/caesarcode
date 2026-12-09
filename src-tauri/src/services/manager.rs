use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};

use super::logs::LogStore;
use super::metrics::Sampler;
use super::ports::is_port_open;
use super::process_tree::{kill_group_best_effort, kill_tree};
use super::{config, now_ms, LogLine, ServiceConfig, ServiceState, ServiceStatus};
use crate::error::{AppError, AppResult};
use crate::util::paths::ensure_in_workspace;
use crate::workspace::display_names;

/// Envía un lote; devuelve `false` si el receptor desapareció (se descarta la suscripción).
pub type LogSink = Box<dyn Fn(Vec<LogLine>) -> bool + Send + Sync>;
pub type StatusSink = Box<dyn Fn(Vec<ServiceStatus>) -> bool + Send + Sync>;

const KILL_GRACE: Duration = Duration::from_secs(3);
const LOG_BATCH: usize = 2000;
/// Contenido del `.cmd` temporal que ejecuta `command` y devuelve su código de salida.
pub(crate) fn batch_body(command: &str) -> String {
    let utf8 = if command.is_ascii() { "" } else { "@chcp 65001 >nul\r\n" };
    format!("@echo off\r\n{utf8}{command}\r\nexit /b %errorlevel%\r\n")
}

/// Si el comando lleva comillas, lo escribe en un `.cmd` temporal y devuelve su ruta (los viejos se limpian).
#[cfg(windows)]
fn write_batch_for(command: &str) -> Option<PathBuf> {
    if !command.contains('"') {
        return None;
    }
    let dir = std::env::temp_dir().join("caesarcode-run");
    std::fs::create_dir_all(&dir).ok()?;
    if let Ok(rd) = std::fs::read_dir(&dir) {
        let day = Duration::from_secs(24 * 3600);
        for e in rd.flatten() {
            if e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > day) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let path = dir.join(format!("run-{}-{}.cmd", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
    std::fs::write(&path, batch_body(command)).ok()?;
    Some(path)
}

/// Respuesta a `ESC[6n` (informe de posición del cursor): fila 1, columna 1.
const CURSOR_REPORT: &[u8] = b"[1;1R";

/// Cuenta las consultas `ESC[6n` de un fragmento de salida del PTY, aunque lleguen partidas entre dos lecturas
/// (`carry` guarda el final incompleto del fragmento anterior).
fn count_cursor_queries(carry: &mut Vec<u8>, chunk: &[u8]) -> usize {
    const Q: &[u8] = b"[6n";
    carry.extend_from_slice(chunk);
    let mut n = 0;
    let mut i = 0;
    while i + Q.len() <= carry.len() {
        if &carry[i..i + Q.len()] == Q {
            n += 1;
            i += Q.len();
        } else {
            i += 1;
        }
    }
    // Conserva como mucho los últimos 3 bytes (prefijo posible de una consulta partida).
    let keep = carry.len().saturating_sub(i).min(Q.len() - 1);
    let start = carry.len() - keep;
    carry.drain(..start);
    n
}

/// Margen para que el lector drene el PTY de un proceso ya muerto antes de cerrarlo.
const MASTER_DRAIN_GRACE: Duration = Duration::from_millis(400);
/// En reposo (sin servicios Running) las métricas/puertos se muestrean cada N ciclos de 1 s.
const IDLE_SAMPLE_EVERY: u64 = 5;
/// Sondeos TCP simultáneos como máximo.
const PORT_PROBE_PARALLEL: usize = 8;

struct Runtime {
    run_id: u64,
    state: ServiceState,
    pid: Option<u32>,
    child: Option<Box<dyn Child + Send + Sync>>,
    master: Option<Box<dyn MasterPty + Send>>,
    started_at: Option<u64>,
    exit_code: Option<i32>,
    user_stopped: bool,
    message: Option<String>,
    cpu: f32,
    memory_mb: f64,
    /// Resolviendo/compilando (Maven…) antes de lanzar el proceso: visible como «Starting» con logs.
    preparing: bool,
}

impl Runtime {
    fn busy(&self) -> bool {
        matches!(self.state, ServiceState::Starting | ServiceState::Running | ServiceState::Stopping)
    }
}

/// Servicio con la raíz a la que pertenece. `cfg.id` es el id VISIBLE (único entre raíces);
/// `raw_id` es el que se persiste en `services.json`.
#[derive(Clone)]
struct Loaded {
    root: PathBuf,
    raw_id: String,
    cfg: ServiceConfig,
}

/// Id visible: el crudo en la raíz primaria (`roots[0]`); `"<nombreRaíz>/<id>"` en las demás.
fn visible_id(roots: &[PathBuf], root: &Path, raw: &str) -> String {
    match roots.iter().position(|r| r == root) {
        Some(0) | None => raw.to_string(),
        Some(i) => format!("{}/{raw}", display_names(roots)[i]),
    }
}

/// Id visible de un servicio efímero: conserva el prefijo (`file:`, `run:`, `auto:`) para no romper al frontend.
fn visible_ephemeral_id(roots: &[PathBuf], root: &Path, raw: &str) -> String {
    match roots.iter().position(|r| r == root) {
        Some(0) | None => raw.to_string(),
        Some(i) => {
            let name = &display_names(roots)[i];
            match raw.split_once(':') {
                Some((prefix, rest)) => format!("{prefix}:{name}/{rest}"),
                None => format!("{name}/{raw}"),
            }
        }
    }
}

pub struct ServiceManager {
    /// `roots[0]` = primaria.
    roots: RwLock<Vec<PathBuf>>,
    /// Raíces de un workspace anterior cuyos servicios siguen vivos en segundo plano (cambio de
    /// workspace con «mantener»). Se purgan en cuanto sus servicios se paran.
    parked: Mutex<Vec<PathBuf>>,
    /// Variables por defecto del workspace activo; las de cada servicio/Run las sobrescriben.
    default_env: RwLock<HashMap<String, String>>,
    /// Perfiles elegidos en el selector (SPRING_PROFILES_ACTIVE / AWS_PROFILE); ganan a `cfg.env`.
    profile_env: RwLock<HashMap<String, String>>,
    configs: Mutex<Vec<Loaded>>,
    ephemeral: Mutex<Vec<Loaded>>,
    runtimes: Mutex<HashMap<String, Runtime>>,
    port_open: Mutex<HashMap<String, bool>>,
    logs: Mutex<LogStore>,
    log_sink: Mutex<Option<LogSink>>,
    status_sink: Mutex<Option<StatusSink>>,
    loops_started: AtomicBool,
    shutting_down: AtomicBool,
    next_run: AtomicU64,
}

fn poisoned<T>(_: T) -> AppError {
    AppError::Service("lock envenenado".into())
}

impl ServiceManager {
    pub fn new() -> Self {
        Self {
            roots: RwLock::new(Vec::new()),
            parked: Mutex::new(Vec::new()),
            default_env: RwLock::new(HashMap::new()),
            profile_env: RwLock::new(HashMap::new()),
            configs: Mutex::new(Vec::new()),
            ephemeral: Mutex::new(Vec::new()),
            runtimes: Mutex::new(HashMap::new()),
            port_open: Mutex::new(HashMap::new()),
            logs: Mutex::new(LogStore::new()),
            log_sink: Mutex::new(None),
            status_sink: Mutex::new(None),
            loops_started: AtomicBool::new(false),
            shutting_down: AtomicBool::new(false),
            next_run: AtomicU64::new(1),
        }
    }

    // ---------- workspace / configuración ----------

    fn roots(&self) -> AppResult<Vec<PathBuf>> {
        let r = self.roots.read().map_err(poisoned)?.clone();
        if r.is_empty() {
            Err(AppError::NoWorkspace)
        } else {
            Ok(r)
        }
    }

    #[cfg(test)]
    fn primary(&self) -> AppResult<PathBuf> {
        Ok(self.roots()?.remove(0))
    }

    /// Una raíz del workspace (None = primaria) o `OutsideWorkspace`.
    fn check_root(&self, root: &Path) -> AppResult<Vec<PathBuf>> {
        let roots = self.roots()?;
        if roots.iter().any(|r| r == root) {
            Ok(roots)
        } else {
            Err(AppError::OutsideWorkspace(root.display().to_string()))
        }
    }

    fn load_root(roots: &[PathBuf], root: &Path) -> AppResult<Vec<Loaded>> {
        Ok(config::load(root)?
            .into_iter()
            .map(|mut c| {
                let raw_id = c.id.clone();
                c.id = visible_id(roots, root, &raw_id);
                Loaded { root: root.to_path_buf(), raw_id, cfg: c }
            })
            .collect())
    }

    /// Cambia de workspace (una sola raíz): para todo lo del anterior y recarga la configuración.
    /// Reabrir el MISMO root (p. ej. recarga del webview) conserva servicios y logs en marcha.
    #[cfg(test)]
    pub fn set_workspace(&self, root: PathBuf) -> AppResult<()> {
        self.set_roots(vec![root])
    }

    /// Fija las raíces del workspace (`roots[0]` = primaria) y recarga la configuración de todas.
    /// - Otra primaria (o primer uso): se para y limpia todo lo anterior.
    /// - Misma primaria: solo se paran servicios/logs/efímeros de las raíces que desaparecen
    ///   (o cuyo nombre visible cambia, porque sus ids cambiarían); las demás siguen en marcha.
    pub fn set_roots(&self, new: Vec<PathBuf>) -> AppResult<()> {
        if new.is_empty() {
            return Err(AppError::NoWorkspace);
        }
        let old = self.roots.read().map_err(poisoned)?.clone();
        if old.first() != new.first() {
            self.stop_all_blocking();
            if let Ok(mut rt) = self.runtimes.lock() {
                rt.clear();
            }
            if let Ok(mut p) = self.port_open.lock() {
                p.clear();
            }
            if let Ok(mut l) = self.logs.lock() {
                l.clear(None);
            }
            if let Ok(mut e) = self.ephemeral.lock() {
                e.clear();
            }
        } else {
            let (old_names, new_names) = (display_names(&old), display_names(&new));
            let gone: Vec<PathBuf> = old
                .iter()
                .enumerate()
                .filter(|(i, r)| match new.iter().position(|n| n == *r) {
                    None => true,
                    Some(j) => *i != 0 && old_names[*i] != new_names[j],
                })
                .map(|(_, r)| r.clone())
                .collect();
            self.drop_roots(&gone);
        }
        let mut loaded = Vec::new();
        for r in &new {
            loaded.extend(Self::load_root(&new, r).unwrap_or_default());
        }
        *self.roots.write().map_err(poisoned)? = new;
        {
            // Los servicios «aparcados» de otro workspace sobreviven a la recarga (si siguen vivos).
            let parked = self.parked.lock().map_err(poisoned)?.clone();
            let mut cfgs = self.configs.lock().map_err(poisoned)?;
            let keep: Vec<Loaded> = cfgs
                .iter()
                .filter(|l| parked.contains(&l.root) && !loaded.iter().any(|n| n.cfg.id == l.cfg.id))
                .cloned()
                .collect();
            *cfgs = loaded;
            cfgs.extend(keep);
        }
        self.purge_parked();
        self.emit_status();
        Ok(())
    }

    /// Variables de entorno por defecto del workspace activo.
    pub fn set_default_env(&self, env: HashMap<String, String>) {
        if let Ok(mut e) = self.default_env.write() {
            *e = env;
        }
    }

    /// Perfil Spring/AWS elegido (None o vacío = no inyectar). Solo afecta a arranques nuevos.
    pub fn set_profile_env(&self, spring: Option<String>, aws: Option<String>) {
        let mut env = HashMap::new();
        if let Some(s) = spring.filter(|s| !s.trim().is_empty()) {
            env.insert("SPRING_PROFILES_ACTIVE".to_string(), s.trim().to_string());
        }
        if let Some(a) = aws.filter(|s| !s.trim().is_empty()) {
            env.insert("AWS_PROFILE".to_string(), a.trim().to_string());
        }
        if let Ok(mut e) = self.profile_env.write() {
            *e = env;
        }
    }

    fn is_busy(&self, id: &str) -> bool {
        self.runtimes.lock().map(|rt| rt.get(id).is_some_and(|r| r.busy())).unwrap_or(false)
    }

    /// Olvida los servicios aparcados que ya no corren (y las raíces aparcadas sin servicios).
    fn purge_parked(&self) {
        let Ok(mut parked) = self.parked.lock() else { return };
        if parked.is_empty() {
            return;
        }
        let mut dead: Vec<String> = Vec::new();
        if let Ok(mut c) = self.configs.lock() {
            c.retain(|l| {
                let drop_it = parked.contains(&l.root) && !self.is_busy(&l.cfg.id);
                if drop_it {
                    dead.push(l.cfg.id.clone());
                }
                !drop_it
            });
        }
        if let Ok(mut e) = self.ephemeral.lock() {
            e.retain(|l| {
                let drop_it = parked.contains(&l.root) && !self.is_busy(&l.cfg.id);
                if drop_it {
                    dead.push(l.cfg.id.clone());
                }
                !drop_it
            });
        }
        for id in &dead {
            if let Ok(mut rt) = self.runtimes.lock() {
                rt.remove(id);
            }
            if let Ok(mut p) = self.port_open.lock() {
                p.remove(id);
            }
            if let Ok(mut l) = self.logs.lock() {
                l.clear(Some(id));
            }
        }
        let mut alive: Vec<PathBuf> = self.configs.lock().map(|c| c.iter().map(|l| l.root.clone()).collect()).unwrap_or_default();
        alive.extend(self.ephemeral.lock().map(|c| c.iter().map(|l| l.root.clone()).collect::<Vec<_>>()).unwrap_or_default());
        parked.retain(|r| alive.contains(r));
    }

    /// Cambio de workspace. `stop_running` = true: se para TODO con el limpiador anti-zombies
    /// (`stop_blocking` mata el árbol de procesos y su grupo) y se limpian estado y logs.
    /// false: los servicios en marcha de raíces que ya no están en `new` se aparcan y siguen vivos.
    pub fn switch_roots(&self, new: Vec<PathBuf>, stop_running: bool) -> AppResult<()> {
        if new.is_empty() {
            return Err(AppError::NoWorkspace);
        }
        if stop_running {
            self.stop_all_blocking();
            if let Ok(mut p) = self.parked.lock() {
                p.clear();
            }
            if let Ok(mut rt) = self.runtimes.lock() {
                rt.clear();
            }
            if let Ok(mut p) = self.port_open.lock() {
                p.clear();
            }
            if let Ok(mut l) = self.logs.lock() {
                l.clear(None);
            }
            if let Ok(mut e) = self.ephemeral.lock() {
                e.clear();
            }
            if let Ok(mut c) = self.configs.lock() {
                c.clear();
            }
            return self.set_roots(new);
        }
        // Aparcar: lo que corre y no pertenece al nuevo workspace.
        let old_parked: Vec<PathBuf> = self.parked.lock().map_err(poisoned)?.clone();
        let old_roots = self.roots.read().map_err(poisoned)?.clone();
        let mut parked_all = old_parked.clone();
        for (l, _) in self.all_loaded() {
            if (old_roots.contains(&l.root) || old_parked.contains(&l.root))
                && !new.contains(&l.root)
                && self.is_busy(&l.cfg.id)
                && !parked_all.contains(&l.root)
            {
                parked_all.push(l.root.clone());
            }
        }
        parked_all.retain(|p| !new.contains(p));
        // Lo de las raíces antiguas que no se aparca se descarta (nada corre ahí).
        let gone: Vec<PathBuf> = old_roots.iter().filter(|r| !new.contains(r) && !parked_all.contains(r)).cloned().collect();
        self.drop_roots(&gone);
        *self.parked.lock().map_err(poisoned)? = parked_all;
        // `set_roots` con otra primaria pararía todo: se fija antes la nueva primaria para que no ocurra.
        *self.roots.write().map_err(poisoned)? = vec![new[0].clone()];
        self.set_roots(new)
    }

    /// Para y olvida (runtimes, logs, puertos, efímeros) todo servicio de las raíces dadas.
    fn drop_roots(&self, gone: &[PathBuf]) {
        if gone.is_empty() {
            return;
        }
        let ids: Vec<String> = self
            .all_loaded()
            .into_iter()
            .filter(|(l, _)| gone.contains(&l.root))
            .map(|(l, _)| l.cfg.id)
            .collect();
        std::thread::scope(|s| {
            for id in &ids {
                s.spawn(move || {
                    let _ = self.stop_blocking(id);
                });
            }
        });
        for id in &ids {
            if let Ok(mut rt) = self.runtimes.lock() {
                rt.remove(id);
            }
            if let Ok(mut p) = self.port_open.lock() {
                p.remove(id);
            }
            if let Ok(mut l) = self.logs.lock() {
                l.clear(Some(id));
            }
        }
        if let Ok(mut e) = self.ephemeral.lock() {
            e.retain(|l| !gone.contains(&l.root));
        }
        if let Ok(mut c) = self.configs.lock() {
            c.retain(|l| !gone.contains(&l.root));
        }
    }

    /// Lee la configuración de una raíz del workspace y la deja activa (ids visibles).
    pub fn load_configs_for(&self, root: &Path) -> AppResult<Vec<ServiceConfig>> {
        let roots = self.check_root(root)?;
        let loaded = Self::load_root(&roots, root)?;
        let out = loaded.iter().map(|l| l.cfg.clone()).collect();
        {
            let mut cfgs = self.configs.lock().map_err(poisoned)?;
            cfgs.retain(|l| l.root != root);
            cfgs.extend(loaded);
        }
        self.emit_status();
        Ok(out)
    }

    /// Guarda en la raíz primaria (ver `save_configs_for`).
    #[cfg(test)]
    pub fn save_configs(&self, services: Vec<ServiceConfig>) -> AppResult<()> {
        let root = self.primary()?;
        self.save_configs_for(&root, services)
    }

    /// Guarda en disco la lista de UNA raíz, para los servicios eliminados y activa la nueva lista.
    /// Los ids pueden llegar crudos o visibles (`"<raíz>/<id>"`): se guardan siempre crudos.
    pub fn save_configs_for(&self, root: &Path, services: Vec<ServiceConfig>) -> AppResult<()> {
        let roots = self.check_root(root)?;
        let prefix = match roots.iter().position(|r| r == root) {
            Some(i) if i > 0 => Some(format!("{}/", display_names(&roots)[i])),
            _ => None,
        };
        let raw: Vec<ServiceConfig> = services
            .into_iter()
            .map(|mut c| {
                if let Some(rest) = prefix.as_deref().and_then(|p| c.id.strip_prefix(p)) {
                    c.id = rest.to_string();
                }
                c
            })
            .collect();
        config::save(root, &raw)?;
        let removed: Vec<String> = self
            .configs
            .lock()
            .map_err(poisoned)?
            .iter()
            .filter(|l| l.root == root && !raw.iter().any(|s| s.id == l.raw_id))
            .map(|l| l.cfg.id.clone())
            .collect();
        for id in &removed {
            let _ = self.stop_blocking(id);
            if let Ok(mut rt) = self.runtimes.lock() {
                rt.remove(id);
            }
            if let Ok(mut l) = self.logs.lock() {
                l.clear(Some(id));
            }
        }
        let new: Vec<Loaded> = raw
            .into_iter()
            .map(|mut c| {
                let raw_id = c.id.clone();
                c.id = visible_id(&roots, root, &raw_id);
                Loaded { root: root.to_path_buf(), raw_id, cfg: c }
            })
            .collect();
        {
            let mut cfgs = self.configs.lock().map_err(poisoned)?;
            cfgs.retain(|l| l.root != root);
            cfgs.extend(new);
        }
        self.emit_status();
        Ok(())
    }

    /// Servicios persistidos de todas las raíces (ids visibles).
    pub fn configs(&self) -> Vec<ServiceConfig> {
        self.configs.lock().map(|c| c.iter().map(|l| l.cfg.clone()).collect()).unwrap_or_default()
    }

    /// Persistidos + efímeros (estado, métricas y puertos cubren ambos).
    fn all_loaded(&self) -> Vec<(Loaded, bool)> {
        let mut out: Vec<(Loaded, bool)> =
            self.configs.lock().map(|c| c.iter().cloned().map(|l| (l, false)).collect()).unwrap_or_default();
        if let Ok(e) = self.ephemeral.lock() {
            out.extend(e.iter().cloned().map(|c| (c, true)));
        }
        out
    }

    /// Registra (o reemplaza por id visible) un servicio efímero de Run de la raíz.
    fn upsert_ephemeral(&self, root: &Path, cfg: ServiceConfig) -> AppResult<String> {
        let roots = self.check_root(root)?;
        let raw_id = cfg.id.clone();
        let mut cfg = cfg;
        cfg.id = visible_ephemeral_id(&roots, root, &raw_id);
        let id = cfg.id.clone();
        let loaded = Loaded { root: root.to_path_buf(), raw_id, cfg };
        if let Ok(mut e) = self.ephemeral.lock() {
            match e.iter_mut().find(|l| l.cfg.id == id) {
                Some(slot) => *slot = loaded,
                None => e.push(loaded),
            }
        }
        Ok(id)
    }

    /// Run en la raíz primaria (ver `run_ephemeral_in`).
    #[cfg(test)]
    pub fn run_ephemeral(self: &Arc<Self>, cfg: ServiceConfig) -> AppResult<String> {
        let root = self.primary()?;
        self.run_ephemeral_in(&root, cfg)
    }

    /// Upsert + (stop si corría) + start, con logs limpios y cabecera. Devuelve el id visible.
    /// Bloqueante: usar `run_blocking`.
    pub fn run_ephemeral_in(self: &Arc<Self>, root: &Path, cfg: ServiceConfig) -> AppResult<String> {
        let id = self.upsert_ephemeral(root, cfg)?;
        self.stop_blocking(&id)?;
        self.clear_logs(Some(&id));
        self.start(&id)?;
        Ok(id)
    }

    // ---------- suscripciones y bucles ----------

    pub fn subscribe(self: &Arc<Self>, log_sink: LogSink, status_sink: StatusSink) {
        if let Ok(mut s) = self.log_sink.lock() {
            *s = Some(log_sink);
        }
        if let Ok(mut s) = self.status_sink.lock() {
            *s = Some(status_sink);
        }
        self.start_loops();
        self.emit_status();
    }

    fn start_loops(self: &Arc<Self>) {
        if self.loops_started.swap(true, Ordering::SeqCst) {
            return;
        }
        // Hilo rápido: flusher de logs (50 ms) + detección de salidas (250 ms).
        let m = Arc::clone(self);
        std::thread::Builder::new()
            .name("services-fast".into())
            .spawn(move || {
                let mut tick = 0u64;
                while !m.shutting_down.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(50));
                    tick += 1;
                    m.flush_logs();
                    if tick % 5 == 0 {
                        m.check_exits();
                    }
                }
            })
            .ok();
        // Hilo de métricas (1 s).
        let m = Arc::clone(self);
        std::thread::Builder::new()
            .name("services-metrics".into())
            .spawn(move || {
                let mut sampler = Sampler::new();
                let mut tick = 0u64;
                while !m.shutting_down.load(Ordering::SeqCst) {
                    for _ in 0..10 {
                        if m.shutting_down.load(Ordering::SeqCst) {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    tick += 1;
                    // Sin servicios en marcha no hay CPU/RAM que medir: basta con sondear puertos cada
                    // IDLE_SAMPLE_EVERY s (antes: escaneo completo de procesos + N conexiones TCP cada segundo).
                    let active = m.has_running();
                    if !active && tick % IDLE_SAMPLE_EVERY != 0 {
                        continue;
                    }
                    m.sample_metrics(&mut sampler, active, tick % IDLE_SAMPLE_EVERY == 0);
                }
            })
            .ok();
    }

    fn flush_logs(&self) {
        let batch = {
            let Ok(mut l) = self.logs.lock() else { return };
            l.flush_stale();
            l.take_pending(LOG_BATCH)
        };
        let Ok(mut sink) = self.log_sink.lock() else { return };
        match sink.as_ref() {
            Some(f) => {
                if !batch.is_empty() && !f(batch) {
                    *sink = None;
                }
            }
            None => {
                // Sin suscriptor no se acumulan lotes pendientes.
                if let Ok(mut l) = self.logs.lock() {
                    l.drop_pending();
                }
            }
        }
    }

    fn has_running(&self) -> bool {
        self.runtimes
            .lock()
            .map(|rt| rt.values().any(|r| r.state == ServiceState::Running && r.pid.is_some()))
            .unwrap_or(false)
    }

    /// `active`: hay servicios Running (se mide CPU/RAM). `probe_all`: además se sondean los puertos de los
    /// servicios parados (detecta procesos externos); el resto de ticks solo se sondean los Running.
    fn sample_metrics(&self, sampler: &mut Sampler, active: bool, probe_all: bool) {
        let targets: Vec<(String, u32)> = match self.runtimes.lock() {
            Ok(rt) => rt
                .iter()
                .filter(|(_, r)| r.state == ServiceState::Running)
                .filter_map(|(id, r)| r.pid.map(|p| (id.clone(), p)))
                .collect(),
            Err(_) => return,
        };
        if active && !targets.is_empty() {
            sampler.refresh();
            let usage: Vec<(String, (f32, f64))> = targets
                .iter()
                .map(|(id, pid)| (id.clone(), sampler.tree_usage(*pid)))
                .collect();
            if let Ok(mut rt) = self.runtimes.lock() {
                for (id, (cpu, mem)) in usage {
                    if let Some(r) = rt.get_mut(&id) {
                        r.cpu = cpu;
                        r.memory_mb = mem;
                    }
                }
            }
        }
        let running: std::collections::HashSet<&str> = targets.iter().map(|(id, _)| id.as_str()).collect();
        let ports: Vec<(String, u16)> = self
            .all_loaded()
            .iter()
            .filter(|(l, _)| probe_all || running.contains(l.cfg.id.as_str()))
            .filter_map(|(l, _)| self.effective_port(&l.cfg).map(|p| (l.cfg.id.clone(), p)))
            .collect();
        // Sondeo en paralelo (acotado): un puerto cerrado en Windows puede tardar hasta 2x150 ms y en serie
        // con muchos microservicios eran segundos de hilo ocupado por ciclo.
        let mut open: HashMap<String, bool> = HashMap::new();
        for chunk in ports.chunks(PORT_PROBE_PARALLEL) {
            let res: Vec<(String, bool)> = std::thread::scope(|s| {
                let hs: Vec<_> = chunk
                    .iter()
                    .map(|(id, p)| {
                        let (id, p) = (id.clone(), *p);
                        s.spawn(move || (id, is_port_open(p)))
                    })
                    .collect();
                hs.into_iter().filter_map(|h| h.join().ok()).collect()
            });
            open.extend(res);
        }
        let changed = match self.port_open.lock() {
            Ok(mut po) => {
                let before = po.clone();
                if probe_all {
                    *po = open;
                } else {
                    po.extend(open);
                }
                *po != before
            }
            Err(_) => false,
        };
        // Con servicios en marcha el estado lleva CPU/RAM y se emite cada ciclo; en reposo solo si cambió.
        if active || changed {
            self.emit_status();
        }
    }

    /// Puerto configurado o, si no hay, el anunciado en los logs.
    fn effective_port(&self, cfg: &ServiceConfig) -> Option<u16> {
        cfg.port.or_else(|| self.logs.lock().ok().and_then(|l| l.detected_port(&cfg.id)))
    }

    fn check_exits(&self) {
        let mut changed = false;
        if let Ok(mut rt) = self.runtimes.lock() {
            for (id, r) in rt.iter_mut() {
                if r.child.is_some() && self.reap_locked(id, r) {
                    changed = true;
                }
            }
        }
        if changed {
            self.emit_status();
        }
    }

    /// Si el proceso ya terminó, cierra el runtime. Idempotente. Requiere el lock de `runtimes`.
    fn reap_locked(&self, id: &str, r: &mut Runtime) -> bool {
        let Some(child) = r.child.as_mut() else { return false };
        let code = match child.try_wait() {
            Ok(None) => return false,
            Ok(Some(status)) => status.exit_code() as i32,
            Err(_) => -1,
        };
        let pid = r.pid;
        r.child = None;
        // Cerrar el PTY es lo que da EOF al lector (ConPTY), pero cerrarlo al instante puede descartar la
        // salida que el proceso escribió justo antes de morir (un arranque que falla enseguida): se retrasa
        // un instante en un hilo aparte para que el lector drene stdout+stderr completos.
        if let Some(master) = r.master.take() {
            std::thread::spawn(move || {
                std::thread::sleep(MASTER_DRAIN_GRACE);
                drop(master);
            });
        }
        r.exit_code = Some(code);
        r.state = if r.user_stopped || code == 0 { ServiceState::Stopped } else { ServiceState::Error };
        r.message = if r.state == ServiceState::Error {
            let up = r.started_at.map(|t| now_ms().saturating_sub(t) / 1000);
            Some(match up {
                Some(s) if s < 60 => format!("terminó con código {code} a los {s} s de arrancar (mira Logs)"),
                _ => format!("terminó con código {code}"),
            })
        } else {
            None
        };
        r.cpu = 0.0;
        r.memory_mb = 0.0;
        if !r.user_stopped {
            // Salida natural: que no queden nietos vivos reteniendo puertos.
            if let Some(p) = pid {
                kill_group_best_effort(p);
            }
        }
        let _ = id;
        true
    }

    // ---------- estado ----------

    pub fn statuses(&self) -> Vec<ServiceStatus> {
        let configs = self.all_loaded();
        let ports = self.port_open.lock().map(|p| p.clone()).unwrap_or_default();
        let detected: HashMap<String, u16> = self.logs.lock().map(|l| l.detected_ports_snapshot()).unwrap_or_default();
        let rt = match self.runtimes.lock() {
            Ok(r) => r,
            Err(_) => return Vec::new(),
        };
        configs
            .iter()
            .map(|(l, ephemeral)| {
                let c = &l.cfg;
                let root = l.root.to_string_lossy().into_owned();
                let eff_port = c.port.or_else(|| detected.get(&c.id).copied());
                let port_open = eff_port.is_some() && ports.get(&c.id).copied().unwrap_or(false);
                match rt.get(&c.id) {
                    Some(r) => ServiceStatus {
                        id: c.id.clone(),
                        name: c.name.clone(),
                        root: root.clone(),
                        ephemeral: *ephemeral,
                        state: r.state,
                        pid: r.pid.filter(|_| r.child.is_some()),
                        exit_code: r.exit_code,
                        cpu: r.cpu,
                        memory_mb: r.memory_mb,
                        port_open,
                        port: eff_port,
                        started_at: r.started_at,
                        message: r.message.clone(),
                    },
                    None => ServiceStatus {
                        id: c.id.clone(),
                        name: c.name.clone(),
                        root: root.clone(),
                        ephemeral: *ephemeral,
                        state: ServiceState::Stopped,
                        pid: None,
                        exit_code: None,
                        cpu: 0.0,
                        memory_mb: 0.0,
                        port_open,
                        port: eff_port,
                        started_at: None,
                        message: None,
                    },
                }
            })
            .collect()
    }

    /// Envía el estado actual de todos los servicios (NO llamar con `runtimes` bloqueado).
    pub fn emit_status(&self) {
        let st = self.statuses();
        let Ok(mut sink) = self.status_sink.lock() else { return };
        if let Some(f) = sink.as_ref() {
            if !f(st) {
                *sink = None;
            }
        }
    }

    pub fn logs(&self, id: Option<&str>, limit: usize) -> Vec<LogLine> {
        self.logs.lock().map(|l| l.backlog(id, limit)).unwrap_or_default()
    }

    pub fn clear_logs(&self, id: Option<&str>) {
        if let Ok(mut l) = self.logs.lock() {
            l.clear(id);
        }
    }

    fn push_log(&self, id: &str, text: String) {
        if let Ok(mut l) = self.logs.lock() {
            l.push_line(id, text);
        }
    }

    // ---------- start / stop ----------

    fn config_of(&self, id: &str) -> AppResult<Loaded> {
        self.all_loaded()
            .into_iter()
            .map(|(l, _)| l)
            .find(|l| l.cfg.id == id)
            .ok_or_else(|| AppError::NotFound(format!("servicio {id}")))
    }

    pub fn start(self: &Arc<Self>, id: &str) -> AppResult<()> {
        let Loaded { root, cfg, .. } = self.config_of(id)?;
        let run_id = self.next_run.fetch_add(1, Ordering::SeqCst);
        {
            let mut rt = self.runtimes.lock().map_err(poisoned)?;
            if let Some(r) = rt.get(id) {
                match r.state {
                    ServiceState::Starting | ServiceState::Running => return Ok(()),
                    ServiceState::Stopping => {
                        return Err(AppError::Service(format!("'{}' se está deteniendo", cfg.name)))
                    }
                    _ => {}
                }
            }
            rt.insert(
                id.to_string(),
                Runtime {
                    run_id,
                    state: ServiceState::Starting,
                    pid: None,
                    child: None,
                    master: None,
                    started_at: None,
                    exit_code: None,
                    user_stopped: false,
                    message: None,
                    cpu: 0.0,
                    memory_mb: 0.0,
                    preparing: false,
                },
            );
        }
        self.emit_status();
        match self.spawn_process(&cfg, &root, run_id) {
            Ok(()) => {
                self.emit_status();
                Ok(())
            }
            Err(e) => {
                if let Ok(mut rt) = self.runtimes.lock() {
                    if let Some(r) = rt.get_mut(id) {
                        if r.run_id == run_id {
                            r.state = ServiceState::Error;
                            r.message = Some(e.to_string());
                        }
                    }
                }
                self.push_log(id, format!("[CaesarCode] no se pudo arrancar: {e}"));
                self.emit_status();
                Err(e)
            }
        }
    }

    /// Variables que CaesarCode añade al entorno heredado. Precedencia (menor a mayor):
    /// default_env del workspace < env_file < env del servicio/Run < perfil del selector.
    /// Devuelve también los avisos del `.env` (líneas ignoradas, fichero ilegible).
    pub(crate) fn compose_env(&self, cfg: &ServiceConfig, cwd: &Path) -> (HashMap<String, String>, Vec<String>) {
        let mut env: HashMap<String, String> = HashMap::new();
        let mut warns = Vec::new();
        if let Ok(def) = self.default_env.read() {
            env.extend(def.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        if let Some(ef) = cfg.env_file.as_deref().filter(|s| !s.trim().is_empty()) {
            let (vars, w) = super::envfile::parse_env_file(&cwd.join(ef));
            env.extend(vars);
            warns.extend(w);
        }
        env.extend(cfg.env.iter().map(|(k, v)| (k.clone(), v.clone())));
        if let Ok(pe) = self.profile_env.read() {
            env.extend(pe.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        // Sin JAVA_HOME explícito, un servicio Java usa el JDK que pide su pom/gradle (p. ej. Java 8 con Lombok
        // antiguo revienta con el JDK 23 del sistema). Lo que el usuario fije a mano siempre gana.
        let first = cfg.command.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
        let first = first.rsplit(['\\', '/']).next().unwrap_or("").to_string();
        let is_java = matches!(cfg.kind, super::ServiceKind::Maven | super::ServiceKind::Gradle | super::ServiceKind::Java)
            || matches!(first.as_str(), "mvn" | "mvnw" | "mvnw.cmd" | "mvn.cmd" | "gradle" | "gradlew" | "gradlew.bat" | "gradle.bat");
        if is_java && !env.get("JAVA_HOME").is_some_and(|v| !v.trim().is_empty()) {
            if let Some((home, major)) = super::jdk_auto::auto_java_home(cwd, &crate::run::java::find_jdks()) {
                warns.push(format!("JDK automático: Java {major} (el proyecto lo pide) → {home}"));
                env.insert("JAVA_HOME".into(), home);
            }
        }
        (env, warns)
    }

    /// Entorno efectivo de un servicio para tareas previas al arranque (p. ej. Maven).
    pub(crate) fn env_for(&self, cfg: &ServiceConfig, root: &Path) -> (HashMap<String, String>, Vec<String>) {
        let cwd = if cfg.cwd.trim().is_empty() { root.to_path_buf() } else { root.join(&cfg.cwd) };
        self.compose_env(cfg, &cwd)
    }

    /// Comando exacto, cwd, variables relevantes (enmascaradas) y comprobación del perfil AWS.
    fn push_banner(&self, cfg: &ServiceConfig, cwd: &Path, env: &HashMap<String, String>) {
        self.push_log(&cfg.id, format!("[CaesarCode] $ {}", cfg.command));
        self.push_log(&cfg.id, format!("[CaesarCode] cwd: {}", cwd.display()));
        let sys = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        for l in super::hints::env_summary(env, &sys) {
            self.push_log(&cfg.id, l);
        }
        let profile = env.get("AWS_PROFILE").cloned().or_else(|| sys("AWS_PROFILE"));
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
        if let (Some(p), Some(h)) = (profile, home) {
            if super::hints::aws_profile_exists(&p, &h) == Some(false) {
                self.push_log(
                    &cfg.id,
                    format!("[CaesarCode] aviso: el perfil AWS «{p}» no aparece en ~/.aws/credentials ni en ~/.aws/config; el SDK fallará con «Unable to load credentials»."),
                );
            }
        }
    }

    /// Como `run_ephemeral_in`, pero la preparación lenta (Maven/Gradle resolviendo el classpath…) va DENTRO
    /// del servicio: aparece al instante como «Starting», su salida llega línea a línea a Logs, se puede
    /// cancelar con Stop y, si falla, queda en Error con el motivo. Devuelve el id visible sin esperar.
    /// `prep` recibe (entorno efectivo, log, cancelado?) y devuelve el servicio definitivo a lanzar.
    pub fn run_ephemeral_staged<F>(self: &Arc<Self>, root: &Path, cfg: ServiceConfig, prep: F) -> AppResult<String>
    where
        F: FnOnce(&HashMap<String, String>, &mut dyn FnMut(&str), &dyn Fn() -> bool) -> AppResult<ServiceConfig> + Send + 'static,
    {
        let id = self.upsert_ephemeral(root, cfg.clone())?;
        self.stop_blocking(&id)?;
        self.clear_logs(Some(&id));
        let run_id = self.next_run.fetch_add(1, Ordering::SeqCst);
        {
            let mut rt = self.runtimes.lock().map_err(poisoned)?;
            rt.insert(
                id.clone(),
                Runtime {
                    run_id,
                    state: ServiceState::Starting,
                    pid: None,
                    child: None,
                    master: None,
                    started_at: None,
                    exit_code: None,
                    user_stopped: false,
                    message: Some("preparando (compilando y resolviendo dependencias)…".into()),
                    cpu: 0.0,
                    memory_mb: 0.0,
                    preparing: true,
                },
            );
        }
        self.push_log(&id, format!("[CaesarCode] preparando «{}»: compilar y resolver el classpath (la salida de Maven/Gradle sale aquí)…", cfg.name));
        self.emit_status();

        let m = Arc::clone(self);
        let root = root.to_path_buf();
        let vis = id.clone();
        let spawned = std::thread::Builder::new().name(format!("svc-prep-{id}")).spawn(move || {
            let mut shown_cfg = cfg.clone();
            shown_cfg.id = vis.clone();
            let (env, warns) = m.env_for(&shown_cfg, &root);
            for w in warns {
                m.push_log(&vis, format!("[CaesarCode] {w}"));
            }
            let cancelled = || m.runtimes.lock().ok().and_then(|rt| rt.get(&vis).map(|r| r.run_id != run_id || r.user_stopped)).unwrap_or(true);
            let mut log = |l: &str| m.push_log(&vis, l.to_string());
            let res = prep(&env, &mut log, &cancelled);
            if cancelled() {
                m.push_log(&vis, "[CaesarCode] preparación cancelada".to_string());
                m.finish_prep(&vis, run_id, None);
                return;
            }
            match res {
                Err(e) => {
                    m.push_log(&vis, format!("[CaesarCode] no se pudo preparar el arranque: {e}"));
                    m.finish_prep(&vis, run_id, Some(e.to_string()));
                }
                Ok(mut fin) => {
                    // Quita el runtime «preparando» (start() ignora los que están en Starting) y lanza de verdad.
                    m.finish_prep(&vis, run_id, None);
                    fin.id = cfg.id.clone();
                    match m.upsert_ephemeral(&root, fin) {
                        Ok(_) => {
                            let _ = m.start(&vis); // si falla, start() ya deja Error + log
                        }
                        Err(e) => m.push_log(&vis, format!("[CaesarCode] no se pudo arrancar: {e}")),
                    }
                }
            }
        });
        if let Err(e) = spawned {
            self.finish_prep(&id, run_id, Some(format!("no pude crear el hilo de preparación: {e}")));
        }
        Ok(id)
    }

    /// Cierra la fase de preparación: con `error` el servicio queda en Error; sin él se elimina el runtime
    /// provisional (o queda Stopped si se canceló).
    fn finish_prep(&self, id: &str, run_id: u64, error: Option<String>) {
        if let Ok(mut rt) = self.runtimes.lock() {
            if rt.get(id).is_some_and(|r| r.run_id == run_id && r.preparing) {
                match error {
                    Some(msg) => {
                        if let Some(r) = rt.get_mut(id) {
                            r.preparing = false;
                            r.state = ServiceState::Error;
                            r.message = Some(msg.lines().next().unwrap_or("").to_string());
                        }
                    }
                    None => {
                        let stopped = rt.get(id).is_some_and(|r| r.user_stopped);
                        if stopped {
                            if let Some(r) = rt.get_mut(id) {
                                r.preparing = false;
                                r.state = ServiceState::Stopped;
                                r.message = None;
                            }
                        } else {
                            rt.remove(id);
                        }
                    }
                }
            }
        }
        self.emit_status();
    }

    fn spawn_process(self: &Arc<Self>, cfg: &ServiceConfig, root: &Path, run_id: u64) -> AppResult<()> {
        let cwd = if cfg.cwd.trim().is_empty() {
            root.to_path_buf()
        } else {
            ensure_in_workspace(root, &root.join(&cfg.cwd))?
        };
        if !cwd.is_dir() {
            return Err(AppError::NotFound(format!("cwd {}", cwd.display())));
        }
        let pair = native_pty_system()
            .openpty(PtySize { rows: 40, cols: 200, pixel_width: 0, pixel_height: 0 })
            .map_err(|e| AppError::Pty(e.to_string()))?;

        #[cfg(unix)]
        let mut cmd = {
            let mut c = CommandBuilder::new("/bin/sh");
            c.args(["-c", cfg.command.as_str()]);
            c
        };
        #[cfg(windows)]
        let mut cmd = {
            let mut c = CommandBuilder::new("cmd.exe");
            // Con comillas en el comando (`"C:\..\python.exe" "C:\..\script.py"`) no vale `cmd /C <comando>`:
            // Rust escapa las comillas internas con `\"` y cmd no lo entiende («no se reconoce como un comando»).
            // En ese caso el comando va en un .cmd temporal, tal cual lo escribiría el usuario en una consola.
            match write_batch_for(&cfg.command) {
                Some(script) => c.args(["/C", script.to_string_lossy().as_ref()]),
                None => c.args(["/C", cfg.command.as_str()]),
            };
            c
        };
        cmd.cwd(&cwd);
        // CommandBuilder ya hereda el entorno del proceso (PATH corregido incluido); encima va lo de CaesarCode.
        let (env, warns) = self.compose_env(cfg, &cwd);
        for w in warns {
            self.push_log(&cfg.id, format!("[CaesarCode] {w}"));
        }
        self.push_banner(cfg, &cwd, &env);
        // Python en Windows usa cp1252 si la salida no es una consola y revienta con emojis/acentos:
        // UTF-8 por defecto (lo que hace PyCharm); lo que defina el usuario en su config gana.
        cmd.env("PYTHONUTF8", "1");
        cmd.env("PYTHONIOENCODING", "utf-8");
        // Con esta variable heredada (la ponen algunos lanzadores y herramientas) cmd.exe deja de buscar en la
        // carpeta actual y `mvnw.cmd spring-boot:run` falla con «no se reconoce como un comando». Los servicios
        // se ejecutan siempre desde la carpeta del proyecto, que es justo donde viven mvnw/gradlew/scripts.
        #[cfg(windows)]
        cmd.env_remove("NoDefaultCurrentDirectoryInExePath");
        for (k, v) in &env {
            cmd.env(k, v);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("FORCE_COLOR", "1");
        cmd.env("PYTHONUNBUFFERED", "1");

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| AppError::Pty(e.to_string()))?;
        // Imprescindible: sin esto el lector nunca recibe EOF.
        drop(pair.slave);
        let pid = child.process_id();
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| AppError::Pty(e.to_string()))?;
        // ConPTY (portable-pty lo abre con INHERIT_CURSOR) pregunta la posición del cursor (ESC[6n) al arrancar y
        // NO deja correr al proceso hasta que alguien contesta: sin respuesta el servicio se queda colgado sin
        // salida ni errores. Quien lee el PTY tiene que contestar siempre (como hace xterm.js en el terminal).
        let mut writer = pair.master.take_writer().ok();

        {
            let mut rt = self.runtimes.lock().map_err(poisoned)?;
            match rt.get_mut(&cfg.id) {
                Some(r) if r.run_id == run_id => {
                    r.state = ServiceState::Running;
                    r.pid = pid;
                    r.child = Some(child);
                    r.master = Some(pair.master);
                    r.started_at = Some(now_ms());
                    r.message = None;
                }
                _ => {
                    // El runtime fue sustituido/eliminado mientras arrancábamos.
                    drop(rt);
                    if let Some(p) = pid {
                        kill_tree(p, Duration::from_millis(500), true);
                    }
                    return Err(AppError::Service("arranque cancelado".into()));
                }
            }
        }

        let m = Arc::clone(self);
        let id = cfg.id.clone();
        std::thread::Builder::new()
            .name(format!("svc-reader-{id}"))
            .spawn(move || {
                let mut buf = [0u8; 16 * 1024];
                let mut carry: Vec<u8> = Vec::new();
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let asks = count_cursor_queries(&mut carry, &buf[..n]);
                            if asks > 0 {
                                if let Some(w) = writer.as_mut() {
                                    for _ in 0..asks {
                                        if w.write_all(CURSOR_REPORT).is_err() {
                                            break;
                                        }
                                    }
                                    let _ = w.flush();
                                }
                            }
                            if let Ok(mut l) = m.logs.lock() {
                                l.feed(&id, &buf[..n]);
                            }
                        }
                    }
                }
                if let Ok(mut l) = m.logs.lock() {
                    l.finish(&id);
                }
                // Espera a que el bucle de salidas cierre el runtime para ordenar el mensaje final.
                let deadline = Instant::now() + Duration::from_secs(3);
                while Instant::now() < deadline {
                    let code = m.runtimes.lock().ok().and_then(|rt| {
                        rt.get(&id)
                            .filter(|r| r.run_id == run_id && !r.busy())
                            .map(|r| r.exit_code)
                    });
                    if let Some(code) = code {
                        let text = match code {
                            Some(c) => format!("[CaesarCode] proceso terminado con código {c}"),
                            None => "[CaesarCode] proceso terminado".to_string(),
                        };
                        m.push_log(&id, text);
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
            })
            .map_err(|e| AppError::Service(e.to_string()))?;
        Ok(())
    }

    /// Detiene un servicio y mata todo su árbol. Bloqueante (hasta ~6 s).
    pub fn stop_blocking(&self, id: &str) -> AppResult<()> {
        let pid = {
            let mut rt = self.runtimes.lock().map_err(poisoned)?;
            let mut notify = false;
            let Some(r) = rt.get_mut(id) else { return Ok(()) };
            if r.child.is_none() {
                if r.state == ServiceState::Starting {
                    // Arranque en curso sin proceso todavía: se marca para que spawn lo cancele.
                    r.user_stopped = true;
                    if r.preparing {
                        r.state = ServiceState::Stopped;
                        r.message = None;
                        notify = true;
                    }
                }
                if notify {
                    drop(rt);
                    self.emit_status();
                }
                return Ok(());
            }
            r.user_stopped = true;
            r.state = ServiceState::Stopping;
            r.pid
        };
        self.emit_status();
        if let Some(pid) = pid {
            kill_tree(pid, KILL_GRACE, true);
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        let hard = Instant::now() + Duration::from_secs(4);
        loop {
            {
                let mut rt = self.runtimes.lock().map_err(poisoned)?;
                let Some(r) = rt.get_mut(id) else { break };
                if r.child.is_none() || self.reap_locked(id, r) {
                    r.state = ServiceState::Stopped;
                    break;
                }
                let now = Instant::now();
                if now >= deadline {
                    if let Some(c) = r.child.as_mut() {
                        let _ = c.kill();
                    }
                }
                if now >= hard {
                    r.child = None;
                    r.master = None;
                    r.state = ServiceState::Stopped;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        self.emit_status();
        Ok(())
    }

    pub fn restart(self: &Arc<Self>, id: &str) -> AppResult<()> {
        self.stop_blocking(id)?;
        self.start(id)
    }

    fn for_all_parallel(self: &Arc<Self>, ids: Vec<String>, f: impl Fn(&Arc<Self>, &str) -> AppResult<()> + Sync) -> AppResult<()> {
        let results: Vec<AppResult<()>> = std::thread::scope(|s| {
            let handles: Vec<_> = ids
                .iter()
                .map(|id| {
                    let f = &f;
                    s.spawn(move || f(self, id))
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|_| Err(AppError::Service("hilo abortado".into()))))
                .collect()
        });
        results.into_iter().collect()
    }

    pub fn start_all(self: &Arc<Self>) -> AppResult<()> {
        let ids: Vec<String> = self.configs().into_iter().map(|c| c.id).collect();
        self.for_all_parallel(ids, |m, id| m.start(id))
    }

    pub fn stop_all(self: &Arc<Self>) -> AppResult<()> {
        let ids = self.active_ids();
        self.for_all_parallel(ids, |m, id| m.stop_blocking(id))
    }

    fn active_ids(&self) -> Vec<String> {
        self.runtimes
            .lock()
            .map(|rt| rt.iter().filter(|(_, r)| r.child.is_some()).map(|(id, _)| id.clone()).collect())
            .unwrap_or_default()
    }

    /// Para todos los servicios en paralelo (shutdown y cambio de workspace).
    pub fn stop_all_blocking(&self) {
        let ids = self.active_ids();
        std::thread::scope(|s| {
            for id in &ids {
                s.spawn(move || {
                    let _ = self.stop_blocking(id);
                });
            }
        });
    }

    /// Apagado de la app: mata servicios y detiene los bucles.
    pub fn shutdown(&self) {
        self.shutting_down.store(true, Ordering::SeqCst);
        self.stop_all_blocking();
    }
}

impl Default for ServiceManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod cursor_tests {
    use super::count_cursor_queries;

    #[test]
    fn detects_cursor_queries_even_when_split_between_reads() {
        let mut carry = Vec::new();
        assert_eq!(count_cursor_queries(&mut carry, b"hola"), 0);
        assert_eq!(count_cursor_queries(&mut carry, b"\x1b[6n"), 1);
        assert_eq!(count_cursor_queries(&mut carry, b"\x1b["), 0);
        assert_eq!(count_cursor_queries(&mut carry, b"6n resto"), 1);
        assert_eq!(count_cursor_queries(&mut carry, b"\x1b[6n\x1b[6n"), 2);
        assert_eq!(count_cursor_queries(&mut carry, b"\x1b[1;1H sin consulta"), 0);
    }

    /// Lanza `cmd /C echo` en un ConPTY como `spawn_process` y dice si llegó la salida en 8 s.
    #[cfg(windows)]
    fn conpty_echo_arrives(answer_cursor_queries: bool) -> bool {
        conpty_contains(&["/C", "echo conpty-ok"], "conpty-ok", answer_cursor_queries)
    }

    #[cfg(windows)]
    fn conpty_contains(args: &[&str], needle: &str, answer_cursor_queries: bool) -> bool {
        use portable_pty::{native_pty_system, CommandBuilder, PtySize};
        use std::io::{Read, Write};
        use std::sync::mpsc;
        use std::time::Duration;
        let pair = native_pty_system()
            .openpty(PtySize { rows: 40, cols: 200, pixel_width: 0, pixel_height: 0 })
            .unwrap();
        let mut cmd = CommandBuilder::new("cmd.exe");
        cmd.args(args);
        let needle = needle.to_string();
        let mut child = pair.slave.spawn_command(cmd).unwrap();
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().unwrap();
        let mut writer = pair.master.take_writer().unwrap();
        let (tx, rx) = mpsc::channel::<bool>();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            let mut carry = Vec::new();
            let mut all = Vec::new();
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if answer_cursor_queries {
                            for _ in 0..count_cursor_queries(&mut carry, &buf[..n]) {
                                let _ = writer.write_all(b"\x1b[1;1R");
                                let _ = writer.flush();
                            }
                        }
                        all.extend_from_slice(&buf[..n]);
                        if String::from_utf8_lossy(&all).contains(needle.as_str()) {
                            let _ = tx.send(true);
                            return;
                        }
                    }
                }
            }
        });
        let ok = rx.recv_timeout(Duration::from_secs(8)).unwrap_or(false);
        let _ = child.kill();
        ok
    }

    /// El caso de «Current File»: `"<python.exe>" "<script>"` con las dos rutas entre comillas. Con
    /// `cmd /C <comando>` directo cmd decía «no se reconoce»; por el .cmd temporal se ejecuta.
    #[cfg(windows)]
    #[test]
    fn quoted_command_runs_through_temp_batch() {
        let cmdexe = r"C:\Windows\System32\cmd.exe";
        let command = format!("\"{cmdexe}\" /c \"echo quoted-ok\"");
        let script = super::write_batch_for(&command).expect("lleva comillas: debe usar .cmd");
        let ok = conpty_contains(&["/C", script.to_string_lossy().as_ref()], "quoted-ok", true);
        let _ = std::fs::remove_file(&script);
        assert!(ok, "el comando con comillas no se ejecutó");
        // Sin comillas se sigue usando `cmd /C` directo.
        assert!(super::write_batch_for("echo hola").is_none());
        assert!(super::batch_body("a \"b\"").contains("exit /b %errorlevel%"));
    }

    #[cfg(windows)]
    #[test]
    fn conpty_child_runs_when_cursor_queries_are_answered() {
        assert!(conpty_echo_arrives(true));
    }

    /// Diagnóstico (no es un test de regresión): sin contestar al cursor, ¿se cuelga el hijo en este Windows?
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn diag_conpty_child_without_answering_cursor() {
        println!("SIN RESPONDER AL CURSOR, LLEGA LA SALIDA: {}", conpty_echo_arrives(false));
    }

    /// Diagnóstico manual: arranca un microservicio Spring real por ConPTY como lo hace Services (`mvnw.cmd
    /// spring-boot:run`), espera a «Started … in N seconds» o a que muera, imprime el final de la salida y mata
    /// todo el árbol. No llama a ningún endpoint. Uso: `CC_DIAG_SPRING_DIR=<carpeta> cargo test --lib diag_start_spring
    /// -- --ignored --nocapture`.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn diag_start_spring_service() {
        use portable_pty::{native_pty_system, CommandBuilder, PtySize};
        use std::io::{Read, Write};
        use std::sync::{Arc, Mutex};
        use std::time::{Duration, Instant};
        let Ok(dir) = std::env::var("CC_DIAG_SPRING_DIR") else { return };
        let pair = native_pty_system()
            .openpty(PtySize { rows: 40, cols: 200, pixel_width: 0, pixel_height: 0 })
            .unwrap();
        let mut cmd = CommandBuilder::new("cmd.exe");
        cmd.args(["/C", "mvnw.cmd spring-boot:run"]);
        cmd.cwd(&dir);
        cmd.env_remove("NoDefaultCurrentDirectoryInExePath");
        println!("JAVA_HOME usado: {:?}", std::env::var("JAVA_HOME"));
        for (k, v) in [("AWS_PROFILE", "GPSDEV"), ("SPRING_PROFILES_ACTIVE", "COREDEV"), ("TERM", "xterm-256color")] {
            cmd.env(k, v);
        }
        let mut child = pair.slave.spawn_command(cmd).unwrap();
        let pid = child.process_id();
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().unwrap();
        let mut writer = pair.master.take_writer().unwrap();
        let out = Arc::new(Mutex::new(Vec::<u8>::new()));
        let out2 = Arc::clone(&out);
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            let mut carry = Vec::new();
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        for _ in 0..count_cursor_queries(&mut carry, &buf[..n]) {
                            let _ = writer.write_all(b"\x1b[1;1R");
                            let _ = writer.flush();
                        }
                        out2.lock().unwrap().extend_from_slice(&buf[..n]);
                    }
                }
            }
        });
        let deadline = Instant::now() + Duration::from_secs(420);
        let mut verdict = "TIMEOUT sin arrancar";
        while Instant::now() < deadline {
            let text = String::from_utf8_lossy(&out.lock().unwrap()).to_string();
            if text.contains("Started ") && text.contains(" seconds") {
                verdict = "ARRANCO (Started … seconds)";
                break;
            }
            if let Ok(Some(st)) = child.try_wait() {
                verdict = if st.exit_code() == 0 { "TERMINO con codigo 0" } else { "TERMINO con error" };
                break;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        if let Some(p) = pid {
            let _ = std::process::Command::new("taskkill").args(["/PID", &p.to_string(), "/T", "/F"]).output();
        }
        let _ = child.kill();
        let text = String::from_utf8_lossy(&out.lock().unwrap()).to_string();
        let plain: String = text.chars().filter(|c| *c != '\u{1b}').collect();
        let tail: Vec<&str> = plain.lines().rev().take(30).collect();
        println!("VEREDICTO: {verdict}");
        for l in tail.iter().rev() {
            println!("| {l}");
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::services::process_tree::{is_alive, snapshot_system, tree_pids};
    use crate::services::{LogLevel, ServiceKind};
    use std::collections::HashMap;

    fn svc(id: &str, command: &str, port: Option<u16>) -> ServiceConfig {
        ServiceConfig {
            id: id.into(),
            name: id.into(),
            command: command.into(),
            cwd: String::new(),
            env: HashMap::new(),
            env_file: None,
            port,
            kind: ServiceKind::Custom,
            tech: None,
            framework: None,
        }
    }

    fn setup(services: Vec<ServiceConfig>) -> (Arc<ServiceManager>, PathBuf, Arc<Mutex<Vec<LogLine>>>) {
        let dir = std::env::temp_dir().join(format!(
            "cc-svc-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = std::fs::canonicalize(&dir).unwrap();
        config::save(&dir, &services).unwrap();
        let m = Arc::new(ServiceManager::new());
        m.set_workspace(dir.clone()).unwrap();
        let sink: Arc<Mutex<Vec<LogLine>>> = Arc::new(Mutex::new(Vec::new()));
        let s2 = Arc::clone(&sink);
        m.subscribe(
            Box::new(move |b| {
                s2.lock().unwrap().extend(b);
                true
            }),
            Box::new(|_| true),
        );
        (m, dir, sink)
    }

    fn state_of(m: &ServiceManager, id: &str) -> ServiceStatus {
        m.statuses().into_iter().find(|s| s.id == id).unwrap()
    }

    fn wait_for(mut f: impl FnMut() -> bool, ms: u64) -> bool {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            if f() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        f()
    }

    #[test]
    fn start_logs_exit_codes_and_errors() {
        let (m, dir, sink) = setup(vec![
            svc("ok", "echo hello; echo 'ERROR boom'; echo 'warn x'", None),
            svc("bad", "exit 3", None),
        ]);
        m.start("ok").unwrap();
        m.start("bad").unwrap();
        assert!(wait_for(|| state_of(&m, "ok").state == ServiceState::Stopped, 4000));
        assert!(wait_for(|| state_of(&m, "bad").state == ServiceState::Error, 4000));
        assert_eq!(state_of(&m, "bad").exit_code, Some(3));
        assert_eq!(state_of(&m, "ok").exit_code, Some(0));
        assert!(wait_for(
            || sink.lock().unwrap().iter().any(|l| l.text.contains("terminado con código 3")),
            3000
        ));
        let got = sink.lock().unwrap().clone();
        let find = |t: &str| got.iter().find(|l| l.text == t).unwrap_or_else(|| panic!("falta {t}: {got:?}")).clone();
        assert_eq!(find("hello").level, LogLevel::Info);
        assert_eq!(find("ERROR boom").level, LogLevel::Error);
        assert_eq!(find("warn x").level, LogLevel::Warn);
        // El mensaje final va después de la salida del proceso.
        let last_out = got.iter().filter(|l| l.service_id == "ok" && l.text == "warn x").map(|l| l.seq).max().unwrap();
        let fin = got.iter().find(|l| l.service_id == "ok" && l.text.contains("terminado")).unwrap();
        assert!(fin.seq > last_out);
        assert_eq!(m.logs(Some("ok"), 100).len(), 4);
        m.clear_logs(Some("ok"));
        assert!(m.logs(Some("ok"), 100).is_empty());
        m.shutdown();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn stop_kills_entire_tree_and_restart_works() {
        let (m, dir, _sink) = setup(vec![svc(
            "tree",
            "sh -c 'sleep 311; true' & sleep 312 & wait",
            None,
        )]);
        m.start("tree").unwrap();
        let root = state_of(&m, "tree").pid.expect("pid");
        let mut tree = Vec::new();
        assert!(wait_for(
            || {
                tree = tree_pids(&snapshot_system(), root);
                tree.len() >= 4
            },
            4000
        ));
        assert_eq!(state_of(&m, "tree").state, ServiceState::Running);
        m.stop_blocking("tree").unwrap();
        let st = state_of(&m, "tree");
        assert_eq!(st.state, ServiceState::Stopped);
        for p in &tree {
            assert!(!is_alive(*p), "pid {p} huérfano tras stop");
        }
        // Reinicio
        m.restart("tree").unwrap();
        assert_eq!(state_of(&m, "tree").state, ServiceState::Running);
        let pid2 = state_of(&m, "tree").pid.unwrap();
        assert_ne!(pid2, root);
        m.stop_all().unwrap();
        assert_eq!(state_of(&m, "tree").state, ServiceState::Stopped);
        assert!(!is_alive(pid2));
        m.shutdown();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn workspace_switch_stops_services_but_same_root_keeps_them() {
        let (m, dir, _sink) = setup(vec![svc("keep", "sleep 331", None)]);
        m.start("keep").unwrap();
        let pid = state_of(&m, "keep").pid.unwrap();
        m.set_workspace(dir.clone()).unwrap(); // mismo root: sigue vivo
        assert_eq!(state_of(&m, "keep").state, ServiceState::Running);
        assert!(is_alive(pid));
        let other = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("cc-other-{}", std::process::id()));
        std::fs::create_dir_all(&other).unwrap();
        m.set_workspace(other.clone()).unwrap(); // otro root: se mata todo
        assert!(!is_alive(pid), "el servicio debía pararse al cambiar de workspace");
        assert!(m.statuses().is_empty());
        m.shutdown();
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(other);
    }

    #[test]
    fn metrics_and_port_kill() {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let have_py = std::process::Command::new("python3").arg("--version").output().is_ok();
        if !have_py {
            eprintln!("python3 no disponible: se omite");
            return;
        }
        let (m, dir, _sink) = setup(vec![svc("web", &format!("python3 -m http.server {port} --bind 127.0.0.1"), Some(port))]);
        m.start("web").unwrap();
        assert!(wait_for(|| state_of(&m, "web").port_open, 8000), "puerto no abierto");
        assert!(wait_for(|| state_of(&m, "web").memory_mb > 0.0, 4000), "sin RAM");
        let pids = crate::services::ports::port_kill(port);
        assert!(!pids.is_empty());
        assert!(wait_for(|| !crate::services::ports::is_port_open(port), 3000), "puerto sigue abierto");
        // El servicio detecta que murió (señal -> código != 0 -> Error, sin user_stopped).
        assert!(wait_for(|| !matches!(state_of(&m, "web").state, ServiceState::Running), 4000));
        m.shutdown();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn ephemeral_services_status_restart_and_workspace() {
        let (m, dir, _sink) = setup(vec![svc("persisted", "sleep 341", None)]);
        let mut e = svc("file:x", "sleep 342", None);
        e.name = "x".into();
        m.run_ephemeral(e.clone()).unwrap();
        let st = state_of(&m, "file:x");
        assert!(st.ephemeral && st.name == "x");
        assert_eq!(st.state, ServiceState::Running);
        assert!(!state_of(&m, "persisted").ephemeral);
        assert!(m.logs(Some("file:x"), 10).iter().any(|l| l.text.contains("[CaesarCode] $ sleep 342")));
        let pid1 = st.pid.unwrap();
        // segunda ejecución = restart (pid nuevo, anterior muerto)
        m.run_ephemeral(e.clone()).unwrap();
        let pid2 = state_of(&m, "file:x").pid.unwrap();
        assert_ne!(pid1, pid2);
        assert!(wait_for(|| !is_alive(pid1), 3000));
        // save_configs no borra efímeros
        m.save_configs(vec![svc("persisted", "sleep 341", None)]).unwrap();
        assert!(m.statuses().iter().any(|s| s.id == "file:x"));
        assert_eq!(state_of(&m, "file:x").state, ServiceState::Running);
        // stop mata el efímero con el comando normal
        m.stop_blocking("file:x").unwrap();
        assert_eq!(state_of(&m, "file:x").state, ServiceState::Stopped);
        assert!(!is_alive(pid2));
        // start_all solo arranca persistidos
        m.start_all().unwrap();
        assert_eq!(state_of(&m, "file:x").state, ServiceState::Stopped);
        // el mismo root conserva efímeros; otro root los limpia
        m.set_workspace(dir.clone()).unwrap();
        assert!(m.statuses().iter().any(|s| s.id == "file:x"));
        m.run_ephemeral(e).unwrap();
        let pid3 = state_of(&m, "file:x").pid.unwrap();
        let other = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("cc-other-eph-{}", std::process::id()));
        std::fs::create_dir_all(&other).unwrap();
        m.set_workspace(other.clone()).unwrap();
        assert!(!is_alive(pid3));
        assert!(m.statuses().is_empty());
        m.shutdown();
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(other);
    }

    #[test]
    fn same_id_in_two_roots_and_set_roots_only_stops_removed_root() {
        let (m, dir, _sink) = setup(vec![svc("api", "sleep 351", None)]);
        let other = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("cc-svc2-{}", std::process::id()));
        std::fs::create_dir_all(&other).unwrap();
        let other = std::fs::canonicalize(&other).unwrap();
        config::save(&other, &[svc("api", "sleep 352", None)]).unwrap();
        m.set_roots(vec![dir.clone(), other.clone()]).unwrap();
        let name = other.file_name().unwrap().to_string_lossy().into_owned();
        let vis = format!("{name}/api");
        let ids: Vec<String> = m.statuses().into_iter().map(|s| s.id).collect();
        assert_eq!(ids, vec!["api".to_string(), vis.clone()]);
        assert_eq!(state_of(&m, &vis).root, other.to_string_lossy());
        // cada servicio arranca en su raíz y con su comando
        m.start("api").unwrap();
        m.start(&vis).unwrap();
        let (p1, p2) = (state_of(&m, "api").pid.unwrap(), state_of(&m, &vis).pid.unwrap());
        // guardar la raíz 2 con ids visibles o crudos guarda crudos
        m.save_configs_for(&other, vec![svc(&vis, "sleep 352", None)]).unwrap();
        assert_eq!(config::load(&other).unwrap()[0].id, "api");
        assert_eq!(state_of(&m, &vis).state, ServiceState::Running);
        // efímero en la raíz 2: prefijo conservado, nombre de raíz tras el prefijo
        let mut e = svc("file:x.js", "sleep 353", None);
        e.name = "x".into();
        let eid = m.run_ephemeral_in(&other, e).unwrap();
        assert_eq!(eid, format!("file:{name}/x.js"));
        let p3 = state_of(&m, &eid).pid.unwrap();
        // quitar la raíz 2: solo se paran sus servicios (persistidos y efímeros)
        m.set_roots(vec![dir.clone()]).unwrap();
        assert!(wait_for(|| !is_alive(p2) && !is_alive(p3), 4000), "los servicios de la raíz quitada debían pararse");
        assert!(is_alive(p1), "la raíz que sigue no debe tocarse");
        assert_eq!(state_of(&m, "api").state, ServiceState::Running);
        assert!(m.statuses().iter().all(|s| s.id == "api"));
        assert!(m.save_configs_for(&other, vec![]).is_err(), "raíz fuera del workspace");
        m.shutdown();
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(other);
    }

    fn echo_err(msg: &str, code: i32) -> String {
        if cfg!(windows) {
            format!("echo out-{msg} & echo err-{msg} 1>&2 & exit {code}")
        } else {
            format!("echo out-{msg}; echo err-{msg} 1>&2; exit {code}")
        }
    }

    #[test]
    fn instantly_dying_process_keeps_stdout_and_stderr_and_reports_error() {
        let (m, dir, sink) = setup(vec![svc("die", &echo_err("x", 7), None)]);
        m.start("die").unwrap();
        assert!(wait_for(|| state_of(&m, "die").state == ServiceState::Error, 4000));
        let st = state_of(&m, "die");
        assert_eq!(st.exit_code, Some(7));
        assert!(st.message.as_deref().unwrap_or("").contains("código 7"), "{:?}", st.message);
        assert!(wait_for(
            || {
                let got = sink.lock().unwrap();
                got.iter().any(|l| l.text.contains("out-x")) && got.iter().any(|l| l.text.contains("err-x")) && got.iter().any(|l| l.text.contains("terminado con código 7"))
            },
            4000
        ), "{:?}", sink.lock().unwrap().iter().map(|l| l.text.clone()).collect::<Vec<_>>());
        // el banner muestra el comando exacto y el cwd
        assert!(sink.lock().unwrap().iter().any(|l| l.text.starts_with("[CaesarCode] $ ") && l.text.contains("exit 7")));
        assert!(sink.lock().unwrap().iter().any(|l| l.text.starts_with("[CaesarCode] cwd: ")));
        m.shutdown();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn spawn_failure_cwd_missing_is_visible_in_logs() {
        let mut c = svc("nocwd", "echo hi", None);
        c.cwd = "no-existe".into();
        let (m, dir, sink) = setup(vec![c]);
        assert!(m.start("nocwd").is_err());
        assert_eq!(state_of(&m, "nocwd").state, ServiceState::Error);
        assert!(wait_for(|| sink.lock().unwrap().iter().any(|l| l.text.contains("no se pudo arrancar")), 3000));
        m.shutdown();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn malformed_env_file_warns_and_good_vars_still_apply() {
        let mut c = svc("envf", if cfg!(windows) { "echo VAL=%CC_GOOD%" } else { "echo VAL=$CC_GOOD" }, None);
        c.env_file = Some(".env".into());
        let (m, dir, sink) = setup(vec![c]);
        std::fs::write(dir.join(".env"), "\u{feff}CC_GOOD=ok123\nesto no es valido secreto9\n").unwrap();
        m.start("envf").unwrap();
        assert!(wait_for(
            || {
                let got = sink.lock().unwrap();
                got.iter().any(|l| l.text.contains("línea ignorada")) && got.iter().any(|l| l.text.contains("VAL=ok123"))
            },
            4000
        ), "{:?}", sink.lock().unwrap().iter().map(|l| l.text.clone()).collect::<Vec<_>>());
        // el aviso no filtra el valor
        assert!(!sink.lock().unwrap().iter().any(|l| l.text.starts_with("[CaesarCode]") && l.text.contains("secreto9")));
        m.shutdown();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn env_precedence_includes_profile_selector_and_banner_masks_secrets() {
        let mut c = svc("envp", "echo hi", None);
        c.env.insert("AWS_PROFILE".into(), "DESDE_CONFIG".into());
        c.env.insert("DB_PASSWORD".into(), "hunter2".into());
        let (m, dir, sink) = setup(vec![c.clone()]);
        m.set_default_env(HashMap::from([("AWS_REGION".to_string(), "eu-west-1".to_string()), ("AWS_PROFILE".to_string(), "DESDE_WS".to_string())]));
        m.set_profile_env(Some("gpsdev".into()), Some("GPSDEV".into()));
        let (env, warns) = m.compose_env(&c, &dir);
        assert!(warns.is_empty());
        assert_eq!(env["AWS_PROFILE"], "GPSDEV", "el selector gana a config y workspace");
        assert_eq!(env["SPRING_PROFILES_ACTIVE"], "gpsdev");
        assert_eq!(env["AWS_REGION"], "eu-west-1");
        m.start("envp").unwrap();
        assert!(wait_for(|| sink.lock().unwrap().iter().any(|l| l.text.starts_with("[CaesarCode] env:") && l.text.contains("AWS_PROFILE=GPSDEV")), 3000));
        assert!(!sink.lock().unwrap().iter().any(|l| l.text.contains("hunter2")));
        m.shutdown();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn staged_prep_failure_leaves_error_with_message_and_logs() {
        let (m, dir, sink) = setup(vec![]);
        let mut e = svc("run:spring", "java Main", None);
        e.name = "spring".into();
        let id = m
            .run_ephemeral_staged(&dir, e, |_env, log, _c| {
                log("[INFO] Downloading from codeartifact: https://x");
                log("[ERROR] 401 Unauthorized");
                Err(AppError::Service("Maven falló (código 1)".into()))
            })
            .unwrap();
        assert_eq!(id, "run:spring");
        assert!(wait_for(|| state_of(&m, &id).state == ServiceState::Error, 3000));
        assert!(state_of(&m, &id).message.unwrap().contains("Maven falló"));
        assert!(wait_for(
            || {
                let got = sink.lock().unwrap();
                got.iter().any(|l| l.text.contains("401 Unauthorized")) && got.iter().any(|l| l.text.contains("no se pudo preparar el arranque"))
            },
            3000
        ));
        m.shutdown();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn staged_prep_success_streams_then_starts_the_process() {
        let (m, dir, sink) = setup(vec![]);
        let mut e = svc("run:ok", "placeholder", None);
        e.name = "ok".into();
        let id = m
            .run_ephemeral_staged(&dir, e, |_env, log, _c| {
                log("[INFO] BUILD SUCCESS");
                let mut s = svc("run:ok", &echo_err("fin", 0), None);
                s.name = "ok".into();
                Ok(s)
            })
            .unwrap();
        // al instante ya existe (Starting o más allá) y tiene logs
        assert!(m.statuses().iter().any(|s| s.id == id));
        assert!(wait_for(
            || {
                let got = sink.lock().unwrap();
                got.iter().any(|l| l.text.contains("BUILD SUCCESS")) && got.iter().any(|l| l.text.contains("out-fin"))
            },
            4000
        ));
        assert!(wait_for(|| state_of(&m, &id).state == ServiceState::Stopped, 4000));
        m.shutdown();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn stop_during_prep_cancels_the_launch() {
        let (m, dir, _sink) = setup(vec![]);
        let mut e = svc("run:slow", "x", None);
        e.name = "slow".into();
        let id = m
            .run_ephemeral_staged(&dir, e, |_env, _log, cancelled| {
                let end = Instant::now() + Duration::from_secs(5);
                while !cancelled() && Instant::now() < end {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Ok(svc("run:slow", "echo should-not-run", None))
            })
            .unwrap();
        assert_eq!(state_of(&m, &id).state, ServiceState::Starting);
        m.stop_blocking(&id).unwrap();
        assert_eq!(state_of(&m, &id).state, ServiceState::Stopped);
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(state_of(&m, &id).state, ServiceState::Stopped);
        m.shutdown();
        let _ = std::fs::remove_dir_all(dir);
    }
}
