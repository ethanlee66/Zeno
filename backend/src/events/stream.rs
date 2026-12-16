use super::*;
use crate::{runtime::ChildGroup, todos::Todos};
use std::{collections::{BTreeMap, VecDeque}, io::{BufRead, BufReader, Read}, process::Stdio, sync::mpsc, time::Instant};

const MAX_WAIT_FACTOR: u32 = 4;

#[derive(Clone)]
struct Spec { domain: String, profile: String, key: String, auth: String, out: std::path::PathBuf }

fn specs(root: &Path, cfg: &Value) -> Result<Vec<Spec>> {
    let reg = Todos::new(root).registry()?;
    array(&cfg["feishu_streams"]).iter().filter(|v| v["enabled"] == true).enumerate().map(|(i, spec)| {
        let domain = reg.resolve(spec["domain"].as_str().unwrap_or("")).ok_or_else(|| format!("feishu_streams[{i}]: missing or unknown domain"))?;
        let out = root.join(&reg.domains.iter().find(|d| d.id == domain).unwrap().inbox).join("feishu");
        let (profile, key) = (s(&spec["profile"]), s(&spec["event_key"]));
        if profile.is_empty() || key.is_empty() { return Err(format!("feishu_streams[{i}]: profile and event_key required")); }
        Ok(Spec { domain, profile, key, auth: spec["as"].as_str().unwrap_or("auto").into(), out })
    }).collect()
}

pub fn id(raw: &Value) -> String {
    for c in [&raw["header"]["event_id"], &raw["event_id"], &raw["event"]["message"]["message_id"], &raw["message_id"]] {
        if util::present(c) { return s(c); }
    }
    format!("h:{}", util::sha256(util::spaced_json(raw, true), 16))
}

pub(crate) fn wait_cancelable(seconds: u64) {
    let end = Instant::now() + Duration::from_secs(seconds);
    while !runtime::cancelled() && Instant::now() < end { std::thread::sleep(Duration::from_millis(100)); }
}

fn worker(root: &Path, spec: &Spec, tx: &mpsc::SyncSender<(String, Value)>) {
    let mut backoff = 3;
    while !runtime::cancelled() {
        let env_map = runtime::environment(root);
        let mut cmd = crate::platform::command("lark-cli", env_map.get("PATH").map(String::as_str));
        cmd.args(["--profile", &spec.profile, "event", "consume", &spec.key, "--as", &spec.auth])
            .envs(env_map).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        crate::platform::configure_child(&mut cmd);
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                log(root, &format!("Failed to start stream {}: {}", spec.key, redact(&e.to_string(), 160)));
                wait_cancelable(backoff); backoff = (backoff * 2).min(600); continue;
            }
        };
        let (group, started, stderr) = (ChildGroup::track_child(&child), Instant::now(), child.stderr.take().unwrap());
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
        while !runtime::cancelled() {
            let mut line = String::new();
            match reader.by_ref().take(2 * 1024 * 1024 + 1).read_line(&mut line) { Ok(0) | Err(_) => break, _ => {} }
            if line.len() > 2 * 1024 * 1024 { log(root, "Feishu event line exceeds 2 MiB; reconnecting"); break; }
            let Ok(raw) = serde_json::from_str::<Value>(line.trim()) else { continue };
            if !raw.is_object() { continue; }
            let record = json!({"received_at": util::iso_now(), "profile": spec.profile, "event_key": spec.key, "event": raw});
            if let Err(e) = util::append_jsonl(&spec.out.join(format!("events-{}.jsonl", date())), std::slice::from_ref(&record)) {
                log(root, &format!("Event persistence failed: {}", redact(&e, 160)));
                continue;
            }
            let event = json!({"event_key": spec.key, "received_at": record["received_at"], "id": id(&raw)});
            if tx.try_send((spec.domain.clone(), event)).is_err() {
                log(root, "Feishu pending queue full; event retained in events JSONL");
            }
        }
        drop(child.stdin.take());
        drop(group);
        let (status, stderr) = (child.wait().ok(), err.join().unwrap_or_default());
        if runtime::cancelled() { break; }
        if started.elapsed().as_secs() >= 300 { backoff = 3; }
        log(root, &format!("Stream {} exited ({status:?}); retry in {backoff}s. {}", spec.key, redact(&stderr, 240)));
        wait_cancelable(backoff);
        backoff = (backoff * 2).min(600);
    }
}

fn due(now: Instant, first: Instant, last: Instant, debounce: Duration, max_wait: Duration) -> bool {
    now.duration_since(last) >= debounce || now.duration_since(first) >= max_wait
}

struct Batch { domain: String, items: Vec<Value>, id: String, attempts: u32, next: Instant }

/// Shared debounced batching and 3-attempt webhook dispatch loop for realtime event streams (Feishu & WeCom).
pub(crate) fn run_batched_loop(
    root: &Path, cfg: &Value, event_kind: &str, label: &str, key_field: &str, dry: bool, rx: &mpsc::Receiver<(String, Value)>,
) {
    let debounce = Duration::from_secs(integer(&cfg["local_debounce_seconds"], 15).max(0) as u64);
    let max_wait = debounce * MAX_WAIT_FACTOR;
    let mut pending: BTreeMap<String, (Vec<Value>, Instant, Instant)> = BTreeMap::new();
    let mut retries: Vec<Batch> = vec![];
    while !runtime::cancelled() {
        if let Ok((domain, event)) = rx.recv_timeout(Duration::from_millis(200)) {
            let size: usize = pending.values().map(|(q, _, _)| q.len()).sum::<usize>() + retries.iter().map(|b| b.items.len()).sum::<usize>();
            if size < 500 {
                let now = Instant::now();
                let entry = pending.entry(domain).or_insert((vec![], now, now));
                entry.0.push(event); entry.2 = now;
            } else { log(root, &format!("{label} pending cap reached; event retained in events JSONL")); }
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
                log(root, &format!("{label} notification failed after 3 attempts (domain={}); events retained in JSONL", batch.domain));
                continue;
            }
            batch.next = Instant::now() + debounce.max(Duration::from_secs(30)) * batch.attempts;
            waiting.push(batch);
        }
        retries = waiting;
    }
}

pub fn run(root: &Path, cfg: &Value, dry: bool) -> Result<Value> {
    let specs = specs(root, cfg)?;
    if specs.is_empty() { return Ok(json!({"ok": true, "streams": 0})); }
    let (tx, rx) = mpsc::sync_channel(500);
    std::thread::scope(|scope| {
        for spec in &specs { let tx = tx.clone(); scope.spawn(move || worker(root, spec, &tx)); }
        run_batched_loop(root, cfg, "feishu_realtime", "Feishu", "event_key", dry, &rx);
    });
    Ok(json!({"ok": true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stream_domain_is_required_and_event_ids_are_stable() {
        let root = tempfile::tempdir().unwrap();
        assert!(specs(root.path(), &json!({"feishu_streams": [{"enabled": true, "profile": "x", "event_key": "message"}]})).is_err());
        assert_eq!(id(&json!({"header": {"event_id": "one"}, "message_id": "two"})), "one");
        assert_eq!(id(&json!({"a": 1, "b": 2})), id(&json!({"b": 2, "a": 1})));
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
