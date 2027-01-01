//! JSON-RPC over stdio with a process that serves many sessions at once.
use super::{ChildIo, Profile, lock, read_lines};
use crate::{base::{events, runtime, util}, data::records::runner::RUNNER_STRIP_ENV};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    ops::Deref,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, SystemTime},
};

/// A stopped turn usually ends within milliseconds. Past this it is taken for stuck.
const STOP_GRACE: Duration = Duration::from_secs(3);
/// Longest wait for a stuck turn while other sessions still work in the same process.
const STOP_GRACE_SHARED: Duration = Duration::from_secs(15);

pub struct Protocol {
    pub label: &'static str,
    /// Codex leaves the `"jsonrpc"` member out.
    pub jsonrpc: bool,
    /// The session a notification belongs to.
    pub stream_of: fn(&Value) -> Option<&str>,
    /// Reply to a request from the process: an object with `result` or `error`.
    pub answer: fn(&str, &Value) -> Value,
}

pub fn unsupported(method: &str) -> Value {
    json!({ "error": { "code": -32601, "message": format!("Method not supported by client: {method}") } })
}

/// How the process was started. Any difference (CLI update, proxy, other binary) needs a new process.
#[derive(PartialEq)]
pub struct Launch {
    binary: PathBuf,
    stamp: Option<SystemTime>,
    args: Vec<String>,
    env: BTreeMap<String, String>,
    cwd: PathBuf,
}

impl Launch {
    pub fn new(root: &Path, binary: &Path, args: Vec<String>, profile: Profile) -> Self {
        let mut env = runtime::environment(root);
        runtime::strip_env(&mut env, RUNNER_STRIP_ENV);
        for (k, v) in profile.env(root) { runtime::env_set(&mut env, k, v); }
        let stamp = util::canonicalize(binary).ok().and_then(|p| p.metadata().ok()).and_then(|m| m.modified().ok());
        Self { binary: binary.to_path_buf(), stamp, args, env, cwd: root.to_path_buf() }
    }

    pub fn env(&mut self, key: &str, value: &str) { runtime::env_set(&mut self.env, key, value.into()); }

    fn command(&self) -> Command {
        let mut cmd = crate::base::platform::command(&self.binary.to_string_lossy(), runtime::env_get(&self.env, "PATH"));
        cmd.args(&self.args).current_dir(&self.cwd).env_clear().envs(&self.env);
        cmd
    }
}

#[derive(Debug)]
pub enum RpcError {
    /// The process answered with an error and goes on working.
    Rejected(String),
    /// No answer: timeout, broken pipe or a dead process.
    Lost(String),
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self { Self::Rejected(m) | Self::Lost(m) => f.write_str(m) }
    }
}

struct State {
    alive: bool,
    /// Replaced by a newer process: ends with its last turn.
    retired: bool,
    turns: usize,
    pending: HashMap<u64, mpsc::Sender<Value>>,
    streams: HashMap<String, mpsc::Sender<Value>>,
}

/// `T` holds what one runner keeps per process.
pub struct RpcClient<T> {
    protocol: &'static Protocol,
    launch: Launch,
    io: Arc<ChildIo>,
    next_id: AtomicU64,
    state: Mutex<State>,
    pub ext: T,
}

impl<T: Default + Send + Sync + 'static> RpcClient<T> {
    fn spawn(protocol: &'static Protocol, launch: Launch) -> Result<Arc<Self>, String> {
        let (io, stdout) = ChildIo::spawn(launch.command(), protocol.label)?;
        let state = State { alive: true, retired: false, turns: 0, pending: HashMap::new(), streams: HashMap::new() };
        let client = Arc::new(Self { protocol, launch, io, next_id: AtomicU64::new(1), state: Mutex::new(state), ext: T::default() });
        let (on_line, on_end) = (Arc::clone(&client), Arc::clone(&client));
        let reading = read_lines(stdout, format!("{} reader", protocol.label), move |line| {
            if let Ok(doc) = serde_json::from_str::<Value>(line.trim()) { on_line.dispatch(doc); }
        }, move || on_end.close());
        if let Err(e) = reading {
            client.shutdown();
            return Err(e);
        }
        Ok(client)
    }

    fn dispatch(&self, doc: Value) {
        let has_id = doc.get("id").is_some_and(|v| !v.is_null());
        match (doc["method"].as_str(), has_id) {
            (None, _) => {
                let waiting = doc["id"].as_u64().and_then(|id| lock(&self.state).pending.remove(&id));
                if let Some(tx) = waiting { let _ = tx.send(doc); }
            }
            (Some(method), true) => {
                let mut reply = (self.protocol.answer)(method, &doc["params"]);
                reply["id"] = doc["id"].clone();
                let _ = self.send(reply);
            }
            (Some(_), false) => {
                let tx = (self.protocol.stream_of)(&doc["params"]).and_then(|id| lock(&self.state).streams.get(id).cloned());
                if let Some(tx) = tx { let _ = tx.send(doc); }
            }
        }
    }

    fn send(&self, mut doc: Value) -> Result<(), String> {
        if self.protocol.jsonrpc { doc["jsonrpc"] = json!("2.0"); }
        self.io.write_line(&doc.to_string())
    }

    pub fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        let mut doc = json!({ "method": method });
        if !params.is_null() { doc["params"] = params; }
        self.send(doc)
    }

    /// Sends a request; its answer arrives on the receiver, which disconnects when the process ends.
    pub fn start(&self, method: &str, params: Value) -> Result<(u64, mpsc::Receiver<Value>), RpcError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        {
            let mut st = lock(&self.state);
            if !st.alive { return Err(RpcError::Lost(format!("{} is not running", self.protocol.label))); }
            st.pending.insert(id, tx);
        }
        self.send(json!({ "id": id, "method": method, "params": params })).map_err(|e| {
            self.close();
            RpcError::Lost(e)
        })?;
        Ok((id, rx))
    }

    pub fn call(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, RpcError> {
        let (id, rx) = self.start(method, params)?;
        match rx.recv_timeout(timeout) {
            Ok(mut doc) if doc["error"].is_null() => Ok(doc["result"].take()),
            Ok(doc) => {
                let e = &doc["error"];
                Err(RpcError::Rejected(format!("{method} failed ({}): {}", e["code"], e["message"].as_str().unwrap_or("unknown error"))))
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                lock(&self.state).pending.remove(&id);
                Err(RpcError::Lost(format!("{method} timed out after {}s", timeout.as_secs())))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let tail = events::redact(self.io.stderr_tail().trim(), 240);
                Err(RpcError::Lost(format!("{method}: {} exited unexpectedly {tail}", self.protocol.label).trim_end().to_string()))
            }
        }
    }

    pub fn open_stream(&self, session: &str) -> mpsc::Receiver<Value> {
        let (tx, rx) = mpsc::channel();
        let mut st = lock(&self.state);
        // Without a sender the receiver reports the dead process at once.
        if st.alive { st.streams.insert(session.to_string(), tx); }
        rx
    }

    pub fn close_stream(&self, session: &str) { lock(&self.state).streams.remove(session); }

    fn close(&self) {
        let mut st = lock(&self.state);
        st.alive = false;
        st.pending.clear();
        st.streams.clear();
    }

    pub fn shutdown(&self) {
        self.close();
        self.io.shutdown();
    }

    fn retire(&self) {
        let idle = {
            let mut st = lock(&self.state);
            st.retired = true;
            st.turns == 0
        };
        if idle { self.shutdown(); }
    }
}

/// Keeps the process alive for one turn.
pub struct Lease<T: Default + Send + Sync + 'static>(Arc<RpcClient<T>>);

impl<T: Default + Send + Sync + 'static> Lease<T> {
    fn take(client: &Arc<RpcClient<T>>) -> Option<Self> {
        let mut st = lock(&client.state);
        if !st.alive || st.retired { return None; }
        st.turns += 1;
        Some(Self(Arc::clone(client)))
    }

    /// The next turn starts a new process (new login, broken state); turns still running here may finish.
    pub fn retire(&self) { lock(&self.0.state).retired = true; }

    /// Call while a stopped turn has not ended. Ends the process once waiting is pointless and returns true: a turn the
    /// owner stopped must not go on editing files, even if that breaks off other turns in the same process.
    pub fn end_if_stuck(&self, waited: Duration) -> bool {
        let alone = lock(&self.0.state).turns <= 1;
        let stuck = waited >= if alone { STOP_GRACE } else { STOP_GRACE_SHARED };
        if stuck {
            events::eprint("warn", &format!("{}: a stopped turn did not end, restarting the process", self.0.protocol.label));
            self.0.shutdown();
        }
        stuck
    }
}

impl<T: Default + Send + Sync + 'static> Deref for Lease<T> {
    type Target = RpcClient<T>;
    fn deref(&self) -> &RpcClient<T> { &self.0 }
}

impl<T: Default + Send + Sync + 'static> Drop for Lease<T> {
    fn drop(&mut self) {
        let last = {
            let mut st = lock(&self.0.state);
            st.turns -= 1;
            st.retired && st.turns == 0
        };
        if last { self.0.shutdown(); }
    }
}

/// The current process of one [`Profile`].
pub struct Slot<T>(Mutex<Option<Arc<RpcClient<T>>>>);

impl<T: Default + Send + Sync + 'static> Slot<T> {
    #[allow(clippy::new_without_default)]
    pub const fn new() -> Self { Self(Mutex::new(None)) }

    /// Reuses the running process or starts one; callers that come while it starts wait for it.
    pub fn lease(&self, protocol: &'static Protocol, launch: Launch, init: fn(&RpcClient<T>) -> Result<(), RpcError>) -> Result<Lease<T>, String> {
        let mut current = lock(&self.0);
        if let Some(lease) = current.as_ref().filter(|c| c.launch == launch).and_then(Lease::take) { return Ok(lease); }
        if let Some(old) = current.take() { old.retire(); }
        let client = RpcClient::spawn(protocol, launch)?;
        if let Err(e) = init(&client) {
            client.shutdown();
            return Err(e.to_string());
        }
        let lease = Lease::take(&client).ok_or_else(|| format!("{} ended during start", protocol.label))?;
        *current = Some(client);
        Ok(lease)
    }

    /// The running process, without starting one or waiting for one that starts.
    pub fn running(&self) -> Option<Lease<T>> { self.0.try_lock().ok()?.as_ref().and_then(Lease::take) }

    #[cfg(test)]
    pub fn shutdown(&self) {
        if let Some(client) = lock(&self.0).take() { client.shutdown(); }
    }
}
