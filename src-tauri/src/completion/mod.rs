//! Autocompletado fantasma (ghost text) con proveedores intercambiables.
//!
//! - GitHub Copilot: `@github/copilot-language-server --stdio` (solo bajo demanda y con Workspace Trust).
//! - BYOK / local por HTTP (Gemini, Ollama, OpenAI, Claude) con cancelación.
//! - API keys en el almacén nativo del SO (nunca en la config).
//!
//! Con el proveedor en `Off` no se envía código a ningún sitio: es la guardia de `CompletionManager`.

pub mod byok;
pub mod commands;
pub mod copilot;
pub mod keystore;
pub mod prompt;

use std::sync::{Arc, Mutex};

use futures_util::future::AbortHandle;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Off,
    Copilot,
    Gemini,
    Ollama,
    Openai,
    Claude,
}

impl Provider {
    /// Nombre estable para la clave del almacén de secretos.
    pub fn key_name(self) -> &'static str {
        match self {
            Provider::Off => "off",
            Provider::Copilot => "copilot",
            Provider::Gemini => "gemini",
            Provider::Ollama => "ollama",
            Provider::Openai => "openai",
            Provider::Claude => "claude",
        }
    }
    /// ¿Necesita API key propia?
    pub fn needs_key(self) -> bool {
        matches!(self, Provider::Gemini | Provider::Openai | Provider::Claude)
    }
}

/// Estado tipado de un proveedor.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "state", content = "message", rename_all = "camelCase")]
pub enum ProviderStatus {
    Ready,
    NotSignedIn,
    NoCopilotAccess,
    QuotaExceeded,
    Error(String),
}

/// Contexto Fill-In-the-Middle ya recortado por el frontend (y re-recortado aquí por seguridad).
#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CompletionRequest {
    pub provider: Provider,
    pub path: String,
    pub language: String,
    pub prefix: String,
    pub suffix: String,
    /// Documento completo y versión: solo para Copilot (el servidor mantiene su copia).
    pub text: Option<String>,
    pub version: Option<i32>,
    pub line: u32,
    pub character: u32,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CompletionResult {
    pub provider: Provider,
    pub status: ProviderStatus,
    /// Texto a insertar tras el cursor; `None` si no hay sugerencia, se canceló o falló.
    pub text: Option<String>,
    pub cancelled: bool,
}

impl CompletionResult {
    pub fn none(provider: Provider, status: ProviderStatus) -> Self {
        Self { provider, status, text: None, cancelled: false }
    }
    pub fn cancelled(provider: Provider) -> Self {
        Self { provider, status: ProviderStatus::Ready, text: None, cancelled: true }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeviceCode {
    pub user_code: String,
    pub verification_uri: String,
}

/// Estado global del autocompletado: proveedor activo, petición en vuelo y servidor de Copilot.
pub struct CompletionManager {
    provider: Mutex<Provider>,
    inflight: Mutex<Option<AbortHandle>>,
    pub(crate) copilot: tokio::sync::Mutex<Option<Arc<copilot::CopilotClient>>>,
}

impl CompletionManager {
    pub fn new() -> Self {
        Self { provider: Mutex::new(Provider::Off), inflight: Mutex::new(None), copilot: tokio::sync::Mutex::new(None) }
    }

    pub fn provider(&self) -> Provider {
        *self.provider.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_provider(&self, p: Provider) {
        *self.provider.lock().unwrap_or_else(|e| e.into_inner()) = p;
        self.cancel();
    }

    /// Registra la petición en vuelo cancelando la anterior.
    pub fn begin(&self, handle: AbortHandle) {
        let mut g = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(prev) = g.replace(handle) {
            prev.abort();
        }
    }

    pub fn cancel(&self) {
        if let Some(h) = self.inflight.lock().unwrap_or_else(|e| e.into_inner()).take() {
            h.abort();
        }
    }

    /// Apaga el servidor de Copilot (al cambiar de proveedor o al cerrar la app).
    pub async fn stop_copilot(&self) {
        if let Some(c) = self.copilot.lock().await.take() {
            c.shutdown();
        }
    }

    /// Cierre síncrono (RunEvent::Exit): el hijo lleva kill_on_drop, basta con soltarlo.
    pub fn shutdown(&self) {
        self.cancel();
        if let Ok(mut g) = self.copilot.try_lock() {
            if let Some(c) = g.take() {
                c.shutdown();
            }
        }
    }
}

impl Default for CompletionManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_serializes_tagged() {
        assert_eq!(serde_json::to_string(&ProviderStatus::Ready).unwrap(), r#"{"state":"ready"}"#);
        assert_eq!(serde_json::to_string(&ProviderStatus::NoCopilotAccess).unwrap(), r#"{"state":"noCopilotAccess"}"#);
        assert_eq!(
            serde_json::to_string(&ProviderStatus::Error("x".into())).unwrap(),
            r#"{"state":"error","message":"x"}"#
        );
    }

    #[test]
    fn provider_parses_lowercase_and_defaults_off() {
        assert_eq!(serde_json::from_str::<Provider>("\"openai\"").unwrap(), Provider::Openai);
        assert_eq!(CompletionManager::new().provider(), Provider::Off);
    }

    #[test]
    fn begin_aborts_previous_request() {
        let m = CompletionManager::new();
        let (_f1, h1) = futures_util::future::abortable(async {});
        let (_f2, h2) = futures_util::future::abortable(async {});
        m.begin(h1.clone());
        m.begin(h2);
        assert!(h1.is_aborted());
    }
}
