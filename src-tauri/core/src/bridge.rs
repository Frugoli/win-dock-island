//! Port of `WslTelemetryBridge` (formerly in the Electron host): keeps one collector process alive,
//! reads its NDJSON stdout, writes JSON commands to its stdin and reconnects when it dies,
//! except when the WSL distro was shut down (then it reports `WslStopped`).

use crate::wsl;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone)]
pub enum BridgeEvent {
    Snapshot(Value),
    WslStopped,
}

#[derive(Debug, Clone)]
pub struct BridgeOptions {
    pub collector_script_path: String,
    pub wsl_distro: String,
    pub poll_interval_sec: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct HookResult {
    pub ok: bool,
    pub message: String,
}

impl HookResult {
    fn err(message: &str) -> Self {
        Self { ok: false, message: message.to_string() }
    }
}

const STDERR_LIMIT: usize = 4096;
const HOOK_TIMEOUT: Duration = Duration::from_secs(8);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

struct Running {
    generation: u64,
    child: Arc<Mutex<Child>>,
    stdin: Option<ChildStdin>,
}

struct State {
    options: BridgeOptions,
    stopped: bool,
    generation: u64,
    /// Bumped to cancel any pending reconnect timer.
    reconnect_token: u64,
    running: Option<Running>,
    pending_hook: Option<mpsc::Sender<HookResult>>,
    /// `request()` calls waiting for the collector's `commandResult` with their `requestId`.
    pending_requests: HashMap<u64, mpsc::Sender<Value>>,
    next_request_id: u64,
}

struct Inner {
    state: Mutex<State>,
    on_event: Box<dyn Fn(BridgeEvent) + Send + Sync>,
}

#[derive(Clone)]
pub struct WslBridge {
    inner: Arc<Inner>,
}

impl WslBridge {
    pub fn new(options: BridgeOptions, on_event: impl Fn(BridgeEvent) + Send + Sync + 'static) -> Self {
        Self {
            inner: Arc::new(Inner {
                state: Mutex::new(State {
                    options,
                    stopped: true,
                    generation: 0,
                    reconnect_token: 0,
                    running: None,
                    pending_hook: None,
                    pending_requests: HashMap::new(),
                    next_request_id: 0,
                }),
                on_event: Box::new(on_event),
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn start(&self) {
        let mut st = self.lock();
        st.stopped = false;
        st.reconnect_token += 1;
        if st.running.is_none() {
            self.spawn_collector(&mut st);
        }
    }

    pub fn restart(&self, wsl_distro: Option<String>, poll_interval_sec: Option<u64>) {
        let mut st = self.lock();
        if let Some(d) = wsl_distro {
            st.options.wsl_distro = d;
        }
        if let Some(p) = poll_interval_sec {
            st.options.poll_interval_sec = p;
        }
        st.reconnect_token += 1;
        Self::kill_running(&mut st);
        if !st.stopped {
            self.spawn_collector(&mut st);
        }
    }

    pub fn stop(&self) {
        let mut st = self.lock();
        st.stopped = true;
        st.reconnect_token += 1;
        Self::kill_running(&mut st);
    }

    pub fn is_connected(&self) -> bool {
        self.lock().running.is_some()
    }

    pub fn refresh_now(&self) {
        self.send_command(&json!({ "cmd": "refresh" }));
    }

    pub fn set_poll_interval(&self, seconds: u64) {
        self.lock().options.poll_interval_sec = seconds;
        self.send_command(&json!({ "cmd": "setInterval", "seconds": seconds }));
    }

    /// Blocking (up to 8s): call it off the UI thread.
    pub fn install_hooks(&self, uninstall: bool) -> HookResult {
        let (tx, rx) = mpsc::channel();
        {
            let mut st = self.lock();
            if st.running.is_none() {
                return HookResult::err("Coletor WSL2 não está conectado no momento.");
            }
            st.pending_hook = Some(tx);
            Self::write_command(&mut st, &json!({ "cmd": "installHooks", "uninstall": uninstall }));
        }
        match rx.recv_timeout(HOOK_TIMEOUT) {
            Ok(res) => res,
            Err(_) => {
                self.lock().pending_hook = None;
                HookResult::err("Tempo esgotado ao instalar hooks no WSL2.")
            }
        }
    }

    /// Blocking (up to 10s): sends a JSON command object with a fresh `requestId` and returns the
    /// collector's `commandResult` for it (`{ ok, message, ... }`). Call it off the UI thread.
    pub fn request(&self, mut payload: Value) -> Value {
        let fail = |message: &str| json!({ "ok": false, "message": message });
        let (tx, rx) = mpsc::channel();
        let id = {
            let mut st = self.lock();
            if st.running.is_none() {
                return fail("Coletor WSL2 não está conectado no momento.");
            }
            let Some(obj) = payload.as_object_mut() else {
                return fail("Comando inválido.");
            };
            st.next_request_id += 1;
            let id = st.next_request_id;
            obj.insert("requestId".into(), json!(id));
            st.pending_requests.insert(id, tx);
            Self::write_command(&mut st, &payload);
            id
        };
        match rx.recv_timeout(REQUEST_TIMEOUT) {
            Ok(res) => res,
            Err(_) => {
                self.lock().pending_requests.remove(&id);
                fail("Sem resposta do coletor WSL2.")
            }
        }
    }

    /// Sends any JSON command line to the collector (used by tests).
    #[doc(hidden)]
    pub fn send_raw_command(&self, payload: &Value) {
        self.send_command(payload);
    }

    fn send_command(&self, payload: &Value) {
        let mut st = self.lock();
        Self::write_command(&mut st, payload);
    }

    fn write_command(st: &mut State, payload: &Value) {
        if let Some(stdin) = st.running.as_mut().and_then(|r| r.stdin.as_mut()) {
            // Broken pipe is ignored: the exit handler takes care of reconnecting.
            let _ = writeln!(stdin, "{payload}").and_then(|_| stdin.flush());
        }
    }

    fn kill_running(st: &mut State) {
        if let Some(mut running) = st.running.take() {
            drop(running.stdin.take()); // EOF on stdin: the collector shuts down on its own
            let child = running.child;
            thread::spawn(move || {
                let mut c = child.lock().unwrap_or_else(|e| e.into_inner());
                let _ = c.kill();
                let _ = c.wait();
            });
        }
    }

    fn schedule_reconnect(&self, delay: Duration) {
        let token = {
            let mut st = self.lock();
            if st.stopped {
                return;
            }
            st.reconnect_token += 1;
            st.reconnect_token
        };
        let me = self.clone();
        thread::spawn(move || {
            thread::sleep(delay);
            let mut st = me.lock();
            if st.reconnect_token == token && !st.stopped && st.running.is_none() {
                me.spawn_collector(&mut st);
            }
        });
    }

    /// If the collector died because the distro was shut down ("DEV - Desligar" runs
    /// `wsl --terminate`), reconnecting would boot it again: report `WslStopped` instead.
    fn handle_unexpected_exit(&self, delay: Duration) {
        if self.lock().stopped {
            return;
        }
        if !cfg!(windows) {
            self.schedule_reconnect(delay);
            return;
        }
        let me = self.clone();
        thread::spawn(move || {
            let distro = me.lock().options.wsl_distro.clone();
            let running = wsl::is_wsl_distro_running(&distro);
            {
                let mut st = me.lock();
                if st.stopped || st.running.is_some() {
                    return;
                }
                if running == Some(false) {
                    st.stopped = true;
                    st.reconnect_token += 1;
                    drop(st);
                    (me.inner.on_event)(BridgeEvent::WslStopped);
                    return;
                }
            }
            me.schedule_reconnect(delay);
        });
    }

    fn build_command(options: &BridgeOptions) -> std::process::Command {
        let poll_ms = options.poll_interval_sec.max(60) * 1000;
        let tz = wsl::validated_time_zone();
        if cfg!(windows) {
            let script = wsl::to_wsl_path(&options.collector_script_path);
            let bash_cmd = wsl::build_bash_cmd(&script, poll_ms, tz.as_deref());
            let mut cmd = wsl::hidden_command("wsl.exe");
            cmd.args(wsl::wsl_args(&options.wsl_distro, &bash_cmd));
            cmd
        } else {
            let node = std::env::var("ISLAND_NODE_BIN").unwrap_or_else(|_| "node".into());
            let mut cmd = std::process::Command::new(node);
            cmd.arg(Path::new(&options.collector_script_path));
            cmd.env("ISLAND_POLL_MS", poll_ms.to_string());
            if let Some(tz) = tz {
                cmd.env("TZ", tz);
            }
            cmd
        }
    }

    fn spawn_collector(&self, st: &mut State) {
        st.generation += 1;
        let generation = st.generation;
        let mut cmd = Self::build_command(&st.options);
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(err) => {
                if !st.stopped {
                    eprintln!("[WslTelemetryBridge] Collector spawn error: {err}");
                }
                let me = self.clone();
                // Runs after the caller releases the lock.
                thread::spawn(move || me.handle_unexpected_exit(Duration::from_secs(5)));
                return;
            }
        };

        #[cfg(windows)]
        crate::job::assign(&child);

        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let child = Arc::new(Mutex::new(child));
        st.running = Some(Running { generation, child: child.clone(), stdin });

        let stderr_tail = Arc::new(Mutex::new(Vec::<u8>::new()));
        let stderr_thread = stderr.map(|mut err| {
            let tail = stderr_tail.clone();
            thread::spawn(move || {
                let mut buf = [0u8; 1024];
                while let Ok(n) = err.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let mut t = tail.lock().unwrap_or_else(|e| e.into_inner());
                    t.extend_from_slice(&buf[..n]);
                    if t.len() > STDERR_LIMIT {
                        let cut = t.len() - STDERR_LIMIT;
                        t.drain(..cut);
                    }
                }
            })
        });

        let me = self.clone();
        thread::spawn(move || {
            if let Some(out) = stdout {
                let mut reader = BufReader::new(out);
                let mut line = Vec::new();
                loop {
                    line.clear();
                    match reader.read_until(b'\n', &mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => me.handle_line(generation, &String::from_utf8_lossy(&line)),
                    }
                }
            }
            let status = wait_without_holding_lock(&child);
            if let Some(t) = stderr_thread {
                let _ = t.join();
            }
            me.handle_exit(generation, status, &stderr_tail);
        });
    }

    fn handle_line(&self, generation: u64, line: &str) {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            return;
        }
        let Ok(msg) = serde_json::from_str::<Value>(trimmed) else { return };
        let mut st = self.lock();
        if st.running.as_ref().map(|r| r.generation) != Some(generation) {
            return; // stale process (restart/stop already replaced it)
        }
        match msg.get("type").and_then(Value::as_str) {
            Some("snapshot") => {
                if let Some(data) = msg.get("data").filter(|d| !d.is_null()) {
                    let data = data.clone();
                    drop(st);
                    (self.inner.on_event)(BridgeEvent::Snapshot(data));
                }
            }
            Some("commandResult") => {
                let waiter = msg.get("requestId").and_then(Value::as_u64).and_then(|id| st.pending_requests.remove(&id));
                if let Some(tx) = waiter {
                    let _ = tx.send(msg);
                }
            }
            Some("hookInstallResult") => {
                if let Some(tx) = st.pending_hook.take() {
                    let ok = msg.get("ok").map(truthy).unwrap_or(false);
                    let message = match msg.get("message") {
                        Some(Value::String(s)) => s.clone(),
                        Some(Value::Null) | None => String::new(),
                        Some(other) => other.to_string(),
                    };
                    let _ = tx.send(HookResult { ok, message });
                }
            }
            _ => {}
        }
    }

    fn handle_exit(&self, generation: u64, status: Option<std::process::ExitStatus>, stderr_tail: &Mutex<Vec<u8>>) {
        {
            let mut st = self.lock();
            if st.running.as_ref().map(|r| r.generation) != Some(generation) {
                return;
            }
            st.running = None;
            // Waiters of the dead process get their answer now instead of at the timeout.
            st.pending_requests.clear();
            let code = status.and_then(|s| s.code());
            if !st.stopped && code != Some(0) {
                let tail = String::from_utf8_lossy(&stderr_tail.lock().unwrap_or_else(|e| e.into_inner()))
                    .trim()
                    .to_string();
                eprintln!(
                    "[WslTelemetryBridge] Collector exited (code={}){}",
                    code.map(|c| c.to_string()).unwrap_or_else(|| "null".into()),
                    if tail.is_empty() { String::new() } else { format!(":\n{tail}") }
                );
            }
        }
        self.handle_unexpected_exit(Duration::from_secs(4));
    }
}

/// stdout reached EOF: poll for the exit status without keeping the lock, so `kill_running`
/// can still kill a process that closed stdout but stays alive. Gives up after 10s and kills it.
fn wait_without_holding_lock(child: &Mutex<Child>) -> Option<std::process::ExitStatus> {
    for _ in 0..200 {
        {
            let mut c = child.lock().unwrap_or_else(|e| e.into_inner());
            match c.try_wait() {
                Ok(Some(status)) => return Some(status),
                Ok(None) => {}
                Err(_) => return None,
            }
        }
        thread::sleep(Duration::from_millis(50));
    }
    let mut c = child.lock().unwrap_or_else(|e| e.into_inner());
    let _ = c.kill();
    c.wait().ok()
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Null => false,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(false),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}
