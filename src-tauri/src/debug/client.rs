//! Cliente DAP: JSON-RPC propio de DAP (`seq`/`type`) con el mismo framing `Content-Length` que LSP.

use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader};
use tokio::process::Child;
use tokio::sync::{oneshot, watch};

use crate::lsp::transport::{read_message, write_message};
use crate::services::process_tree::kill_tree;
use crate::util::proc::no_window_tokio;

pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

type BoxWriter = Box<dyn AsyncWrite + Send + Unpin>;
type Pending = HashMap<i64, oneshot::Sender<Result<Value, String>>>;

/// Lo que el adaptador nos envía sin que lo pidamos.
#[derive(Debug, Clone)]
pub enum Incoming {
    Event { event: String, body: Value },
    /// Petición inversa (`runInTerminal`, `startDebugging`): hay que responder con `respond`.
    Reverse { seq: i64, command: String, arguments: Value },
    Closed,
}

pub type Handler = Arc<dyn Fn(Arc<DapClient>, Incoming) + Send + Sync>;

pub struct DapClient {
    pub id: String,
    writer: tokio::sync::Mutex<BoxWriter>,
    next_seq: AtomicI64,
    pending: Mutex<Pending>,
    caps: Mutex<Value>,
    initialized: watch::Sender<bool>,
    child: Mutex<Option<Child>>,
    pid: AtomicU32,
    closed: AtomicBool,
    handler: Handler,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn error_text(msg: &Value) -> String {
    if let Some(m) = msg["message"].as_str().filter(|m| !m.is_empty()) {
        return m.to_string();
    }
    msg["body"]["error"]["format"].as_str().unwrap_or("error del adaptador").to_string()
}

impl DapClient {
    /// Arranca el adaptador como proceso hijo hablando por stdin/stdout.
    pub fn spawn_stdio(
        id: &str,
        program: &Path,
        args: &[String],
        env: &[(String, String)],
        cwd: &Path,
        handler: Handler,
    ) -> Result<Arc<Self>, String> {
        let mut cmd = tokio::process::Command::new(program);
        cmd.args(args)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for (k, v) in env {
            cmd.env(k, v);
        }
        no_window_tokio(&mut cmd);
        let mut child = cmd.spawn().map_err(|e| format!("no se pudo arrancar {}: {e}", program.display()))?;
        let stdin = child.stdin.take().ok_or("sin stdin")?;
        let stdout = child.stdout.take().ok_or("sin stdout")?;
        if let Some(stderr) = child.stderr.take() {
            let label = id.to_string();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    log::debug!("[dap {label}] {line}");
                }
            });
        }
        Ok(Self::from_io(id, stdout, stdin, Some(child), handler))
    }

    /// Se conecta a un adaptador que escucha por TCP (js-debug).
    pub async fn connect_tcp(id: &str, host: &str, port: u16, handler: Handler) -> Result<Arc<Self>, String> {
        let stream = tokio::net::TcpStream::connect((host, port))
            .await
            .map_err(|e| format!("no se pudo conectar con el adaptador en {host}:{port}: {e}"))?;
        let _ = stream.set_nodelay(true);
        let (r, w) = stream.into_split();
        Ok(Self::from_io(id, r, w, None, handler))
    }

    /// Construye el cliente sobre streams arbitrarios (proceso real, TCP o adaptador falso en tests).
    pub fn from_io<R, W>(id: &str, reader: R, writer: W, child: Option<Child>, handler: Handler) -> Arc<Self>
    where
        R: AsyncRead + Send + Unpin + 'static,
        W: AsyncWrite + Send + Unpin + 'static,
    {
        let (initialized, _) = watch::channel(false);
        let pid = child.as_ref().and_then(|c| c.id()).unwrap_or(0);
        let client = Arc::new(Self {
            id: id.to_string(),
            writer: tokio::sync::Mutex::new(Box::new(writer)),
            next_seq: AtomicI64::new(1),
            pending: Mutex::new(HashMap::new()),
            caps: Mutex::new(Value::Null),
            initialized,
            child: Mutex::new(child),
            pid: AtomicU32::new(pid),
            closed: AtomicBool::new(false),
            handler,
        });
        tokio::spawn(Self::reader_loop(client.clone(), BufReader::new(reader)));
        client
    }

    /// Adopta el proceso del adaptador cuando se lanzó aparte (modo servidor TCP).
    pub fn adopt_child(&self, child: Child) {
        self.pid.store(child.id().unwrap_or(0), Ordering::SeqCst);
        *lock(&self.child) = Some(child);
    }

    pub fn capabilities(&self) -> Value {
        lock(&self.caps).clone()
    }

    pub fn set_capabilities(&self, caps: Value) {
        *lock(&self.caps) = caps;
    }

    pub fn supports(&self, cap: &str) -> bool {
        lock(&self.caps)[cap].as_bool().unwrap_or(false)
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Espera al evento `initialized` (el adaptador ya admite breakpoints/configurationDone).
    pub async fn wait_initialized(&self, timeout: Duration) -> bool {
        let mut rx = self.initialized.subscribe();
        tokio::time::timeout(timeout, async {
            loop {
                if *rx.borrow_and_update() {
                    return true;
                }
                if rx.changed().await.is_err() {
                    return false;
                }
            }
        })
        .await
        .unwrap_or(false)
    }

    async fn write(&self, msg: &Value) -> Result<(), String> {
        let mut w = self.writer.lock().await;
        write_message(&mut *w, msg).await.map_err(|e| format!("escritura al adaptador: {e}"))
    }

    /// Envía la petición sin esperar la respuesta (`launch`/`attach` responden tarde en varios adaptadores).
    pub async fn request_async(
        &self,
        command: &str,
        arguments: Value,
    ) -> Result<oneshot::Receiver<Result<Value, String>>, String> {
        if self.is_closed() {
            return Err("el adaptador de depuración ya se cerró".into());
        }
        let seq = self.next_seq.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        lock(&self.pending).insert(seq, tx);
        let msg = json!({ "seq": seq, "type": "request", "command": command, "arguments": arguments });
        if let Err(e) = self.write(&msg).await {
            lock(&self.pending).remove(&seq);
            return Err(e);
        }
        Ok(rx)
    }

    pub async fn request(&self, command: &str, arguments: Value, timeout: Duration) -> Result<Value, String> {
        let rx = self.request_async(command, arguments).await?;
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => Err("el adaptador cerró la conexión".into()),
            Err(_) => Err(format!("tiempo agotado esperando '{command}'")),
        }
    }

    pub async fn req(&self, command: &str, arguments: Value) -> Result<Value, String> {
        self.request(command, arguments, REQUEST_TIMEOUT).await
    }

    /// Responde a una petición inversa del adaptador.
    pub async fn respond(&self, request_seq: i64, command: &str, result: Result<Value, String>) {
        let seq = self.next_seq.fetch_add(1, Ordering::SeqCst);
        let msg = match result {
            Ok(body) => json!({ "seq": seq, "type": "response", "request_seq": request_seq, "success": true, "command": command, "body": body }),
            Err(m) => json!({ "seq": seq, "type": "response", "request_seq": request_seq, "success": false, "command": command, "message": m }),
        };
        let _ = self.write(&msg).await;
    }

    async fn reader_loop<R: AsyncRead + Unpin>(self: Arc<Self>, mut reader: BufReader<R>) {
        loop {
            match read_message(&mut reader).await {
                Ok(Some(msg)) => self.dispatch(msg),
                Ok(None) => break,
                Err(e) => {
                    log::debug!("[dap {}] lectura: {e}", self.id);
                    break;
                }
            }
        }
        self.closed.store(true, Ordering::SeqCst);
        let drained: Vec<_> = lock(&self.pending).drain().collect();
        for (_, tx) in drained {
            let _ = tx.send(Err("el adaptador cerró la conexión".into()));
        }
        (self.handler)(self.clone(), Incoming::Closed);
    }

    fn dispatch(self: &Arc<Self>, msg: Value) {
        match msg["type"].as_str() {
            Some("response") => {
                let Some(seq) = msg["request_seq"].as_i64() else { return };
                let Some(tx) = lock(&self.pending).remove(&seq) else { return };
                let r = if msg["success"].as_bool().unwrap_or(false) { Ok(msg["body"].clone()) } else { Err(error_text(&msg)) };
                let _ = tx.send(r);
            }
            Some("event") => {
                let event = msg["event"].as_str().unwrap_or_default().to_string();
                if event == "initialized" {
                    self.initialized.send_replace(true);
                }
                (self.handler)(self.clone(), Incoming::Event { event, body: msg["body"].clone() });
            }
            Some("request") => {
                let seq = msg["seq"].as_i64().unwrap_or(0);
                let command = msg["command"].as_str().unwrap_or_default().to_string();
                (self.handler)(self.clone(), Incoming::Reverse { seq, command, arguments: msg["arguments"].clone() });
            }
            _ => {}
        }
    }

    /// Cierra el adaptador (y su árbol de procesos) sin esperar.
    pub fn kill(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let pid = self.pid.load(Ordering::SeqCst);
        if pid != 0 {
            kill_tree(pid, Duration::from_millis(300), false);
        }
        if let Some(mut c) = lock(&self.child).take() {
            let _ = c.start_kill();
        }
    }
}
