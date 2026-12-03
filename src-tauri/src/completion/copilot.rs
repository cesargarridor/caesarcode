//! Cliente de `@github/copilot-language-server --stdio` (JSON-RPC con framing LSP).
//! Solo se arranca bajo demanda, nunca sin Workspace Trust (lo exige `commands.rs`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufRead, AsyncWrite, BufReader};
use tokio::sync::{mpsc, oneshot};

use super::prompt::trim_to_cursor;
use super::{CompletionRequest, DeviceCode, ProviderStatus};
use crate::lsp::transport::{read_message, write_message};

pub const VERIFICATION_URI: &str = "https://github.com/login/device";
const METHOD_NOT_FOUND: i64 = -32601;

#[derive(Debug, Clone, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

type Pending = Arc<Mutex<HashMap<i64, oneshot::Sender<Result<Value, RpcError>>>>>;

struct DeviceFlow {
    user_code: String,
    /// Comando LSP que finaliza el flujo en servidores nuevos (`github.copilot.finishDeviceFlow`).
    command: Option<Value>,
}

pub struct CopilotClient {
    tx: mpsc::UnboundedSender<Value>,
    pending: Pending,
    next_id: AtomicI64,
    closed: Arc<AtomicBool>,
    docs: Mutex<HashMap<String, i32>>,
    flow: Mutex<Option<DeviceFlow>>,
    child: Mutex<Option<tokio::process::Child>>,
}

/// Envía `$/cancelRequest` si la petición se descarta antes de recibir respuesta.
struct CancelOnDrop {
    tx: mpsc::UnboundedSender<Value>,
    id: i64,
    done: bool,
}
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        if !self.done {
            let _ = self.tx.send(json!({"jsonrpc":"2.0","method":"$/cancelRequest","params":{"id":self.id}}));
        }
    }
}

/// Cómo arrancar el servidor: binario global o `npx` como alternativa.
pub fn launch_command() -> Result<(PathBuf, Vec<String>), String> {
    if let Ok(p) = which::which("copilot-language-server") {
        return Ok((p, vec!["--stdio".into()]));
    }
    if let Ok(p) = which::which("npx") {
        return Ok((p, vec!["--yes".into(), "@github/copilot-language-server@latest".into(), "--stdio".into()]));
    }
    Err("No se encontró Node.js/npm. Instala Node.js o `npm i -g @github/copilot-language-server` para usar GitHub Copilot.".into())
}

impl CopilotClient {
    /// Lanza el proceso y hace el handshake `initialize`.
    pub async fn spawn(version: &str) -> Result<Arc<Self>, String> {
        let (bin, args) = launch_command()?;
        let mut cmd = tokio::process::Command::new(bin);
        cmd.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
        crate::util::proc::no_window_tokio(&mut cmd);
        let mut child = cmd.spawn().map_err(|e| format!("no se pudo iniciar copilot-language-server: {e}"))?;
        let stdin = child.stdin.take().ok_or("sin stdin")?;
        let stdout = child.stdout.take().ok_or("sin stdout")?;
        let client = Self::from_io(BufReader::new(stdout), stdin);
        *client.child.lock().unwrap() = Some(child);
        // `npx` puede tardar en descargar el paquete la primera vez.
        client.initialize(version, Duration::from_secs(90)).await.map_err(|e| e.message)?;
        Ok(client)
    }

    /// Construye el cliente sobre cualquier lector/escritor (los tests usan un `duplex`).
    pub fn from_io<R, W>(mut reader: R, mut writer: W) -> Arc<Self>
    where
        R: AsyncBufRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (tx, mut rx) = mpsc::unbounded_channel::<Value>();
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let closed = Arc::new(AtomicBool::new(false));
        tokio::spawn(async move {
            while let Some(m) = rx.recv().await {
                if write_message(&mut writer, &m).await.is_err() {
                    break;
                }
            }
        });
        let (p2, c2, tx2) = (pending.clone(), closed.clone(), tx.clone());
        tokio::spawn(async move {
            while let Ok(Some(msg)) = read_message(&mut reader).await {
                let id = msg.get("id").cloned();
                let method = msg.get("method").and_then(|m| m.as_str()).map(str::to_owned);
                match (id, method) {
                    // Petición del servidor al cliente: respuesta neutra.
                    (Some(id), Some(m)) => {
                        let result = match m.as_str() {
                            "workspace/configuration" => json!([]),
                            "window/showDocument" => json!({"success": false}),
                            _ => Value::Null,
                        };
                        let _ = tx2.send(json!({"jsonrpc":"2.0","id":id,"result":result}));
                    }
                    // Respuesta a una petición nuestra.
                    (Some(id), None) => {
                        let Some(id) = id.as_i64() else { continue };
                        let Some(waiter) = p2.lock().unwrap().remove(&id) else { continue };
                        let res = match msg.get("error") {
                            Some(e) => Err(RpcError {
                                code: e.get("code").and_then(Value::as_i64).unwrap_or(0),
                                message: e.get("message").and_then(Value::as_str).unwrap_or("error").to_string(),
                            }),
                            None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
                        };
                        let _ = waiter.send(res);
                    }
                    _ => {} // notificaciones (didChangeStatus, logMessage...): no hacen falta
                }
            }
            // EOF: el servidor murió; se despierta a todos.
            c2.store(true, Ordering::SeqCst);
            for (_, w) in p2.lock().unwrap().drain() {
                let _ = w.send(Err(RpcError { code: -1, message: "el servidor de Copilot se cerró".into() }));
            }
        });
        Arc::new(Self {
            tx,
            pending,
            next_id: AtomicI64::new(1),
            closed,
            docs: Mutex::new(HashMap::new()),
            flow: Mutex::new(None),
            child: Mutex::new(None),
        })
    }

    pub fn is_alive(&self) -> bool {
        !self.closed.load(Ordering::SeqCst)
    }

    pub fn shutdown(&self) {
        self.closed.store(true, Ordering::SeqCst);
        if let Some(mut c) = self.child.lock().unwrap().take() {
            let _ = c.start_kill();
        }
    }

    pub fn notify(&self, method: &str, params: Value) {
        let _ = self.tx.send(json!({"jsonrpc":"2.0","method":method,"params":params}));
    }

    pub async fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, RpcError> {
        if !self.is_alive() {
            return Err(RpcError { code: -1, message: "el servidor de Copilot no está en ejecución".into() });
        }
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (otx, orx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, otx);
        let mut guard = CancelOnDrop { tx: self.tx.clone(), id, done: false };
        if self.tx.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})).is_err() {
            self.pending.lock().unwrap().remove(&id);
            guard.done = true;
            return Err(RpcError { code: -1, message: "canal cerrado".into() });
        }
        let out = match tokio::time::timeout(timeout, orx).await {
            Ok(Ok(r)) => {
                guard.done = true;
                r
            }
            Ok(Err(_)) => {
                guard.done = true;
                Err(RpcError { code: -1, message: "respuesta perdida".into() })
            }
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                Err(RpcError { code: -2, message: "tiempo de espera agotado".into() })
            }
        };
        out
    }

    pub async fn initialize(&self, version: &str, timeout: Duration) -> Result<(), RpcError> {
        let params = json!({
            "processId": std::process::id(),
            "clientInfo": { "name": "CaesarCode", "version": version },
            "capabilities": { "workspace": { "workspaceFolders": false } },
            "initializationOptions": {
                "editorInfo": { "name": "CaesarCode", "version": version },
                "editorPluginInfo": { "name": "caesarcode-ghost-text", "version": version },
            },
        });
        self.request("initialize", params, timeout).await?;
        self.notify("initialized", json!({}));
        Ok(())
    }

    /// Inicia el Device Flow. `signInInitiate` (servidores antiguos) con caída a `signIn`.
    pub async fn sign_in(&self) -> Result<(ProviderStatus, Option<DeviceCode>), RpcError> {
        let t = Duration::from_secs(20);
        let res = match self.request("signInInitiate", json!({}), t).await {
            Err(e) if e.code == METHOD_NOT_FOUND => self.request("signIn", json!({}), t).await?,
            other => other?,
        };
        match res.get("status").and_then(Value::as_str) {
            Some("AlreadySignedIn") | Some("OK") => Ok((ProviderStatus::Ready, None)),
            _ => {
                let code = res.get("userCode").and_then(Value::as_str).ok_or(RpcError {
                    code: -3,
                    message: "Copilot no devolvió un código de dispositivo".into(),
                })?;
                *self.flow.lock().unwrap() =
                    Some(DeviceFlow { user_code: code.to_string(), command: res.get("command").cloned() });
                let uri = res.get("verificationUri").and_then(Value::as_str).unwrap_or(VERIFICATION_URI);
                // Solo se abre la URL oficial de GitHub, aunque el servidor devuelva otra cosa.
                let uri = if uri.starts_with("https://github.com/") { uri } else { VERIFICATION_URI };
                Ok((ProviderStatus::NotSignedIn, Some(DeviceCode { user_code: code.to_string(), verification_uri: uri.to_string() })))
            }
        }
    }

    /// Confirma el flujo pendiente (si lo hay) y consulta el estado de la cuenta.
    pub async fn check_status(&self) -> Result<ProviderStatus, RpcError> {
        let flow = self.flow.lock().unwrap().take();
        if let Some(f) = flow {
            let confirm = self
                .request("signInConfirm", json!({"userCode": f.user_code}), Duration::from_millis(2500))
                .await;
            match confirm {
                Err(e) if e.code == METHOD_NOT_FOUND => {
                    if let Some(cmd) = &f.command {
                        let _ = self
                            .request(
                                "workspace/executeCommand",
                                json!({"command": cmd.get("command"), "arguments": cmd.get("arguments")}),
                                Duration::from_millis(2500),
                            )
                            .await;
                    }
                }
                Err(e) if e.code == -2 => {
                    // El usuario aún no autorizó: se conserva el flujo para el siguiente intento.
                    *self.flow.lock().unwrap() = Some(f);
                }
                _ => {}
            }
        }
        let v = self.request("checkStatus", json!({"localChecksOnly": false}), Duration::from_secs(15)).await?;
        Ok(map_check_status(&v))
    }

    /// Sincroniza el documento y pide la sugerencia en línea.
    pub async fn inline(&self, req: &CompletionRequest) -> Result<Option<String>, ProviderStatus> {
        let text = req.text.clone().unwrap_or_else(|| format!("{}{}", req.prefix, req.suffix));
        let uri = file_uri(&req.path);
        let version = {
            let mut docs = self.docs.lock().unwrap();
            match docs.get(&uri).copied() {
                None => {
                    let v = req.version.unwrap_or(1);
                    docs.insert(uri.clone(), v);
                    self.notify(
                        "textDocument/didOpen",
                        json!({"textDocument": {"uri": uri, "languageId": req.language, "version": v, "text": text}}),
                    );
                    v
                }
                Some(prev) => {
                    let v = req.version.filter(|v| *v > prev).unwrap_or(prev + 1);
                    docs.insert(uri.clone(), v);
                    self.notify(
                        "textDocument/didChange",
                        json!({"textDocument": {"uri": uri, "version": v}, "contentChanges": [{"text": text}]}),
                    );
                    v
                }
            }
        };
        let params = json!({
            "textDocument": {"uri": uri, "version": version},
            "position": {"line": req.line, "character": req.character},
            "context": {"triggerKind": 2},
            "formattingOptions": {"tabSize": 4, "insertSpaces": true},
        });
        let v = self
            .request("textDocument/inlineCompletion", params, Duration::from_secs(15))
            .await
            .map_err(|e| map_rpc_error(&e))?;
        let last_line = req.prefix.rsplit('\n').next().unwrap_or("");
        Ok(parse_inline(&v, req.line, last_line))
    }
}

pub fn file_uri(path: &str) -> String {
    url::Url::from_file_path(Path::new(path)).map(|u| u.to_string()).unwrap_or_else(|_| format!("file:///{}", path.replace('\\', "/")))
}

pub fn map_check_status(v: &Value) -> ProviderStatus {
    match v.get("status").and_then(Value::as_str) {
        Some("OK") | Some("MaybeOk") | Some("AlreadySignedIn") => ProviderStatus::Ready,
        Some("NotSignedIn") | Some("NotAuthenticated") => ProviderStatus::NotSignedIn,
        Some("NotAuthorized") => ProviderStatus::NoCopilotAccess,
        Some(other) => ProviderStatus::Error(format!("estado de Copilot: {other}")),
        None => ProviderStatus::Error("respuesta de checkStatus sin estado".into()),
    }
}

pub fn map_rpc_error(e: &RpcError) -> ProviderStatus {
    let m = e.message.to_lowercase();
    if e.code == 429 || m.contains("quota") || m.contains("rate limit") || m.contains("429") || m.contains("limit reached") {
        ProviderStatus::QuotaExceeded
    } else if m.contains("not signed in") || m.contains("sign in") || m.contains("unauthenticated") || m.contains("401") {
        ProviderStatus::NotSignedIn
    } else if m.contains("not authorized") || m.contains("no access") || m.contains("subscription") || m.contains("403") {
        ProviderStatus::NoCopilotAccess
    } else if e.code == -2 {
        ProviderStatus::Error("Copilot tardó demasiado en responder".into())
    } else {
        ProviderStatus::Error(e.message.clone())
    }
}

/// Primer item de `{items:[...]}` o `[...]`, recortado a lo que va tras el cursor.
pub fn parse_inline(v: &Value, cursor_line: u32, line_before_cursor: &str) -> Option<String> {
    let items = v.get("items").and_then(Value::as_array).or_else(|| v.as_array())?;
    let item = items.first()?;
    let insert = item.get("insertText").and_then(Value::as_str)?;
    let range = item.get("range");
    let start = range.and_then(|r| r.pointer("/start"));
    let typed: String = match start {
        Some(s) => {
            let line = s.get("line").and_then(Value::as_u64)? as u32;
            let ch = s.get("character").and_then(Value::as_u64)? as usize;
            if line != cursor_line {
                return None;
            }
            line_before_cursor.chars().skip(ch).collect()
        }
        None => String::new(),
    };
    trim_to_cursor(insert, &typed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{duplex, split};

    /// Servidor falso: responde por método y registra lo recibido.
    async fn fake_server(
        io: tokio::io::DuplexStream,
        log: Arc<Mutex<Vec<Value>>>,
        handler: impl Fn(&str, &Value) -> Option<Result<Value, (i64, &'static str)>> + Send + 'static,
    ) {
        let (r, mut w) = split(io);
        let mut r = BufReader::new(r);
        tokio::spawn(async move {
            while let Ok(Some(m)) = read_message(&mut r).await {
                log.lock().unwrap().push(m.clone());
                let (Some(id), Some(method)) = (m.get("id"), m.get("method").and_then(Value::as_str)) else { continue };
                let params = m.get("params").cloned().unwrap_or(Value::Null);
                let reply = match handler(method, &params) {
                    Some(Ok(v)) => json!({"jsonrpc":"2.0","id":id,"result":v}),
                    Some(Err((c, msg))) => json!({"jsonrpc":"2.0","id":id,"error":{"code":c,"message":msg}}),
                    None => continue, // no responde (para probar cancelación)
                };
                let _ = write_message(&mut w, &reply).await;
            }
        });
    }

    fn client_with(
        handler: impl Fn(&str, &Value) -> Option<Result<Value, (i64, &'static str)>> + Send + 'static,
    ) -> (Arc<CopilotClient>, Arc<Mutex<Vec<Value>>>) {
        let (a, b) = duplex(64 * 1024);
        let log = Arc::new(Mutex::new(Vec::new()));
        let (ar, aw) = split(a);
        let client = CopilotClient::from_io(BufReader::new(ar), aw);
        let l2 = log.clone();
        tokio::spawn(async move { fake_server(b, l2, handler).await });
        (client, log)
    }

    fn req(text: &str, line: u32, character: u32, prefix: &str) -> CompletionRequest {
        CompletionRequest {
            provider: super::super::Provider::Copilot,
            path: if cfg!(windows) { "C:\\p\\a.rs".into() } else { "/p/a.rs".into() },
            language: "rust".into(),
            prefix: prefix.into(),
            suffix: String::new(),
            text: Some(text.into()),
            version: Some(1),
            line,
            character,
        }
    }

    #[test]
    fn maps_status_and_errors() {
        assert_eq!(map_check_status(&json!({"status":"OK","user":"x"})), ProviderStatus::Ready);
        assert_eq!(map_check_status(&json!({"status":"NotSignedIn"})), ProviderStatus::NotSignedIn);
        assert_eq!(map_check_status(&json!({"status":"NotAuthorized"})), ProviderStatus::NoCopilotAccess);
        assert!(matches!(map_check_status(&json!({"status":"Weird"})), ProviderStatus::Error(_)));
        let e = |code, m: &str| RpcError { code, message: m.into() };
        assert_eq!(map_rpc_error(&e(429, "x")), ProviderStatus::QuotaExceeded);
        assert_eq!(map_rpc_error(&e(-32603, "Monthly quota exceeded")), ProviderStatus::QuotaExceeded);
        assert_eq!(map_rpc_error(&e(1000, "Not signed in")), ProviderStatus::NotSignedIn);
        assert_eq!(map_rpc_error(&e(1, "User is not authorized")), ProviderStatus::NoCopilotAccess);
    }

    #[test]
    fn parses_inline_items_relative_to_cursor() {
        // El rango empieza 3 caracteres antes del cursor ("pri"): se recorta lo ya escrito.
        let v = json!({"items":[{"insertText":"println!(\"a\");","range":{"start":{"line":2,"character":4},"end":{"line":2,"character":7}}}]});
        assert_eq!(parse_inline(&v, 2, "    pri").as_deref(), Some("ntln!(\"a\");"));
        // Rango en otra línea: se descarta.
        assert_eq!(parse_inline(&v, 5, "    pri"), None);
        // Sin items.
        assert_eq!(parse_inline(&json!({"items":[]}), 0, ""), None);
        // Formato array y multilínea.
        let a = json!([{"insertText":"{\n    1\n}"}]);
        assert_eq!(parse_inline(&a, 0, "").as_deref(), Some("{\n    1\n}"));
    }

    #[tokio::test]
    async fn handshake_sign_in_fallback_and_check_status() {
        let (c, log) = client_with(|m, _| match m {
            "initialize" => Some(Ok(json!({"capabilities":{}}))),
            "signInInitiate" => Some(Err((METHOD_NOT_FOUND, "nope"))),
            "signIn" => Some(Ok(json!({"status":"PromptUserDeviceFlow","userCode":"ABCD-1234","command":{"command":"github.copilot.finishDeviceFlow","arguments":[]}}))),
            "signInConfirm" => Some(Err((METHOD_NOT_FOUND, "nope"))),
            "workspace/executeCommand" => Some(Ok(Value::Null)),
            "checkStatus" => Some(Ok(json!({"status":"NotAuthorized"}))),
            _ => Some(Ok(Value::Null)),
        });
        c.initialize("0.0.0", Duration::from_secs(2)).await.unwrap();
        let (st, code) = c.sign_in().await.unwrap();
        assert_eq!(st, ProviderStatus::NotSignedIn);
        let code = code.unwrap();
        assert_eq!(code.user_code, "ABCD-1234");
        assert_eq!(code.verification_uri, VERIFICATION_URI);
        assert_eq!(c.check_status().await.unwrap(), ProviderStatus::NoCopilotAccess);
        let methods: Vec<String> =
            log.lock().unwrap().iter().filter_map(|m| m.get("method").and_then(Value::as_str).map(str::to_owned)).collect();
        assert!(methods.contains(&"initialized".to_string()));
        assert!(methods.contains(&"workspace/executeCommand".to_string()), "{methods:?}");
    }

    #[tokio::test]
    async fn inline_syncs_document_and_returns_suggestion() {
        let (c, log) = client_with(|m, _| match m {
            "textDocument/inlineCompletion" => Some(Ok(json!({"items":[{"insertText":"x = 1;\ny = 2;"}]}))),
            _ => Some(Ok(Value::Null)),
        });
        let r = c.inline(&req("let ", 0, 4, "let ")).await.unwrap();
        assert_eq!(r.as_deref(), Some("x = 1;\ny = 2;"));
        c.inline(&req("let x", 0, 5, "let x")).await.unwrap();
        let methods: Vec<String> =
            log.lock().unwrap().iter().filter_map(|m| m.get("method").and_then(Value::as_str).map(str::to_owned)).collect();
        assert_eq!(methods.iter().filter(|m| *m == "textDocument/didOpen").count(), 1);
        assert_eq!(methods.iter().filter(|m| *m == "textDocument/didChange").count(), 1);
    }

    #[tokio::test]
    async fn quota_error_and_dropped_request_sends_cancel() {
        let (c, log) = client_with(|m, _| match m {
            "textDocument/inlineCompletion" => None, // se cuelga
            "checkStatus" => Some(Err((429, "quota"))),
            _ => Some(Ok(Value::Null)),
        });
        assert!(matches!(c.check_status().await, Err(e) if map_rpc_error(&e) == ProviderStatus::QuotaExceeded));
        let c2 = c.clone();
        let (fut, handle) = futures_util::future::abortable(async move { c2.inline(&req("a", 0, 1, "a")).await });
        let t = tokio::spawn(fut);
        tokio::time::sleep(Duration::from_millis(150)).await;
        handle.abort();
        let _ = t.await;
        tokio::time::sleep(Duration::from_millis(150)).await;
        let cancelled = log.lock().unwrap().iter().any(|m| m.get("method").and_then(Value::as_str) == Some("$/cancelRequest"));
        assert!(cancelled, "debe cancelar en el servidor");
    }

    #[tokio::test]
    async fn dead_server_fails_fast() {
        let (a, b) = duplex(1024);
        let (ar, aw) = split(a);
        let c = CopilotClient::from_io(BufReader::new(ar), aw);
        drop(b);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(c.request("x", json!({}), Duration::from_secs(1)).await.is_err());
        assert!(!c.is_alive());
    }
}
