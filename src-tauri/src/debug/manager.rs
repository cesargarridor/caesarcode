//! Sesiones de depuración: arranque (handshake DAP), puntos de ruptura, control de ejecución y
//! sesiones hijas (js-debug abre una por cada proceso/worker con `startDebugging`).

use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};

use super::adapters::{AdapterSpec, Transport};
use super::client::{DapClient, Handler, Incoming};
use super::{BreakpointStatus, DebugEvent, Emitter, EventSink, ExceptionFilter, FileBreakpoints, SessionInfo, SessionState, SourceBp};
use crate::util::proc::no_window_tokio;

const INIT_TIMEOUT: Duration = Duration::from_secs(30);
const PORT_WAIT: Duration = Duration::from_secs(180);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct Session {
    pub id: String,
    pub parent: Option<String>,
    pub adapter: String,
    pub name: String,
    pub client: Arc<DapClient>,
    state: Mutex<SessionState>,
    last_thread: Mutex<Option<i64>>,
    /// id de breakpoint del adaptador → (ruta, línea pedida).
    bp_ids: Mutex<HashMap<i64, (String, u32)>>,
    /// Servidor TCP del adaptador (las sesiones hijas se conectan al mismo).
    tcp: Option<(String, u16)>,
    exit_code: AtomicI64,
    has_exit_code: AtomicBool,
    /// Servicio de Run lanzado para esta sesión (Java: la app va aparte y se adjunta por JDWP).
    pub service_id: Mutex<Option<String>>,
}

impl Session {
    fn state(&self) -> SessionState {
        *lock(&self.state)
    }
}

/// Datos para arrancar una sesión sobre un cliente ya conectado.
pub struct Begin {
    pub sid: String,
    pub client: Arc<DapClient>,
    pub name: String,
    pub adapter: String,
    pub parent: Option<String>,
    pub tcp: Option<(String, u16)>,
    /// `launch` | `attach`
    pub request: String,
    pub arguments: Value,
    /// Esperar a que este puerto acepte conexiones antes de enviar la petición (Java).
    pub attach_port: Option<u16>,
    pub service_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Control {
    Continue,
    Next,
    StepIn,
    ForceStepIn,
    StepOut,
    Pause,
    RestartFrame,
    StepBack,
}

pub struct DebugManager {
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    emitter: Emitter,
    breakpoints: Mutex<HashMap<String, Vec<SourceBp>>>,
    filters: Mutex<Vec<ExceptionFilter>>,
    /// Punto temporal de «Run to Cursor».
    temp: Mutex<Option<(String, u32)>>,
    seq: AtomicU64,
}

pub fn pick_free_port() -> Result<u16, String> {
    let l = std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    l.local_addr().map(|a| a.port()).map_err(|e| e.to_string())
}

fn basename(p: &str) -> &str {
    p.rsplit(['/', '\\']).next().unwrap_or(p)
}

impl DebugManager {
    pub fn new() -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
            emitter: Emitter::default(),
            breakpoints: Mutex::new(HashMap::new()),
            filters: Mutex::new(Vec::new()),
            temp: Mutex::new(None),
            seq: AtomicU64::new(1),
        }
    }

    pub fn set_sink(&self, sink: EventSink) {
        self.emitter.set(sink);
    }

    fn emit(&self, ev: DebugEvent) {
        self.emitter.emit(ev);
    }

    pub fn new_session_id(&self) -> String {
        format!("dbg{}", self.seq.fetch_add(1, Ordering::SeqCst))
    }

    pub fn infos(&self) -> Vec<SessionInfo> {
        let mut v: Vec<SessionInfo> = lock(&self.sessions)
            .values()
            .map(|s| SessionInfo {
                session_id: s.id.clone(),
                parent_id: s.parent.clone(),
                name: s.name.clone(),
                adapter: s.adapter.clone(),
                state: s.state(),
                capabilities: s.client.capabilities(),
            })
            .collect();
        v.sort_by(|a, b| a.session_id.len().cmp(&b.session_id.len()).then(a.session_id.cmp(&b.session_id)));
        v
    }

    fn get(&self, sid: &str) -> Result<Arc<Session>, String> {
        lock(&self.sessions).get(sid).cloned().ok_or_else(|| format!("no hay sesión de depuración {sid}"))
    }

    fn set_state(&self, s: &Session, state: SessionState, message: Option<String>) {
        *lock(&s.state) = state;
        self.emit(DebugEvent::Session {
            session_id: s.id.clone(),
            parent_id: s.parent.clone(),
            name: s.name.clone(),
            adapter: s.adapter.clone(),
            state,
            message,
            capabilities: s.client.capabilities(),
        });
    }

    fn output(&self, sid: &str, category: &str, text: impl Into<String>) {
        let mut text: String = text.into();
        if !text.ends_with('\n') {
            text.push('\n');
        }
        self.emit(DebugEvent::Output { session_id: sid.into(), category: category.into(), text, path: None, line: None, variables_reference: 0 });
    }

    // ------------------------------------------------------------------ arranque

    /// Lanza el adaptador (stdio o TCP) y devuelve el cliente + el servidor TCP si lo hay.
    pub async fn spawn_adapter(
        self: &Arc<Self>,
        sid: &str,
        spec: &AdapterSpec,
        cwd: &Path,
    ) -> Result<(Arc<DapClient>, Option<(String, u16)>), String> {
        let handler = self.make_handler(sid.to_string());
        match spec.transport {
            Transport::Jdtls => Err("java-debug va dentro de jdtls: hay que resolver su puerto antes de conectar".into()),
            Transport::Connect(port) => {
                let c = DapClient::connect_tcp(sid, "127.0.0.1", port, handler).await?;
                Ok((c, Some(("127.0.0.1".into(), port))))
            }
            Transport::Stdio => {
                let c = DapClient::spawn_stdio(sid, &spec.program, &spec.args, &spec.env, cwd, handler)?;
                Ok((c, None))
            }
            Transport::Tcp => {
                let port = pick_free_port()?;
                let mut cmd = tokio::process::Command::new(&spec.program);
                cmd.args(&spec.args).arg(port.to_string()).arg("127.0.0.1").current_dir(cwd);
                cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
                for (k, v) in &spec.env {
                    cmd.env(k, v);
                }
                no_window_tokio(&mut cmd);
                let mut child = cmd.spawn().map_err(|e| format!("no se pudo arrancar {}: {e}", spec.program.display()))?;
                let mut pipes: Vec<Box<dyn AsyncRead + Send + Unpin>> = Vec::new();
                if let Some(o) = child.stdout.take() {
                    pipes.push(Box::new(o));
                }
                if let Some(e) = child.stderr.take() {
                    pipes.push(Box::new(e));
                }
                for pipe in pipes {
                    let label = sid.to_string();
                    tokio::spawn(async move {
                        let mut lines = BufReader::new(pipe).lines();
                        while let Ok(Some(l)) = lines.next_line().await {
                            log::debug!("[dap {label}] {l}");
                        }
                    });
                }
                let mut last = String::new();
                for _ in 0..100 {
                    match DapClient::connect_tcp(sid, "127.0.0.1", port, handler.clone()).await {
                        Ok(c) => {
                            c.adopt_child(child);
                            return Ok((c, Some(("127.0.0.1".into(), port))));
                        }
                        Err(e) => last = e,
                    }
                    if let Ok(Some(st)) = child.try_wait() {
                        return Err(format!("el adaptador terminó al arrancar ({st})"));
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                let _ = child.start_kill();
                Err(last)
            }
        }
    }

    pub fn make_handler(self: &Arc<Self>, sid: String) -> Handler {
        let weak: Weak<DebugManager> = Arc::downgrade(self);
        Arc::new(move |client, inc| {
            if let Some(m) = weak.upgrade() {
                m.on_incoming(&sid, client, inc);
            }
        })
    }

    fn init_args(adapter: &str) -> Value {
        json!({
            "clientID": "caesarcode", "clientName": "CaesarCode", "adapterID": adapter,
            "pathFormat": "path", "linesStartAt1": true, "columnsStartAt1": true,
            "supportsVariableType": true, "supportsVariablePaging": false,
            "supportsRunInTerminalRequest": false, "supportsStartDebuggingRequest": true,
            "supportsProgressReporting": false, "supportsInvalidatedEvent": false,
            "supportsMemoryReferences": false,
        })
    }

    /// Registra la sesión, hace `initialize` y deja el resto del handshake en segundo plano.
    /// Un error aquí significa que el adaptador no arrancó: no queda nada registrado.
    pub async fn begin(self: &Arc<Self>, b: Begin) -> Result<(), String> {
        let session = Arc::new(Session {
            id: b.sid.clone(),
            parent: b.parent.clone(),
            adapter: b.adapter.clone(),
            name: b.name.clone(),
            client: b.client.clone(),
            state: Mutex::new(SessionState::Starting),
            last_thread: Mutex::new(None),
            bp_ids: Mutex::new(HashMap::new()),
            tcp: b.tcp.clone(),
            exit_code: AtomicI64::new(0),
            has_exit_code: AtomicBool::new(false),
            service_id: Mutex::new(b.service_id.clone()),
        });
        lock(&self.sessions).insert(b.sid.clone(), session.clone());
        self.set_state(&session, SessionState::Starting, None);
        match b.client.req("initialize", Self::init_args(&b.adapter)).await {
            Ok(caps) => b.client.set_capabilities(caps),
            Err(e) => {
                lock(&self.sessions).remove(&b.sid);
                b.client.kill();
                return Err(format!("initialize falló: {e}"));
            }
        }
        let m = self.clone();
        tokio::spawn(async move { m.finish_begin(session, b.request, b.arguments, b.attach_port).await });
        Ok(())
    }

    fn fail_session(self: &Arc<Self>, s: &Arc<Session>, msg: String) {
        self.output(&s.id, "stderr", format!("[CaesarCode] {msg}"));
        let (this, id) = (self.clone(), s.id.clone());
        tokio::spawn(async move { this.finish(&id).await });
    }

    async fn finish_begin(self: Arc<Self>, s: Arc<Session>, request: String, arguments: Value, attach_port: Option<u16>) {
        if let Some(port) = attach_port {
            self.output(&s.id, "console", format!("[CaesarCode] Esperando a que la aplicación abra el puerto de depuración {port}…"));
            let t0 = std::time::Instant::now();
            loop {
                if s.client.is_closed() || !lock(&self.sessions).contains_key(&s.id) {
                    return;
                }
                if tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
                    break;
                }
                if t0.elapsed() > PORT_WAIT {
                    return self.fail_session(&s, format!("la aplicación no abrió el puerto {port} en {} s", PORT_WAIT.as_secs()));
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
        let mut rx = match s.client.request_async(&request, arguments).await {
            Ok(rx) => rx,
            Err(e) => return self.fail_session(&s, format!("{request} falló: {e}")),
        };
        let mut answered = false;
        tokio::select! {
            ok = s.client.wait_initialized(INIT_TIMEOUT) => {
                if !ok {
                    return self.fail_session(&s, "el adaptador no envió «initialized»".into());
                }
            }
            r = &mut rx => {
                match r.unwrap_or_else(|_| Err("el adaptador cerró la conexión".into())) {
                    Err(e) => return self.fail_session(&s, format!("{request} falló: {e}")),
                    Ok(_) => answered = true,
                }
                if !s.client.wait_initialized(INIT_TIMEOUT).await {
                    return self.fail_session(&s, "el adaptador no envió «initialized»".into());
                }
            }
        }
        self.configure(&s).await;
        // `stopped` puede haber llegado ya durante configurationDone: no se pisa.
        if s.state() == SessionState::Starting {
            self.set_state(&s, SessionState::Running, None);
        }
        if !answered {
            // `launch`/`attach` responden tras `configurationDone` en debugpy y js-debug.
            let r = tokio::time::timeout(Duration::from_secs(120), rx).await;
            if let Ok(Ok(Err(e))) = r {
                self.fail_session(&s, format!("{request} falló: {e}"));
            }
        }
    }

    /// Envía puntos de ruptura, filtros de excepción y `configurationDone` a una sesión recién iniciada.
    async fn configure(&self, s: &Arc<Session>) {
        let paths: Vec<String> = lock(&self.breakpoints).keys().cloned().collect();
        for p in paths {
            self.send_breakpoints(s, &p).await;
        }
        self.send_exception_filters(s).await;
        if s.client.supports("supportsConfigurationDoneRequest") {
            if let Err(e) = s.client.req("configurationDone", json!({})).await {
                self.output(&s.id, "stderr", format!("[CaesarCode] configurationDone: {e}"));
            }
        }
    }

    async fn start_child(self: Arc<Self>, parent: Arc<Session>, request: String, config: Value) {
        let Some((host, port)) = parent.tcp.clone() else {
            self.output(&parent.id, "stderr", "[CaesarCode] el adaptador pidió una sesión hija pero no usa TCP");
            return;
        };
        let sid = self.new_session_id();
        let handler = self.make_handler(sid.clone());
        let client = match DapClient::connect_tcp(&sid, &host, port, handler).await {
            Ok(c) => c,
            Err(e) => return self.output(&parent.id, "stderr", format!("[CaesarCode] sesión hija: {e}")),
        };
        let b = Begin {
            sid,
            client,
            name: config["name"].as_str().unwrap_or("child").to_string(),
            adapter: parent.adapter.clone(),
            parent: Some(parent.id.clone()),
            tcp: parent.tcp.clone(),
            request,
            arguments: config,
            attach_port: None,
            service_id: None,
        };
        if let Err(e) = self.begin(b).await {
            self.output(&parent.id, "stderr", format!("[CaesarCode] sesión hija: {e}"));
        }
    }

    // ------------------------------------------------------------------ eventos del adaptador

    fn on_incoming(self: &Arc<Self>, sid: &str, client: Arc<DapClient>, inc: Incoming) {
        match inc {
            Incoming::Closed => {
                let this = self.clone();
                let sid = sid.to_string();
                tokio::spawn(async move { this.finish(&sid).await });
            }
            Incoming::Reverse { seq, command, arguments } => {
                if command == "startDebugging" {
                    let parent = lock(&self.sessions).get(sid).cloned();
                    let this = self.clone();
                    tokio::spawn(async move {
                        client.respond(seq, "startDebugging", Ok(json!({}))).await;
                        if let Some(parent) = parent {
                            let req = arguments["request"].as_str().unwrap_or("launch").to_string();
                            this.start_child(parent, req, arguments["configuration"].clone()).await;
                        }
                    });
                } else {
                    tokio::spawn(async move {
                        client.respond(seq, &command, Err(format!("«{command}» no está soportado por CaesarCode"))).await;
                    });
                }
            }
            Incoming::Event { event, body } => {
                let Some(s) = lock(&self.sessions).get(sid).cloned() else { return };
                self.on_event(&s, &event, &body);
            }
        }
    }

    fn on_event(self: &Arc<Self>, s: &Arc<Session>, event: &str, body: &Value) {
        match event {
            "stopped" => {
                let thread = body["threadId"].as_i64();
                if thread.is_some() {
                    *lock(&s.last_thread) = thread;
                }
                self.set_state(s, SessionState::Stopped, None);
                self.emit(DebugEvent::Stopped {
                    session_id: s.id.clone(),
                    thread_id: thread,
                    reason: body["reason"].as_str().unwrap_or("pause").into(),
                    description: body["description"].as_str().map(Into::into),
                    text: body["text"].as_str().map(Into::into),
                    all_threads_stopped: body["allThreadsStopped"].as_bool().unwrap_or(true),
                });
                if lock(&self.temp).is_some() {
                    let this = self.clone();
                    tokio::spawn(async move { this.clear_temp().await });
                }
            }
            "continued" => {
                *lock(&s.state) = SessionState::Running;
                self.emit(DebugEvent::Continued {
                    session_id: s.id.clone(),
                    thread_id: body["threadId"].as_i64(),
                    all_threads_continued: body["allThreadsContinued"].as_bool().unwrap_or(true),
                });
            }
            "thread" => {
                if let Some(id) = body["threadId"].as_i64() {
                    self.emit(DebugEvent::Thread { session_id: s.id.clone(), thread_id: id, reason: body["reason"].as_str().unwrap_or("started").into() });
                }
            }
            "output" => {
                let cat = body["category"].as_str().unwrap_or("console");
                if cat == "telemetry" {
                    return;
                }
                self.emit(DebugEvent::Output {
                    session_id: s.id.clone(),
                    category: cat.into(),
                    text: body["output"].as_str().unwrap_or_default().into(),
                    path: body["source"]["path"].as_str().map(Into::into),
                    line: body["line"].as_u64().map(|l| l as u32),
                    variables_reference: body["variablesReference"].as_i64().unwrap_or(0),
                });
            }
            "breakpoint" => {
                let b = &body["breakpoint"];
                let known = b["id"].as_i64().and_then(|id| lock(&s.bp_ids).get(&id).cloned());
                if let Some((path, line)) = known {
                    self.emit(DebugEvent::Breakpoint {
                        session_id: s.id.clone(),
                        status: BreakpointStatus {
                            path,
                            line,
                            verified: b["verified"].as_bool().unwrap_or(false),
                            actual_line: b["line"].as_u64().map(|l| l as u32),
                            message: b["message"].as_str().map(Into::into),
                        },
                    });
                }
            }
            "exited" => {
                let code = body["exitCode"].as_i64().unwrap_or(0);
                s.exit_code.store(code, Ordering::SeqCst);
                s.has_exit_code.store(true, Ordering::SeqCst);
                if s.parent.is_none() {
                    self.output(&s.id, "console", format!("\nProceso terminado con código de salida {code}"));
                }
            }
            "terminated" => {
                let (this, id) = (self.clone(), s.id.clone());
                tokio::spawn(async move { this.finish(&id).await });
            }
            _ => {}
        }
    }

    /// Cierra una sesión terminada: `disconnect`, mata el adaptador y avisa una sola vez.
    async fn finish(self: &Arc<Self>, sid: &str) {
        let Some(s) = lock(&self.sessions).remove(sid) else { return };
        if !s.client.is_closed() {
            let _ = s.client.request("disconnect", json!({ "terminateDebuggee": true }), Duration::from_secs(2)).await;
        }
        s.client.kill();
        *lock(&s.state) = SessionState::Terminated;
        let code = s.has_exit_code.load(Ordering::SeqCst).then(|| s.exit_code.load(Ordering::SeqCst));
        self.emit(DebugEvent::Terminated { session_id: s.id.clone(), exit_code: code });
    }

    /// Detiene la sesión (y todo su árbol). Devuelve los servicios de Run que hay que parar.
    pub async fn stop(self: &Arc<Self>, sid: &str) -> Vec<String> {
        let ids = {
            let map = lock(&self.sessions);
            let mut root = sid.to_string();
            while let Some(p) = map.get(&root).and_then(|s| s.parent.clone()) {
                root = p;
            }
            let mut ids = vec![root];
            let mut i = 0;
            while i < ids.len() {
                let cur = ids[i].clone();
                ids.extend(map.values().filter(|s| s.parent.as_deref() == Some(cur.as_str())).map(|s| s.id.clone()));
                i += 1;
            }
            ids
        };
        let mut services = Vec::new();
        for id in ids.iter().rev() {
            let sv = lock(&self.sessions).get(id).and_then(|s| lock(&s.service_id).clone());
            services.extend(sv);
            self.finish(id).await;
        }
        *lock(&self.temp) = None;
        services
    }

    pub async fn stop_all(self: &Arc<Self>) -> Vec<String> {
        let ids: Vec<String> = lock(&self.sessions).keys().cloned().collect();
        let mut out = Vec::new();
        for id in ids {
            out.extend(self.stop(&id).await);
        }
        out
    }

    /// Apagado síncrono al cerrar la app.
    pub fn shutdown(&self) {
        let all: Vec<Arc<Session>> = lock(&self.sessions).drain().map(|(_, s)| s).collect();
        for s in all {
            s.client.kill();
        }
    }

    // ------------------------------------------------------------------ breakpoints

    fn live_sessions(&self) -> Vec<Arc<Session>> {
        lock(&self.sessions).values().filter(|s| s.state() != SessionState::Terminated && !s.client.is_closed()).cloned().collect()
    }

    async fn send_breakpoints(&self, s: &Arc<Session>, path: &str) -> Vec<BreakpointStatus> {
        let mut list = lock(&self.breakpoints).get(path).cloned().unwrap_or_default();
        let temp_line = lock(&self.temp).clone().filter(|(p, _)| p == path).map(|(_, l)| l);
        let mut temp_idx = None;
        if let Some(l) = temp_line {
            if !list.iter().any(|b| b.line == l && b.log_message.is_none()) {
                temp_idx = Some(list.len());
                list.push(SourceBp { line: l, ..Default::default() });
            }
        }
        let args = json!({
            "source": { "path": path, "name": basename(path) },
            "breakpoints": list.iter().map(|b| {
                let mut o = json!({ "line": b.line });
                if let Some(c) = b.condition.as_ref().filter(|c| !c.trim().is_empty()) { o["condition"] = json!(c); }
                if let Some(c) = b.hit_condition.as_ref().filter(|c| !c.trim().is_empty()) { o["hitCondition"] = json!(c); }
                if let Some(c) = b.log_message.as_ref().filter(|c| !c.is_empty()) { o["logMessage"] = json!(c); }
                o
            }).collect::<Vec<_>>(),
            "lines": list.iter().map(|b| b.line).collect::<Vec<_>>(),
            "sourceModified": false,
        });
        let mut out = Vec::new();
        match s.client.req("setBreakpoints", args).await {
            Ok(body) => {
                let arr = body["breakpoints"].as_array().cloned().unwrap_or_default();
                lock(&s.bp_ids).retain(|_, (p, _)| p != path);
                for (i, bp) in list.iter().enumerate() {
                    if Some(i) == temp_idx {
                        continue;
                    }
                    let r = arr.get(i).cloned().unwrap_or(Value::Null);
                    if let Some(id) = r["id"].as_i64() {
                        lock(&s.bp_ids).insert(id, (path.to_string(), bp.line));
                    }
                    out.push(BreakpointStatus {
                        path: path.into(),
                        line: bp.line,
                        verified: r["verified"].as_bool().unwrap_or(false),
                        actual_line: r["line"].as_u64().map(|l| l as u32),
                        message: r["message"].as_str().map(Into::into),
                    });
                }
            }
            Err(e) => {
                for bp in &list {
                    out.push(BreakpointStatus { path: path.into(), line: bp.line, verified: false, actual_line: None, message: Some(e.clone()) });
                }
            }
        }
        for st in &out {
            self.emit(DebugEvent::Breakpoint { session_id: s.id.clone(), status: st.clone() });
        }
        out
    }

    /// Reemplaza los puntos de un archivo y los envía a todas las sesiones vivas.
    pub async fn set_breakpoints(&self, path: &str, bps: Vec<SourceBp>) -> Vec<BreakpointStatus> {
        {
            let mut m = lock(&self.breakpoints);
            if bps.is_empty() {
                m.remove(path);
            } else {
                m.insert(path.to_string(), bps);
            }
        }
        let mut out = Vec::new();
        let mut first = true;
        for s in self.live_sessions() {
            let r = self.send_breakpoints(&s, path).await;
            if first {
                out = r;
                first = false;
            }
        }
        out
    }

    /// Sustituye TODOS los puntos conocidos (arranque de sesión).
    pub fn replace_all_breakpoints(&self, files: Vec<FileBreakpoints>, filters: Vec<ExceptionFilter>) {
        let mut m = lock(&self.breakpoints);
        m.clear();
        for f in files {
            if !f.breakpoints.is_empty() {
                m.insert(f.path, f.breakpoints);
            }
        }
        drop(m);
        *lock(&self.filters) = filters;
    }

    async fn send_exception_filters(&self, s: &Arc<Session>) {
        let mut filters = lock(&self.filters).clone();
        // Un filtro que el adaptador no declara hace fallar toda la petición (debugpy): solo los conocidos.
        if let Some(known) = s.client.capabilities()["exceptionBreakpointFilters"].as_array() {
            filters.retain(|f| known.iter().any(|k| k["filter"] == f.filter.as_str()));
        }
        let mut args = json!({ "filters": filters.iter().map(|f| f.filter.clone()).collect::<Vec<_>>() });
        if s.client.supports("supportsExceptionFilterOptions") && filters.iter().any(|f| f.condition.is_some()) {
            args["filterOptions"] = json!(filters.iter().map(|f| json!({ "filterId": f.filter, "condition": f.condition })).collect::<Vec<_>>());
            args["filters"] = json!([]);
        }
        if let Err(e) = s.client.req("setExceptionBreakpoints", args).await {
            log::debug!("[dap {}] setExceptionBreakpoints: {e}", s.id);
        }
    }

    pub async fn set_exception_filters(&self, filters: Vec<ExceptionFilter>) {
        *lock(&self.filters) = filters;
        for s in self.live_sessions() {
            self.send_exception_filters(&s).await;
        }
    }

    async fn clear_temp(&self) {
        let Some((path, _)) = lock(&self.temp).take() else { return };
        for s in self.live_sessions() {
            self.send_breakpoints(&s, &path).await;
        }
    }

    // ------------------------------------------------------------------ control

    pub async fn call(&self, sid: &str, command: &str, args: Value) -> Result<Value, String> {
        self.get(sid)?.client.req(command, args).await
    }

    pub fn supports(&self, sid: &str, cap: &str) -> bool {
        self.get(sid).map(|s| s.client.supports(cap)).unwrap_or(false)
    }

    async fn thread_for(&self, s: &Arc<Session>, thread: Option<i64>) -> Result<i64, String> {
        let known = thread.or(*lock(&s.last_thread));
        if let Some(t) = known {
            return Ok(t);
        }
        let r = s.client.req("threads", json!({})).await?;
        r["threads"][0]["id"].as_i64().ok_or_else(|| "no hay hilos".to_string())
    }

    pub async fn control(&self, sid: &str, action: Control, thread: Option<i64>, frame: Option<i64>) -> Result<(), String> {
        let s = self.get(sid)?;
        let prev = s.state();
        if action != Control::Pause && prev != SessionState::Stopped {
            return Err("el programa no está detenido".into());
        }
        let tid = self.thread_for(&s, thread).await?;
        let (command, args) = match action {
            Control::Continue => ("continue", json!({ "threadId": tid })),
            Control::Next => ("next", json!({ "threadId": tid })),
            Control::StepOut => ("stepOut", json!({ "threadId": tid })),
            Control::StepBack => {
                if !s.client.supports("supportsStepBack") {
                    return Err("el adaptador no admite retroceder".into());
                }
                ("stepBack", json!({ "threadId": tid }))
            }
            Control::Pause => ("pause", json!({ "threadId": tid })),
            Control::StepIn => ("stepIn", json!({ "threadId": tid })),
            Control::ForceStepIn => {
                let mut args = json!({ "threadId": tid });
                // Con `stepInTargets` se entra en la llamada elegida aunque el adaptador la saltase.
                if let (Some(f), true) = (frame, s.client.supports("supportsStepInTargetsRequest")) {
                    if let Ok(r) = s.client.req("stepInTargets", json!({ "frameId": f })).await {
                        if let Some(id) = r["targets"][0]["id"].as_i64() {
                            args["targetId"] = json!(id);
                        }
                    }
                }
                ("stepIn", args)
            }
            Control::RestartFrame => {
                if !s.client.supports("supportsRestartFrame") {
                    return Err("el adaptador no admite «Drop Frame»".into());
                }
                let f = frame.ok_or("falta el frame")?;
                ("restartFrame", json!({ "frameId": f }))
            }
        };
        let resumes = !matches!(action, Control::Pause | Control::RestartFrame);
        // Se marca «running» ANTES de enviar: el evento `stopped` puede llegar antes que la respuesta.
        if resumes {
            *lock(&s.state) = SessionState::Running;
            self.emit(DebugEvent::Continued { session_id: s.id.clone(), thread_id: Some(tid), all_threads_continued: true });
        }
        if let Err(e) = s.client.req(command, args).await {
            if resumes && s.state() == SessionState::Running {
                self.set_state(&s, SessionState::Stopped, None);
            }
            return Err(e);
        }
        Ok(())
    }

    /// «Run to Cursor»: punto temporal en `path:line` y reanuda.
    pub async fn run_to_cursor(&self, sid: &str, path: &str, line: u32, thread: Option<i64>) -> Result<(), String> {
        let s = self.get(sid)?;
        if s.state() != SessionState::Stopped {
            return Err("el programa no está detenido".into());
        }
        *lock(&self.temp) = Some((path.to_string(), line));
        for x in self.live_sessions() {
            self.send_breakpoints(&x, path).await;
        }
        let r = self.control(sid, Control::Continue, thread, None).await;
        if r.is_err() {
            self.clear_temp().await;
        }
        r
    }
}

impl Default for DebugManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lsp::transport::{read_message, write_message};
    use tokio::io::{duplex, DuplexStream};

    type Log = Arc<Mutex<Vec<(String, Value)>>>;
    type Events = Arc<Mutex<Vec<DebugEvent>>>;

    /// Adaptador DAP falso: responde como lo haría debugpy (launch responde tras configurationDone).
    async fn fake_adapter(r: DuplexStream, mut w: DuplexStream, log: Log) {
        let mut r = BufReader::new(r);
        let mut launch_seq: Option<i64> = None;
        let mut last_lines: Vec<i64> = Vec::new();
        let mut seq = 1000;
        while let Ok(Some(msg)) = read_message(&mut r).await {
            let cmd = msg["command"].as_str().unwrap_or_default().to_string();
            let args = msg["arguments"].clone();
            let rseq = msg["seq"].as_i64().unwrap();
            log.lock().unwrap().push((cmd.clone(), args.clone()));
            let mut out: Vec<Value> = Vec::new();
            let mut ok = |body: Value, out: &mut Vec<Value>| {
                seq += 1;
                out.push(json!({"seq": seq, "type": "response", "request_seq": rseq, "success": true, "command": cmd, "body": body}));
            };
            let ev = |name: &str, body: Value| json!({"seq": 1, "type": "event", "event": name, "body": body});
            match cmd.as_str() {
                "initialize" => ok(json!({"supportsConfigurationDoneRequest": true, "supportsStepInTargetsRequest": true, "supportsRestartFrame": true, "supportsSetVariable": true}), &mut out),
                "launch" => {
                    launch_seq = Some(rseq);
                    out.push(ev("initialized", json!({})));
                }
                "setBreakpoints" => {
                    let bps = args["breakpoints"].as_array().unwrap().clone();
                    last_lines = bps.iter().map(|b| b["line"].as_i64().unwrap()).collect();
                    let resp: Vec<Value> = bps
                        .iter()
                        .enumerate()
                        .map(|(i, b)| {
                            let l = b["line"].as_i64().unwrap();
                            json!({"id": i + 1, "verified": true, "line": if l == 10 { 11 } else { l }})
                        })
                        .collect();
                    ok(json!({ "breakpoints": resp }), &mut out);
                }
                "configurationDone" => {
                    ok(json!({}), &mut out);
                    if let Some(ls) = launch_seq.take() {
                        out.push(json!({"seq": 2, "type": "response", "request_seq": ls, "success": true, "command": "launch", "body": {}}));
                    }
                    out.push(ev("output", json!({"category": "stdout", "output": "hola\n"})));
                    out.push(ev("thread", json!({"reason": "started", "threadId": 1})));
                    out.push(ev("stopped", json!({"reason": "breakpoint", "threadId": 1, "allThreadsStopped": true})));
                }
                "threads" => ok(json!({"threads": [{"id": 1, "name": "MainThread"}]}), &mut out),
                "stackTrace" => ok(json!({"stackFrames": [{"id": 100, "name": "main", "line": 3, "column": 1, "source": {"path": "/w/a.py"}}], "totalFrames": 1}), &mut out),
                "scopes" => ok(json!({"scopes": [{"name": "Locals", "variablesReference": 7, "expensive": false}]}), &mut out),
                "variables" => ok(json!({"variables": [{"name": "x", "value": "1", "type": "int", "variablesReference": 0}]}), &mut out),
                "evaluate" => ok(json!({"result": "42", "variablesReference": 0}), &mut out),
                "setVariable" => ok(json!({"value": "5"}), &mut out),
                "stepInTargets" => ok(json!({"targets": [{"id": 55, "label": "foo()"}]}), &mut out),
                "next" | "stepIn" | "stepOut" => {
                    ok(json!({}), &mut out);
                    out.push(ev("stopped", json!({"reason": "step", "threadId": 1})));
                }
                "continue" => {
                    ok(json!({"allThreadsContinued": true}), &mut out);
                    if last_lines.contains(&30) {
                        out.push(ev("stopped", json!({"reason": "breakpoint", "threadId": 1})));
                    }
                }
                "pause" => {
                    ok(json!({}), &mut out);
                    out.push(ev("stopped", json!({"reason": "pause", "threadId": 1})));
                }
                "disconnect" => {
                    ok(json!({}), &mut out);
                    out.push(ev("terminated", json!({})));
                }
                _ => ok(json!({}), &mut out),
            }
            for m in out {
                if write_message(&mut w, &m).await.is_err() {
                    return;
                }
            }
        }
    }

    async fn wait_until(what: &str, mut f: impl FnMut() -> bool) {
        for _ in 0..300 {
            if f() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("timeout esperando: {what}");
    }

    fn count_stops(ev: &Events) -> usize {
        ev.lock().unwrap().iter().filter(|e| matches!(e, DebugEvent::Stopped { .. })).count()
    }

    fn cmds(log: &Log) -> Vec<String> {
        log.lock().unwrap().iter().map(|(c, _)| c.clone()).collect()
    }

    #[tokio::test]
    async fn full_session_against_fake_adapter() {
        let mgr = Arc::new(DebugManager::new());
        let events: Events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        mgr.set_sink(Box::new(move |e| {
            sink.lock().unwrap().push(e);
            true
        }));
        mgr.replace_all_breakpoints(
            vec![FileBreakpoints {
                path: "/w/a.py".into(),
                breakpoints: vec![
                    SourceBp { line: 10, ..Default::default() },
                    SourceBp { line: 20, condition: Some("x > 1".into()), ..Default::default() },
                    SourceBp { line: 25, log_message: Some("x={x}".into()), ..Default::default() },
                ],
            }],
            vec![ExceptionFilter { filter: "uncaught".into(), condition: None }],
        );
        let (c_r, a_w) = duplex(1 << 16);
        let (a_r, c_w) = duplex(1 << 16);
        let log: Log = Arc::new(Mutex::new(Vec::new()));
        tokio::spawn(fake_adapter(a_r, a_w, log.clone()));
        let client = DapClient::from_io("t1", c_r, c_w, None, mgr.make_handler("t1".into()));
        mgr.begin(Begin {
            sid: "t1".into(),
            client,
            name: "a.py".into(),
            adapter: "python".into(),
            parent: None,
            tcp: None,
            request: "launch".into(),
            arguments: json!({ "program": "/w/a.py" }),
            attach_port: None,
            service_id: None,
        })
        .await
        .unwrap();
        wait_until("primera parada", || count_stops(&events) == 1).await;

        // Orden del handshake DAP.
        assert_eq!(cmds(&log), ["initialize", "launch", "setBreakpoints", "setExceptionBreakpoints", "configurationDone"]);
        let bp_args = log.lock().unwrap()[2].1.clone();
        assert_eq!(bp_args["source"]["path"], "/w/a.py");
        assert_eq!(bp_args["breakpoints"][1]["condition"], "x > 1");
        assert_eq!(bp_args["breakpoints"][2]["logMessage"], "x={x}");
        assert!(bp_args["breakpoints"][0].get("condition").is_none());
        assert_eq!(log.lock().unwrap()[3].1["filters"][0], "uncaught");
        {
            let ev = events.lock().unwrap();
            // El adaptador movió el breakpoint de la 10 a la 11: se informa con la línea pedida.
            assert!(ev.iter().any(|e| matches!(e, DebugEvent::Breakpoint { status, .. } if status.line == 10 && status.actual_line == Some(11) && status.verified)));
            assert!(ev.iter().any(|e| matches!(e, DebugEvent::Output { text, category, .. } if text == "hola\n" && category == "stdout")));
            assert!(ev.iter().any(|e| matches!(e, DebugEvent::Stopped { reason, thread_id: Some(1), .. } if reason == "breakpoint")));
        }
        assert_eq!(mgr.infos()[0].state, SessionState::Stopped);
        assert_eq!(mgr.infos()[0].capabilities["supportsRestartFrame"], true);

        // Inspección.
        assert_eq!(mgr.call("t1", "threads", json!({})).await.unwrap()["threads"][0]["name"], "MainThread");
        assert_eq!(mgr.call("t1", "stackTrace", json!({"threadId": 1})).await.unwrap()["stackFrames"][0]["id"], 100);
        assert_eq!(mgr.call("t1", "variables", json!({"variablesReference": 7})).await.unwrap()["variables"][0]["value"], "1");
        assert_eq!(mgr.call("t1", "evaluate", json!({"expression": "x+41", "frameId": 100})).await.unwrap()["result"], "42");
        assert!(mgr.supports("t1", "supportsSetVariable"));
        assert!(mgr.call("nope", "threads", json!({})).await.is_err());

        // Step Over: marca running antes de enviar y vuelve a parar.
        mgr.control("t1", Control::Next, None, None).await.unwrap();
        wait_until("parada tras step", || count_stops(&events) == 2).await;
        assert!(events.lock().unwrap().iter().any(|e| matches!(e, DebugEvent::Continued { .. })));

        // Force Step Into usa el primer stepInTarget.
        mgr.control("t1", Control::ForceStepIn, None, Some(100)).await.unwrap();
        wait_until("parada tras force step", || count_stops(&events) == 3).await;
        let step_in = log.lock().unwrap().iter().rev().find(|(c, _)| c == "stepIn").unwrap().1.clone();
        assert_eq!(step_in["targetId"], 55);

        // Drop Frame.
        mgr.control("t1", Control::RestartFrame, None, Some(100)).await.unwrap();
        assert_eq!(log.lock().unwrap().last().unwrap().0, "restartFrame");
        assert!(mgr.control("t1", Control::RestartFrame, None, None).await.is_err());

        // Run to Cursor: punto temporal en la 30, reanuda, para ahí y el punto temporal desaparece.
        mgr.run_to_cursor("t1", "/w/a.py", 30, None).await.unwrap();
        wait_until("parada en el cursor", || count_stops(&events) == 4).await;
        wait_until("limpieza del punto temporal", || {
            let l = log.lock().unwrap();
            let sets: Vec<_> = l.iter().filter(|(c, _)| c == "setBreakpoints").collect();
            sets.len() >= 3 && sets.last().unwrap().1["lines"] == json!([10, 20, 25])
        })
        .await;
        {
            let l = log.lock().unwrap();
            let with_temp = l.iter().filter(|(c, a)| c == "setBreakpoints" && a["lines"] == json!([10, 20, 25, 30])).count();
            assert_eq!(with_temp, 1);
        }

        // Continue: el programa corre y los pasos se rechazan hasta la siguiente parada.
        mgr.control("t1", Control::Continue, None, None).await.unwrap();
        assert!(mgr.control("t1", Control::Next, None, None).await.unwrap_err().contains("no está detenido"));
        assert_eq!(mgr.infos()[0].state, SessionState::Running);
        mgr.control("t1", Control::Pause, None, None).await.unwrap();
        wait_until("pausa", || count_stops(&events) == 5).await;

        // Cambiar breakpoints en caliente llega al adaptador.
        let st = mgr.set_breakpoints("/w/b.py", vec![SourceBp { line: 4, ..Default::default() }]).await;
        assert_eq!((st.len(), st[0].line, st[0].verified), (1, 4, true));

        // Stop: disconnect + Terminated una sola vez y sin sesiones.
        let services = mgr.stop("t1").await;
        assert!(services.is_empty());
        assert!(mgr.infos().is_empty());
        let terminated = events.lock().unwrap().iter().filter(|e| matches!(e, DebugEvent::Terminated { .. })).count();
        assert_eq!(terminated, 1);
        assert!(cmds(&log).contains(&"disconnect".to_string()));
    }

    #[tokio::test]
    async fn adapter_that_dies_ends_the_session_and_launch_errors_are_reported() {
        let mgr = Arc::new(DebugManager::new());
        let events: Events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        mgr.set_sink(Box::new(move |e| {
            sink.lock().unwrap().push(e);
            true
        }));
        // initialize correcto y luego el adaptador cierra la conexión.
        let (c_r, a_w) = duplex(1 << 16);
        let (a_r, c_w) = duplex(1 << 16);
        tokio::spawn(async move {
            let mut r = BufReader::new(a_r);
            let mut w = a_w;
            if let Ok(Some(m)) = read_message(&mut r).await {
                let rsp = json!({"seq": 1, "type": "response", "request_seq": m["seq"], "success": true, "command": "initialize", "body": {}});
                write_message(&mut w, &rsp).await.unwrap();
            }
            let _ = read_message(&mut r).await; // launch
            // Respuesta de error a launch.
            let err = json!({"seq": 2, "type": "response", "request_seq": 2, "success": false, "command": "launch", "message": "programa no encontrado"});
            write_message(&mut w, &err).await.unwrap();
        });
        let client = DapClient::from_io("t2", c_r, c_w, None, mgr.make_handler("t2".into()));
        mgr.begin(Begin {
            sid: "t2".into(),
            client,
            name: "x".into(),
            adapter: "python".into(),
            parent: None,
            tcp: None,
            request: "launch".into(),
            arguments: json!({}),
            attach_port: None,
            service_id: None,
        })
        .await
        .unwrap();
        wait_until("terminated", || events.lock().unwrap().iter().any(|e| matches!(e, DebugEvent::Terminated { .. }))).await;
        assert!(events.lock().unwrap().iter().any(|e| matches!(e, DebugEvent::Output { text, category, .. } if category == "stderr" && text.contains("programa no encontrado"))));
        assert!(mgr.infos().is_empty());
    }

    /// Contra un debugpy REAL. `CAESAR_TEST_PYTHON=<python con debugpy> cargo test --lib real_debugpy -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn real_debugpy_session() {
        use crate::debug::launch::{plan_python, LaunchOpts};
        let Some(py) = std::env::var_os("CAESAR_TEST_PYTHON") else { return };
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("prog.py");
        std::fs::write(&script, "def f(n):\n    total = n * 2\n    return total\n\nx = f(21)\nprint('result', x)\n").unwrap();
        let path = script.to_string_lossy().into_owned();
        let mgr = Arc::new(DebugManager::new());
        let events: Events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        mgr.set_sink(Box::new(move |e| {
            sink.lock().unwrap().push(e);
            true
        }));
        mgr.replace_all_breakpoints(
            vec![FileBreakpoints { path: path.clone(), breakpoints: vec![SourceBp { line: 2, ..Default::default() }] }],
            vec![ExceptionFilter { filter: "uncaught".into(), condition: None }],
        );
        let spec = AdapterSpec { program: py.into(), args: vec!["-m".into(), "debugpy.adapter".into()], env: vec![], transport: Transport::Stdio };
        let env = HashMap::new();
        let opts = LaunchOpts { name: "prog.py", cwd: dir.path(), env: &env, stop_on_entry: false, just_my_code: true };
        let plan = plan_python("python prog.py", &opts).unwrap();
        let (client, tcp) = mgr.spawn_adapter("r1", &spec, dir.path()).await.unwrap();
        mgr.begin(Begin {
            sid: "r1".into(),
            client,
            name: "prog.py".into(),
            adapter: "python".into(),
            parent: None,
            tcp,
            request: plan.request.into(),
            arguments: plan.arguments,
            attach_port: None,
            service_id: None,
        })
        .await
        .unwrap();
        wait_until("parada en el breakpoint real", || count_stops(&events) == 1).await;
        let bp = events.lock().unwrap().iter().find_map(|e| if let DebugEvent::Breakpoint { status, .. } = e { Some(status.clone()) } else { None });
        assert!(bp.is_some_and(|b| b.verified && b.line == 2), "breakpoint no verificado");
        let st = mgr.call("r1", "stackTrace", json!({"threadId": 1})).await;
        let thread = events.lock().unwrap().iter().find_map(|e| if let DebugEvent::Stopped { thread_id, .. } = e { *thread_id } else { None }).unwrap();
        let st = st.or(mgr.call("r1", "stackTrace", json!({"threadId": thread})).await).unwrap();
        let frame = st["stackFrames"][0].clone();
        assert_eq!(frame["line"], 2);
        let fid = frame["id"].as_i64().unwrap();
        let scopes = mgr.call("r1", "scopes", json!({"frameId": fid})).await.unwrap();
        let vref = scopes["scopes"][0]["variablesReference"].as_i64().unwrap();
        let vars = mgr.call("r1", "variables", json!({"variablesReference": vref})).await.unwrap();
        let n = vars["variables"].as_array().unwrap().iter().find(|v| v["name"] == "n").unwrap().clone();
        assert_eq!(n["value"], "21");
        assert_eq!(mgr.call("r1", "evaluate", json!({"expression": "n + 1", "frameId": fid, "context": "repl"})).await.unwrap()["result"], "22");
        mgr.call("r1", "setVariable", json!({"variablesReference": vref, "name": "n", "value": "5"})).await.unwrap();
        mgr.control("r1", Control::Next, Some(thread), None).await.unwrap();
        wait_until("step real", || count_stops(&events) == 2).await;
        let st = mgr.call("r1", "stackTrace", json!({"threadId": thread})).await.unwrap();
        assert_eq!(st["stackFrames"][0]["line"], 3);
        mgr.control("r1", Control::Continue, Some(thread), None).await.unwrap();
        wait_until("fin del programa", || events.lock().unwrap().iter().any(|e| matches!(e, DebugEvent::Terminated { .. }))).await;
        let out: String = events.lock().unwrap().iter().filter_map(|e| if let DebugEvent::Output { text, .. } = e { Some(text.clone()) } else { None }).collect();
        assert!(out.contains("result 10"), "salida: {out}");
    }
}
