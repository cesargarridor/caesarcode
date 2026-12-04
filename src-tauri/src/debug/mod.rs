//! Depurador: cliente DAP (Debug Adapter Protocol) sobre stdio/TCP con adaptadores externos
//! (debugpy, js-debug, java-debug). Todo comando pasa por `require_trusted`: depurar ejecuta código.

pub mod adapters;
pub mod client;
pub mod commands;
pub mod install;
pub mod launch;
pub mod manager;

use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use manager::DebugManager;

/// Punto de ruptura de línea (solo los habilitados llegan al backend).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct SourceBp {
    pub line: u32,
    #[serde(default)]
    pub condition: Option<String>,
    #[serde(default)]
    pub hit_condition: Option<String>,
    /// Logpoint: se imprime en la consola y NO se detiene.
    #[serde(default)]
    pub log_message: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FileBreakpoints {
    pub path: String,
    pub breakpoints: Vec<SourceBp>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExceptionFilter {
    pub filter: String,
    #[serde(default)]
    pub condition: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SessionState {
    Starting,
    Running,
    Stopped,
    Terminated,
}

/// Estado de un punto de ruptura tras `setBreakpoints` (o un evento `breakpoint` del adaptador).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BreakpointStatus {
    pub path: String,
    /// Línea pedida (clave estable para el frontend).
    pub line: u32,
    pub verified: bool,
    pub actual_line: Option<u32>,
    pub message: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum DebugEvent {
    #[serde(rename_all = "camelCase")]
    Session {
        session_id: String,
        parent_id: Option<String>,
        name: String,
        adapter: String,
        state: SessionState,
        message: Option<String>,
        /// Capacidades del adaptador (`supportsRestartFrame`, `supportsStepInTargetsRequest`...).
        capabilities: Value,
    },
    #[serde(rename_all = "camelCase")]
    Stopped {
        session_id: String,
        thread_id: Option<i64>,
        reason: String,
        description: Option<String>,
        text: Option<String>,
        all_threads_stopped: bool,
    },
    #[serde(rename_all = "camelCase")]
    Continued { session_id: String, thread_id: Option<i64>, all_threads_continued: bool },
    #[serde(rename_all = "camelCase")]
    Thread { session_id: String, thread_id: i64, reason: String },
    #[serde(rename_all = "camelCase")]
    Output {
        session_id: String,
        /// console | stdout | stderr | important | repl
        category: String,
        text: String,
        path: Option<String>,
        line: Option<u32>,
        variables_reference: i64,
    },
    #[serde(rename_all = "camelCase")]
    Breakpoint { session_id: String, status: BreakpointStatus },
    #[serde(rename_all = "camelCase")]
    Terminated { session_id: String, exit_code: Option<i64> },
}

/// Instantánea de una sesión (para recargas del webview).
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub session_id: String,
    pub parent_id: Option<String>,
    pub name: String,
    pub adapter: String,
    pub state: SessionState,
    pub capabilities: Value,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DebugStarted {
    pub session_id: String,
    pub label: String,
    pub adapter: String,
    pub command: String,
}

/// Adaptador detectado (o no) en esta máquina.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AdapterInfo {
    pub id: String,
    pub name: String,
    pub languages: Vec<String>,
    pub available: bool,
    /// Versión o ruta detectada, o por qué no está disponible.
    pub detail: Option<String>,
    /// Cómo instalarlo (siempre presente).
    pub install: String,
    pub experimental: bool,
}

pub type EventSink = Box<dyn Fn(DebugEvent) -> bool + Send + Sync>;

/// Slot único con semántica de reemplazo: cada `debug_subscribe` sustituye al anterior.
#[derive(Default)]
pub struct Emitter {
    sink: Mutex<Option<EventSink>>,
}

impl Emitter {
    pub fn set(&self, sink: EventSink) {
        if let Ok(mut g) = self.sink.lock() {
            *g = Some(sink);
        }
    }

    pub fn emit(&self, ev: DebugEvent) {
        if let Ok(mut g) = self.sink.lock() {
            if let Some(s) = g.as_ref() {
                if !s(ev) {
                    *g = None;
                }
            }
        }
    }
}
