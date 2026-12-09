//! Un servidor LSP por (raíz, lenguaje).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Mutex;

use super::client::LspClient;
use super::servers::{expected_server, server_command, unavailable_reason};
use super::{Emitter, EventSink, LspEvent, LspServerStatus, LspState};

const MAX_RESTARTS: u32 = 3;
/// Un servidor sin documentos abiertos ni uso durante este tiempo se apaga (jdtls ocupa ~1 GB cada uno);
/// el siguiente `didOpen` lo vuelve a arrancar.
pub const IDLE_SHUTDOWN: Duration = Duration::from_secs(10 * 60);

type Key = (PathBuf, String);

#[derive(Default)]
struct Entry {
    client: Option<Arc<LspClient>>,
    /// Servidor no instalado o imposible de arrancar: se recuerda y no se reintenta hasta reabrir el workspace.
    unavailable: Option<LspServerStatus>,
    restarts: u32,
}

/// Resultado de `ensure_client`.
pub enum Ensured {
    Client(Arc<LspClient>),
    Unavailable(LspServerStatus),
}

#[derive(Default)]
pub struct LspManager {
    entries: Mutex<HashMap<Key, Entry>>,
    emitter: Arc<Emitter>,
    reaper_started: std::sync::atomic::AtomicBool,
}

impl LspManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Hilo (tarea) que cada minuto apaga los servidores inactivos. Idempotente.
    pub fn start_reaper(self: &Arc<Self>) {
        if self.reaper_started.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let m = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(60));
            tick.tick().await;
            loop {
                tick.tick().await;
                let idle = m.take_idle(IDLE_SHUTDOWN).await;
                if !idle.is_empty() {
                    log::info!("LSP: apagando {} servidor(es) inactivo(s)", idle.len());
                    Self::shutdown_clients(idle, Duration::from_secs(2)).await;
                }
            }
        });
    }

    pub fn set_sink(&self, sink: EventSink) {
        self.emitter.set(sink);
    }

    /// Arranca (una sola vez) el servidor del lenguaje para el workspace.
    pub async fn ensure_client(&self, root: &Path, lang: &str, app_data_dir: &Path) -> Ensured {
        if lang == "java" {
            crate::debug::adapters::remember_data_dir(app_data_dir);
        }
        let key: Key = (root.to_path_buf(), lang.to_string());
        let mut entries = self.entries.lock().await;
        let entry = entries.entry(key).or_default();

        if let Some(u) = &entry.unavailable {
            return Ensured::Unavailable(u.clone());
        }
        if let Some(c) = &entry.client {
            if c.state() != LspState::Crashed {
                return Ensured::Client(c.clone());
            }
            if entry.restarts >= MAX_RESTARTS {
                return Ensured::Unavailable(c.status());
            }
            entry.restarts += 1;
            entry.client = None;
        }

        let unavailable = |name: &str, message: String| LspServerStatus {
            language: lang.to_string(),
            server: name.to_string(),
            state: LspState::Unavailable,
            message: Some(message),
            progress: None,
            problems: Vec::new(),
        };
        let Some(spec) = server_command(lang, root, app_data_dir) else {
            let name = expected_server(lang);
            let st = unavailable(name, unavailable_reason(lang, app_data_dir));
            entry.unavailable = Some(st.clone());
            self.emitter.emit(LspEvent::Status { status: st.clone() });
            return Ensured::Unavailable(st);
        };
        match LspClient::spawn(lang, &spec.name, &spec.program, &spec.args, root, self.emitter.clone()) {
            Ok(c) => {
                entry.client = Some(c.clone());
                self.emitter.emit(LspEvent::Status { status: c.status() });
                Ensured::Client(c)
            }
            Err(e) => {
                let st = unavailable(&spec.name, e);
                entry.unavailable = Some(st.clone());
                self.emitter.emit(LspEvent::Status { status: st.clone() });
                Ensured::Unavailable(st)
            }
        }
    }

    /// Cliente ya existente (no arranca nada).
    pub async fn client(&self, root: &Path, lang: &str) -> Option<Arc<LspClient>> {
        let entries = self.entries.lock().await;
        entries.get(&(root.to_path_buf(), lang.to_string()))?.client.clone()
    }

    pub async fn statuses(&self) -> Vec<LspServerStatus> {
        let entries = self.entries.lock().await;
        let mut out: Vec<LspServerStatus> = entries
            .values()
            .filter_map(|e| e.client.as_ref().map(|c| c.status()).or_else(|| e.unavailable.clone()))
            .collect();
        out.sort_by(|a, b| a.language.cmp(&b.language));
        out
    }

    /// Olvida los servidores de un lenguaje en todas las raíces (también los marcados no disponibles) y
    /// emite `Starting`; el siguiente `didOpen` los recrea. Devuelve los clientes a cerrar.
    pub async fn restart(&self, lang: &str) -> Vec<Arc<LspClient>> {
        let mut entries = self.entries.lock().await;
        let keys: Vec<Key> = entries.keys().filter(|(_, l)| l == lang).cloned().collect();
        let clients: Vec<Arc<LspClient>> =
            keys.into_iter().filter_map(|k| entries.remove(&k)).filter_map(|e| e.client).collect();
        self.emitter.emit(LspEvent::Status {
            status: LspServerStatus {
                language: lang.to_string(),
                server: expected_server(lang).to_string(),
                state: LspState::Starting,
                message: Some("reiniciando".into()),
                progress: None,
                problems: Vec::new(),
            },
        });
        clients
    }

    /// Olvida y apaga todo lo del workspace anterior (al abrir otro). Devuelve los clientes a cerrar.
    pub async fn take_all(&self) -> Vec<Arc<LspClient>> {
        let mut entries = self.entries.lock().await;
        entries.drain().filter_map(|(_, e)| e.client).collect()
    }

    /// Olvida los servidores de una raíz (al quitarla del workspace). Devuelve los clientes a cerrar.
    pub async fn take_root(&self, root: &Path) -> Vec<Arc<LspClient>> {
        let mut entries = self.entries.lock().await;
        let keys: Vec<Key> = entries.keys().filter(|(r, _)| r == root).cloned().collect();
        keys.into_iter().filter_map(|k| entries.remove(&k)).filter_map(|e| e.client).collect()
    }

    /// Quita (sin cerrarlos) los servidores inactivos. Devuelve los clientes a cerrar.
    pub async fn take_idle(&self, idle: Duration) -> Vec<Arc<LspClient>> {
        let mut entries = self.entries.lock().await;
        let keys: Vec<Key> = entries
            .iter()
            .filter(|(_, e)| e.client.as_ref().map(|c| c.is_idle(idle)).unwrap_or(false))
            .map(|(k, _)| k.clone())
            .collect();
        keys.into_iter().filter_map(|k| entries.remove(&k)).filter_map(|e| e.client).collect()
    }

    /// Cierra los clientes dados con `shutdown`/`exit` y, si no salen, mata su árbol.
    pub async fn shutdown_clients(clients: Vec<Arc<LspClient>>, grace: Duration) {
        futures_join_all(clients.into_iter().map(|c| async move { c.shutdown(grace).await })).await;
    }

    /// Apagado síncrono para `RunEvent::Exit` (hilo principal, sin estar dentro de un hilo de tokio).
    pub fn shutdown_blocking(&self) {
        tauri::async_runtime::block_on(async {
            let clients = self.take_all().await;
            let _ = tokio::time::timeout(
                Duration::from_millis(2500),
                Self::shutdown_clients(clients, Duration::from_secs(1)),
            )
            .await;
        });
    }
}

/// `join_all` mínimo sin añadir dependencia: lanza tareas y espera a todas.
async fn futures_join_all<I, F>(futs: I)
where
    I: IntoIterator<Item = F>,
    F: std::future::Future<Output = ()> + Send + 'static,
{
    let handles: Vec<_> = futs.into_iter().map(tokio::spawn).collect();
    for h in handles {
        let _ = h.await;
    }
}
