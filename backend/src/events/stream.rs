use super::*;
use crate::{runtime::ChildGroup, sources, todos::Todos};
use std::{
    collections::{BTreeMap, VecDeque}, io::{BufRead, BufReader, Read}, process::Stdio,
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}, mpsc}, time::Instant,
};

const MAX_WAIT_FACTOR: u32 = 4;

/// How often the process looks for changed streams.
const RELOAD_POLL: Duration = Duration::from_secs(5);
/// How long a stopped stream's `lark-cli` may take to exit on SIGTERM before it is killed.
const STOP_GRACE: Duration = Duration::from_secs(2);

/// One running stream: the workspace, profile and output directory all come from its Feishu connection.
#[derive(Clone, PartialEq)]
struct Spec { domain: String, profile: String, key: String, auth: String, out: std::path::PathBuf }

/// Enabled streams of the enabled Feishu connections in `config/sources.json`.
fn specs(root: &Path) -> Result<Vec<Spec>> {
    let reg = Todos::new(root).registry()?;
    let (_, cols) = sources::load(root, &reg)?;
    Ok(cols.iter().filter(|c| c.kind == "feishu" && c.enabled()).flat_map(|c| {
        sources::feishu_streams(&c.config).iter().filter(|st| st["enabled"] == true).map(|st| Spec {
            domain: c.domain.clone(), profile: s(&c.config["profile"]).trim().into(), key: s(&st["event_key"]),
            auth: st["as"].as_str().unwrap_or("auto").into(), out: root.join(c.out_rel()),
        })
    }).collect())
}

/// Every configured stream as the console lists it (`enabled` = its connection and the stream are both on).
pub fn public_rows(root: &Path, reg: &Domains) -> Vec<Value> {
    let Ok((_, cols)) = sources::load(root, reg) else { return vec![] };
    cols.iter().filter(|c| c.kind == "feishu").flat_map(|c| sources::feishu_streams(&c.config).iter().map(|st| json!({
        "enabled": c.enabled() && st["enabled"] == true, "domain": c.domain, "profile": s(&c.config["profile"]).trim(),
        "event_key": s(&st["event_key"]), "as": st["as"].as_str().unwrap_or("auto"), "note": s(&st["note"]),
    }))).collect()
}

pub fn id(raw: &Value) -> String {
    for c in [&raw["header"]["event_id"], &raw["event_id"], &raw["event"]["message"]["message_id"], &raw["message_id"]] {
        if util::present(c) { return s(c); }
    }
    format!("h:{}", util::sha256(util::spaced_json(raw, true), 16))
}

fn wait_unless(wait: Duration, stopped: &dyn Fn() -> bool) {
    let end = Instant::now() + wait;
    while !stopped() && Instant::now() < end { std::thread::sleep(Duration::from_millis(100).min(wait)); }
}
pub(crate) fn wait_cancelable(seconds: u64) { wait_unless(Duration::from_secs(seconds), &runtime::cancelled); }

/// Stops one worker from outside: its flag, and the child it is blocked reading from.
#[derive(Default)]
struct Stop { flag: AtomicBool, child: Mutex<Option<ChildGroup>> }
impl Stop {
    fn stopped(&self) -> bool { self.flag.load(Ordering::SeqCst) || runtime::cancelled() }
    fn child(&self) -> std::sync::MutexGuard<'_, Option<ChildGroup>> { self.child.lock().unwrap_or_else(|e| e.into_inner()) }
    /// Hands the running child over; one spawned while the worker was being stopped is killed right away.
    fn attach(&self, group: ChildGroup) {
        let mut slot = self.child();
        if self.stopped() { group.kill_force(); }
        *slot = Some(group);
    }
    fn terminate(&self) {
        self.flag.store(true, Ordering::SeqCst);
        if let Some(g) = &*self.child() { g.terminate_graceful(); }
    }
    fn kill(&self) { if let Some(g) = &*self.child() { g.kill_force(); } }
}

fn worker(root: &Path, spec: &Spec, stop: &Stop, tx: &mpsc::SyncSender<(String, Value)>) {
    let mut backoff = 3;
    let wait = |seconds: u64| wait_unless(Duration::from_secs(seconds), &|| stop.stopped());
    while !stop.stopped() {
        let env_map = runtime::environment(root);
        let mut cmd = crate::platform::command("lark-cli", runtime::env_get(&env_map, "PATH"));
        cmd.args(["--profile", &spec.profile, "event", "consume", &spec.key, "--as", &spec.auth])
            .envs(env_map).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        crate::platform::configure_child(&mut cmd);
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                log_warn(root, &format!("Failed to start stream {}: {}", spec.key, redact(&e.to_string(), 160)));
                wait(backoff); backoff = (backoff * 2).min(600); continue;
            }
        };
        let (started, stderr) = (Instant::now(), child.stderr.take().unwrap());
        stop.attach(ChildGroup::track_child(&child));
        let err = std::thread::spawn(move || {
            let (mut r, mut tail, mut buf) = (BufReader::new(stderr), VecDeque::with_capacity(4096), [0; 1024]);
            while let Ok(n) = r.read(&mut buf) {
                if n == 0 { break; }
                tail.extend(&buf[..n]);
                if tail.len() > 4096 { tail.drain(..tail.len() - 4096); }
            }
            String::from_utf8_lossy(&tail.into_iter().collect::<Vec<u8>>()).into_owned()
        });
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        while !stop.stopped() {
            let mut line = String::new();
            match reader.by_ref().take(2 * 1024 * 1024 + 1).read_line(&mut line) { Ok(0) | Err(_) => break, _ => {} }
            // A line that raced the stop belongs to a workspace this stream has just left.
            if stop.stopped() { break; }
            if line.len() > 2 * 1024 * 1024 { log_warn(root, "Feishu event line exceeds 2 MiB; reconnecting"); break; }
            let Ok(raw) = serde_json::from_str::<Value>(line.trim()) else { continue };
            if !raw.is_object() { continue; }
            let record = json!({"received_at": util::iso_now(), "profile": spec.profile, "event_key": spec.key, "event": raw});
            if let Err(e) = util::append_jsonl(&spec.out.join(format!("events-{}.jsonl", date())), std::slice::from_ref(&record)) {
                log_error(root, &format!("Event persistence failed: {}", redact(&e, 160)));
                continue;
            }
            let event = json!({"event_key": spec.key, "received_at": record["received_at"], "id": id(&raw)});
            if tx.try_send((spec.domain.clone(), event)).is_err() {
                log_warn(root, "Feishu pending queue full; event retained in events JSONL");
            }
        }
        drop(child.stdin.take());
        // Killed and untracked before it is reaped, so a later stop never signals a recycled pid.
        drop(stop.child().take());
        let (status, stderr) = (child.wait().ok(), err.join().unwrap_or_default());
        if stop.stopped() { break; }
        if started.elapsed().as_secs() >= 300 { backoff = 3; }
        log_warn(root, &format!("Stream {} exited ({status:?}); retry in {backoff}s. {}", spec.key, redact(&stderr, 240)));
        wait(backoff);
        backoff = (backoff * 2).min(600);
    }
}

fn due(now: Instant, first: Instant, last: Instant, debounce: Duration, max_wait: Duration) -> bool {
    now.duration_since(last) >= debounce || now.duration_since(first) >= max_wait
}

struct Batch { domain: String, items: Vec<Value>, id: String, attempts: u32, next: Instant }

/// Shared debounced batching and 3-attempt webhook dispatch loop for realtime event streams (Feishu & WeCom), until
/// `cancelled`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_batched_loop(
    root: &Path, cfg: &Value, event_kind: &str, label: &str, key_field: &str, dry: bool, cancelled: &dyn Fn() -> bool, rx: &mpsc::Receiver<(String, Value)>,
) {
    let debounce = Duration::from_secs(integer(&cfg["local_debounce_seconds"], 15).max(0) as u64);
    let max_wait = debounce * MAX_WAIT_FACTOR;
    let mut pending: BTreeMap<String, (Vec<Value>, Instant, Instant)> = BTreeMap::new();
    let mut retries: Vec<Batch> = vec![];
    while !cancelled() {
        if let Ok((domain, event)) = rx.recv_timeout(Duration::from_millis(200)) {
            let size: usize = pending.values().map(|(q, _, _)| q.len()).sum::<usize>() + retries.iter().map(|b| b.items.len()).sum::<usize>();
            if size < 500 {
                let now = Instant::now();
                let entry = pending.entry(domain).or_insert((vec![], now, now));
                entry.0.push(event); entry.2 = now;
            } else { log_warn(root, &format!("{label} pending cap reached; event retained in events JSONL")); }
        }
        let now = Instant::now();
        let ready: Vec<_> = pending.iter().filter(|(_, (_, f, l))| due(now, *f, *l, debounce, max_wait)).map(|(d, _)| d.clone()).collect();
        for domain in ready {
            let (items, _, _) = pending.remove(&domain).unwrap();
            let id = event_id(event_kind, &domain, items.iter().map(|v| s(&v["id"])));
            retries.push(Batch { domain, items, id, attempts: 0, next: now });
        }
        let mut waiting = vec![];
        for mut batch in retries {
            if batch.next > now { waiting.push(batch); continue; }
            let keys: BTreeSet<_> = batch.items.iter().map(|v| s(&v[key_field])).collect();
            batch.attempts += 1;
            if webhook(root, cfg, &batch.domain, event_kind, &json!({"event_types": keys, "count": batch.items.len()}), Some(&batch.id), dry) { continue; }
            if batch.attempts >= 3 {
                log_error(root, &format!("{label} notification failed after 3 attempts (domain={}); events retained in JSONL", batch.domain));
                continue;
            }
            batch.next = Instant::now() + debounce.max(Duration::from_secs(30)) * batch.attempts;
            waiting.push(batch);
        }
        retries = waiting;
    }
}

/// Keeps one worker per stream of the current configuration until `cancelled`: every `poll` the resolved list is
/// compared with the running one; workers of dropped or changed streams are stopped (their children gone) before new
/// ones start, unchanged ones are left alone. An unreadable configuration keeps the running streams.
fn supervise(root: &Path, tx: &mpsc::SyncSender<(String, Value)>, poll: Duration, cancelled: &dyn Fn() -> bool) {
    std::thread::scope(|scope| {
        let (mut running, mut unreadable) = (vec![], false);
        while !cancelled() {
            match specs(root) {
                Ok(next) => {
                    if unreadable { log(root, "Feishu stream configuration is readable again"); }
                    unreadable = false;
                    let (keep, gone): (Vec<_>, Vec<_>) = running.into_iter().partition(|(spec, _, _): &(Spec, Arc<Stop>, std::thread::ScopedJoinHandle<()>)| next.contains(spec));
                    running = keep;
                    let (stopped, before) = (gone.len(), running.len());
                    stop_all(gone);
                    for spec in next {
                        if running.iter().any(|(r, _, _)| *r == spec) { continue; }
                        let (stop, tx) = (Arc::new(Stop::default()), tx.clone());
                        let (ctl, own) = (Arc::clone(&stop), spec.clone());
                        running.push((spec, stop, scope.spawn(move || worker(root, &own, &ctl, &tx))));
                    }
                    let started = running.len() - before;
                    if stopped + started > 0 { log(root, &format!("Feishu streams: {} running ({started} started, {stopped} stopped)", running.len())); }
                }
                Err(e) => {
                    if !unreadable { log_warn(root, &format!("Feishu stream configuration is unreadable; keeping {} running stream(s): {}", running.len(), redact(&e, 200))); }
                    unreadable = true;
                }
            }
            wait_unless(poll, cancelled);
        }
        stop_all(running);
    });
}

/// Stops the workers and waits for them: SIGTERM, then SIGKILL after [`STOP_GRACE`].
fn stop_all(workers: Vec<(Spec, Arc<Stop>, std::thread::ScopedJoinHandle<()>)>) {
    for (_, stop, _) in &workers { stop.terminate(); }
    wait_unless(STOP_GRACE, &|| workers.iter().all(|(_, _, h)| h.is_finished()));
    for (_, stop, _) in &workers { stop.kill(); }
    for (_, _, h) in workers { let _ = h.join(); }
}

/// The batching loop and its channel outlive every reload, so events already received are still dispatched.
fn run_until(root: &Path, cfg: &Value, dry: bool, poll: Duration, cancelled: &(dyn Fn() -> bool + Sync)) {
    let (tx, rx) = mpsc::sync_channel(500);
    std::thread::scope(|scope| {
        scope.spawn(move || supervise(root, &tx, poll, cancelled));
        run_batched_loop(root, cfg, "feishu_realtime", "Feishu", "event_key", dry, cancelled, &rx);
    });
}

/// `feishu-stream` mode: runs until cancelled, idling while no stream is configured.
pub fn run(root: &Path, cfg: &Value, dry: bool) -> Result<Value> {
    run_until(root, cfg, dry, RELOAD_POLL, &runtime::cancelled);
    Ok(json!({"ok": true}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sources_doc(ws: &str, enabled: bool, streams: Value) -> Value {
        json!({"version": 2, "connections": [{"id": "corp-feishu", "kind": "feishu", "workspace": ws, "enabled": enabled, "config": {"profile": "corp", "streams": streams}}]})
    }

    #[test]
    fn specs_come_from_enabled_connections_and_event_ids_are_stable() {
        let root = crate::testkit::root_with_domains(json!([{"id": "work", "is_default": true, "inbox_dir": "inbox/w"}]));
        let r = root.path();
        let write = |v: Value| util::write_json(&r.join("config/sources.json"), &v).unwrap();
        assert!(specs(r).unwrap().is_empty());
        let streams = json!([{"event_key": "im.message.receive_v1", "enabled": true}, {"event_key": "im.chat.updated_v1", "as": "bot", "enabled": false}, {"event_key": "vc.note.generated_v1", "as": "user"}]);
        write(sources_doc("work", true, streams.clone()));
        let list = specs(r).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].domain.as_str(), list[0].profile.as_str(), list[0].key.as_str(), list[0].auth.as_str()), ("work", "corp", "im.message.receive_v1", "auto"));
        assert_eq!(list[0].out, r.join("inbox/w/feishu"));
        write(sources_doc("work", false, streams));
        assert!(specs(r).unwrap().is_empty(), "a disabled connection has no streams");
        write(sources_doc("work", true, json!([{"event_key": "Bad Key", "enabled": true}])));
        assert!(specs(r).is_err());
        assert_eq!(id(&json!({"header": {"event_id": "one"}, "message_id": "two"})), "one");
        assert_eq!(id(&json!({"a": 1, "b": 2})), id(&json!({"b": 2, "a": 1})));
    }

    /// Stops the run (and so its children) even when an assertion fails.
    #[cfg(unix)]
    struct Cancel<'a>(&'a AtomicBool);
    #[cfg(unix)]
    impl Drop for Cancel<'_> { fn drop(&mut self) { self.0.store(true, Ordering::SeqCst); } }

    #[cfg(unix)]
    #[test]
    fn a_moved_connection_reloads_its_streams_into_the_new_workspace() {
        let root = crate::testkit::root_with_domains(json!([{"id": "work", "is_default": true}, {"id": "side"}]));
        let r = root.path();
        // The fake CLI ignores SIGTERM on its second start, so the reload has to fall back to SIGKILL once.
        crate::testkit::write_exec_script(&r.join("bin"), "lark-cli", &format!(
            "#!/bin/sh\n[ -f '{0}/pids' ] && [ $(wc -l < '{0}/pids') -eq 1 ] && trap '' TERM\necho $$ >> '{0}/pids'\necho \"$*\" >> '{0}/args'\nn=0\nwhile :; do n=$((n+1)); echo \"{{\\\"event_id\\\":\\\"$$-$n\\\"}}\"; sleep 0.1; done\n", r.display()));
        util::write_json(&r.join("config/runtime.json"), &json!({"extra_path": [r.join("bin").to_string_lossy()]})).unwrap();
        util::write_json(&r.join("config/brain.json"), &json!({"mode": "disabled"})).unwrap();
        let stream = json!([{"event_key": "im.message.receive_v1", "as": "bot", "enabled": true}]);
        let write = |v: Value| util::write_json(&r.join("config/sources.json"), &v).unwrap();
        let pids = || -> Vec<u32> { util::read_text(&r.join("pids")).unwrap().lines().filter_map(|l| l.parse().ok()).collect() };
        let inbox = |ws: &str| util::read_text(&r.join(format!("inbox/{ws}/feishu/events-{}.jsonl", date()))).unwrap().lines().count();
        let log_text = || util::read_text(&r.join("state/events.log")).unwrap();
        let until = |what: &str, ok: &dyn Fn() -> bool| {
            let end = Instant::now() + Duration::from_secs(30);
            while !ok() { assert!(Instant::now() < end, "timed out: {what}\n{}", log_text()); std::thread::sleep(Duration::from_millis(20)); }
        };
        let cancel = AtomicBool::new(false);
        // Steady traffic keeps the batch open: events of the first generation are still pending when the connection moves.
        let cfg = json!({"local_debounce_seconds": 1});
        std::thread::scope(|scope| {
            let cancelled = || cancel.load(Ordering::SeqCst);
            let run = scope.spawn(move || run_until(r, &cfg, false, Duration::from_millis(50), &cancelled));
            let _guard = Cancel(&cancel);
            // No streams: it idles instead of exiting, then picks the first ones up.
            std::thread::sleep(Duration::from_millis(200));
            assert!(!run.is_finished() && pids().is_empty());
            write(sources_doc("work", true, stream.clone()));
            until("first events", &|| inbox("work") > 0);
            assert!(util::read_text(&r.join("args")).unwrap().starts_with("--profile corp event consume im.message.receive_v1 --as bot"));
            // An unreadable configuration keeps the stream running and is logged once.
            // Swapped in whole: a poll that hits a half-written, still empty file would read it as "no streams".
            std::fs::write(r.join("config/sources.broken"), "{ nope").unwrap();
            std::fs::rename(r.join("config/sources.broken"), r.join("config/sources.json")).unwrap();
            until("unreadable config logged", &|| log_text().contains("unreadable"));
            let n = inbox("work");
            until("still streaming", &|| inbox("work") > n + 3);
            assert_eq!((log_text().matches("unreadable").count(), pids().len()), (1, 1));
            // Same streams again (only the file changed): nothing restarts. Then the connection moves.
            write(sources_doc("work", true, stream.clone()));
            until("readable again", &|| log_text().contains("readable again"));
            assert_eq!(pids().len(), 1);
            write(sources_doc("side", true, stream.clone()));
            until("events in the new workspace", &|| inbox("side") > 0);
            let old = inbox("work");
            assert!(pids().len() == 2 && !crate::platform::pid_alive(pids()[0]), "the old child is gone");
            until("more new events", &|| inbox("side") > 3);
            assert_eq!(inbox("work"), old, "nothing lands in the old workspace after the move");
            until("pending events of the old generation dispatched", &|| log_text().contains("domain=work, source=feishu_realtime"));
            // Disabled connection: its (TERM-resistant) child dies, the process keeps polling.
            write(sources_doc("side", false, stream.clone()));
            until("second child gone", &|| !crate::platform::pid_alive(pids()[1]));
            assert!(!run.is_finished());
            write(sources_doc("side", true, stream.clone()));
            until("third child", &|| pids().len() == 3);
            cancel.store(true, Ordering::SeqCst);
            let end = Instant::now() + Duration::from_secs(10);
            while !run.is_finished() { assert!(Instant::now() < end, "cancel stops the run"); std::thread::sleep(Duration::from_millis(20)); }
            assert!(pids().iter().all(|p| !crate::platform::pid_alive(*p)), "no child outlives the run");
        });
    }

    #[test]
    fn steady_traffic_flushes_after_max_wait() {
        let (debounce, first) = (Duration::from_secs(15), Instant::now());
        let max_wait = debounce * MAX_WAIT_FACTOR;
        assert!(due(first + max_wait, first, first + max_wait, debounce, max_wait));
        assert!(!due(first + debounce, first, first + debounce, debounce, max_wait));
        assert!(due(first + debounce, first, first, debounce, max_wait));
    }
}
