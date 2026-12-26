//! File-backed message service. Only read operations are exposed on this boundary.
use crate::{
    Index, Message,
    config::{self, Domain, Domains, Rules},
    files::{Files, Signature, signature},
    timestamps,
};
use serde_json::{Value, json};
use std::{collections::{HashMap, HashSet, VecDeque}, path::{Path, PathBuf}};

#[derive(Debug)]
pub enum StoreError { Request, Read, Json, Config { field: String, message: String }, UnsupportedRule, UnsupportedData }

impl StoreError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Request => "invalid_request", Self::Read => "read_error", Self::Json => "invalid_json",
            Self::Config { .. } => "invalid_config", Self::UnsupportedRule => "unsupported_rule",
            Self::UnsupportedData => "unsupported_data",
        }
    }
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self { Self::Config { message, .. } => f.write_str(message), other => f.write_str(other.code()) }
    }
}

pub enum Operation { All, Lookup { domain: String, id: String } }
pub struct Request { pub day: String, pub days: usize, pub operation: Operation }

struct Record { value: Value, time_us: i64 }
type Stamps = Vec<(PathBuf, Option<Signature>)>;
type Key = (String, usize);

struct Snapshot {
    stamps: Stamps, rows: Vec<Value>, wechat: Vec<Value>,
    feishu: HashMap<String, Vec<Value>>, index: Index,
}

impl Snapshot {
    fn query(&self, query: Operation) -> Value {
        let mut res = json!({"status": "ok", "message": null, "rows": []});
        let pick = |ids: Vec<usize>| Value::Array(ids.into_iter().map(|i| self.rows[i].clone()).collect());
        match query {
            Operation::All => res["rows"] = json!(self.rows),
            Operation::Lookup { domain, id } => {
                let r = self.index.lookup(&domain, &id);
                res["status"] = json!(r.status);
                res["message"] = r.index.map_or(Value::Null, |i| self.rows[i].clone());
                res["rows"] = pick(r.indices);
            }
        }
        res
    }
}

fn stamps(paths: impl IntoIterator<Item = PathBuf>) -> Result<Stamps, StoreError> {
    paths.into_iter().map(|p| Ok((p.clone(), signature(&p)?))).collect()
}
fn str_field(v: &Value, key: &str) -> String { v[key].as_str().unwrap_or("").to_string() }

fn tag(mut value: Value, channel: &str, domain: Option<&Domain>, min_us: i64) -> Result<Record, StoreError> {
    let dt = timestamps::parse(&value[if channel == "wechat" { "timestamp" } else { "create_time" }]);
    let obj = value.as_object_mut().ok_or(StoreError::UnsupportedData)?;
    obj.remove("_resolved_domain");
    obj.insert("_channel".into(), json!(channel));
    obj.insert("_dt".into(), dt.as_ref().map_or(Value::Null, |d| json!(d.iso)));
    if let Some(d) = domain {
        obj.insert("_feishu_dir".into(), json!(d.inbox_key));
        obj.insert("_feishu_domain".into(), json!(d.id));
    }
    Ok(Record { value, time_us: dt.map_or(min_us, |d| d.micros) })
}

fn read_wechat(root: &Path, dates: &[String], files: &mut Files, rules: &Rules, min_us: i64) -> Result<Vec<Record>, StoreError> {
    let (mut rows, mut seen, mut chats) = (Vec::new(), HashSet::new(), HashMap::new());
    for day in dates {
        for v in files.read(&root.join(format!("inbox/wechat/processed-{day}.jsonl")))?.as_array().into_iter().flatten() {
            let mid = str_field(v, "id");
            if mid.is_empty() || !seen.insert(mid) { continue; }
            let chat = str_field(v, "chat_name");
            let rule = match chats.get(&chat) {
                Some(r) => r,
                None => { let r = rules.domain(&chat)?; chats.entry(chat).or_insert(r) }
            };
            let mut row = tag(v.clone(), "wechat", None, min_us)?;
            row.value["_rule_domain"] = json!(rule);
            rows.push(row);
        }
    }
    Ok(rows)
}

fn read_feishu(root: &Path, dates: &[String], domain: &Domain, files: &mut Files, min_us: i64) -> Result<Vec<Record>, StoreError> {
    let base = root.join(&domain.inbox).join("feishu");
    let latest = match files.read(&base.join("latest.json")) {
        Ok(raw) => raw,
        Err(StoreError::Json | StoreError::Read) => std::sync::Arc::new(Value::Null),
        Err(e) => return Err(e),
    };
    let (mut rows, mut seen) = (Vec::new(), HashSet::new());
    let mut append = |v: &Value| -> Result<(), StoreError> {
        if !v.is_object() { return Ok(()); }
        let mid = str_field(v, "id");
        if !mid.is_empty() && seen.insert(mid) { rows.push(tag(v.clone(), "feishu", Some(domain), min_us)?); }
        Ok(())
    };
    for key in ["window_messages", "new_messages"] {
        if !latest[key].is_null() && !latest[key].is_array() { return Err(StoreError::UnsupportedData); }
        for v in latest[key].as_array().into_iter().flatten() { append(v)?; }
    }
    for day in dates {
        for v in files.read(&base.join(format!("{day}.jsonl")))?.as_array().into_iter().flatten() { append(v)?; }
    }
    let mut self_ids = crate::sync::feishu::known_self_open_ids(root);
    for r in &rows {
        if r.value["direction"] == "out" {
            let sid = str_field(&r.value, "sender_id");
            if !sid.is_empty() { self_ids.insert(sid); }
        }
    }
    let mut peers = crate::sync::feishu::cached_p2p_peers(root);
    for r in &rows {
        if str_field(&r.value, "chat_type").eq_ignore_ascii_case("p2p") && r.value["direction"] == "in" {
            let sid = str_field(&r.value, "sender_id");
            if !sid.is_empty() && self_ids.contains(&sid) { continue; }
            let (cid, snd) = (str_field(&r.value, "chat_id"), str_field(&r.value, "sender"));
            if !cid.is_empty() && crate::sync::feishu::is_human_peer_name(&snd) {
                peers.entry(cid).or_insert(snd);
            }
        }
    }
    for r in &mut rows {
        let (cid, cname) = (str_field(&r.value, "chat_id"), str_field(&r.value, "chat_name"));
        if cname.is_empty() || (!cid.is_empty() && cname == cid) || crate::sync::feishu::is_raw_chat_id(&cname) {
            if let Some(peer) = peers.get(&cid) {
                r.value["chat_name"] = json!(peer);
            } else if crate::sync::feishu::is_raw_chat_id(&cname) {
                r.value["chat_name"] = json!("");
            }
        }
    }
    Ok(rows)
}

pub struct Store {
    root: PathBuf, files: Files, snapshots: HashMap<Key, Snapshot>,
    recent: VecDeque<Key>, pub builds: u64,
}

impl Store {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into(), files: Files::default(), snapshots: HashMap::new(), recent: VecDeque::new(), builds: 0 }
    }

    fn build(&mut self, day: &str, days: usize) -> Result<Snapshot, StoreError> {
        let root = self.root.clone();
        let mut paths: Vec<_> = config::WATCHED.iter().map(|p| root.join(p)).collect();
        paths.push(config::policy_path(&root, &mut self.files));
        let (cfg_len, cfg_before) = (paths.len(), stamps(paths.clone())?);
        let (reg, rules, dates, min_us) = (
            Domains::load(&root, &mut self.files)?, Rules::load(&root, &mut self.files)?,
            timestamps::dates(day, days)?, timestamps::minimum_micros(),
        );
        paths.extend(dates.iter().map(|d| root.join(format!("inbox/wechat/processed-{d}.jsonl"))));
        for d in &reg.domains {
            let base = root.join(&d.inbox).join("feishu");
            paths.push(base.join("latest.json"));
            paths.extend(dates.iter().map(|day| base.join(format!("{day}.jsonl"))));
        }
        let before = stamps(paths.clone())?;
        let wx = read_wechat(&root, &dates, &mut self.files, &rules, min_us)?;
        let wechat = wx.iter().map(|r| r.value.clone()).collect();
        let mut retained: Vec<Record> = wx.into_iter().filter_map(|mut r| {
            let rule = r.value["_rule_domain"].as_str()?;
            let src = if rule.is_empty() { str_field(&r.value, "domain") } else { rule.into() };
            r.value["_resolved_domain"] = json!(reg.resolve(&src)?);
            Some(r)
        }).collect();
        let mut feishu = HashMap::new();
        for d in &reg.domains {
            let owner = reg.domains.iter().find(|x| x.inbox_key == d.inbox_key).unwrap();
            let recs = read_feishu(&root, &dates, owner, &mut self.files, min_us)?;
            feishu.insert(d.inbox_key.clone(), recs.iter().map(|r| r.value.clone()).collect());
            retained.extend(recs.into_iter().map(|mut r| { r.value["_resolved_domain"] = json!(owner.id); r }));
        }
        let metadata = retained.iter().map(|r| {
            let ch = str_field(&r.value, "_channel");
            let mut chat = str_field(&r.value, if ch == "wechat" { "chat_username" } else { "chat_id" });
            if chat.is_empty() { chat = str_field(&r.value, "chat_name"); }
            Message { id: str_field(&r.value, "id"), domain: str_field(&r.value, "_resolved_domain"), chat: format!("{ch}:{chat}"), channel: ch, time_us: r.time_us }
        }).collect();
        self.builds += 1;
        let stable = cfg_before == before[..cfg_len] && before == stamps(paths)?;
        Ok(Snapshot { stamps: if stable { before } else { vec![] }, rows: retained.into_iter().map(|r| r.value).collect(), wechat, feishu, index: Index::new(metadata) })
    }

    pub fn handle(&mut self, request: Request) -> Value { self.query(request).unwrap_or_else(|e| json!({"status": e.code()})) }

    fn ensure_snapshot(&mut self, day: String, days: usize) -> Result<Key, StoreError> {
        let key = (day, days.clamp(1, 366));
        let hit = match self.snapshots.get(&key) {
            Some(s) if !s.stamps.is_empty() => s.stamps == stamps(s.stamps.iter().map(|(p, _)| p.clone()))?,
            _ => false,
        };
        if !hit { let snap = self.build(&key.0, key.1)?; self.snapshots.insert(key.clone(), snap); }
        self.recent.retain(|old| old != &key);
        self.recent.push_back(key.clone());
        if self.recent.len() > 8 { if let Some(old) = self.recent.pop_front() { self.snapshots.remove(&old); } }
        Ok(key)
    }

    pub fn with_snapshot<R>(
        &mut self,
        day: &str,
        days: usize,
        f: impl FnOnce(&[Value], &HashMap<String, Vec<Value>>) -> R,
    ) -> Result<R, StoreError> {
        let key = self.ensure_snapshot(day.to_string(), days)?;
        let snap = &self.snapshots[&key];
        Ok(f(&snap.wechat, &snap.feishu))
    }

    fn query(&mut self, request: Request) -> Result<Value, StoreError> {
        let key = self.ensure_snapshot(request.day, request.days)?;
        Ok(self.snapshots[&key].query(request.operation))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{testkit::root_with_domains, util::atomic_write};

    fn fixture() -> tempfile::TempDir { root_with_domains(json!([{"id": "personal", "is_default": true}, {"id": "work"}])) }
    fn write_wx(root: &Path, day: &str, id: &str) {
        atomic_write(&root.join(format!("inbox/wechat/processed-{day}.jsonl")),
            format!("{{\"id\":\"{id}\",\"domain\":\"personal\",\"chat_name\":\"Team\",\"timestamp\":\"{day}T12:00:00+09:00\"}}\n").as_bytes()).unwrap();
    }
    /// The day's rows of `domain`; a refused request as it is.
    fn read(s: &mut Store, day: &str, domain: &str) -> Value {
        let mut res = s.handle(Request { day: day.into(), days: 1, operation: Operation::All });
        if let Some(rows) = res.get_mut("rows").and_then(Value::as_array_mut) { rows.retain(|r| r["_resolved_domain"] == domain); }
        res
    }

    #[test]
    fn cache_bounds_errors_rules_and_policy_invalidation() {
        let root = fixture();
        write_wx(root.path(), "2026-12-04", "one");
        let mut s = Store::new(root.path());
        assert_eq!(read(&mut s, "2026-12-04", "personal")["rows"][0]["id"], "one");
        let reads = s.files.reads;
        read(&mut s, "2026-12-04", "personal");
        assert_eq!((s.files.reads, s.builds), (reads, 1));
        write_wx(root.path(), "2026-12-04", "longer-two");
        assert_eq!(read(&mut s, "2026-12-04", "personal")["rows"][0]["id"], "longer-two");
        assert_eq!((s.files.reads, s.builds), (reads + 1, 2));
        std::fs::remove_file(root.path().join("inbox/wechat/processed-2026-12-04.jsonl")).unwrap();
        assert_eq!(read(&mut s, "2026-12-04", "personal")["rows"], json!([]));
        for n in 1..=10 {
            let day = format!("2026-12-{n:02}");
            write_wx(root.path(), &day, &n.to_string());
            assert_eq!(read(&mut s, &day, "personal")["rows"][0]["id"], n.to_string());
        }
        assert!(s.snapshots.len() == 8 && read(&mut s, "2026-12-01", "personal")["rows"][0]["id"] == "1" && s.snapshots.len() == 8);

        let bad = read(&mut s, "not-a-day", "personal");
        assert!(bad["status"] == "invalid_request" && bad.get("rows").is_none());
        atomic_write(&root.path().join("inbox/wechat/buckets.json"), br#"{"buckets":{"Work":{"domain":"work","chat_keywords":["re:^team$"]}}}"#).unwrap();
        assert_eq!(read(&mut s, "2026-12-04", "work")["rows"][0]["id"], "4");
        atomic_write(&root.path().join("config/wxvault3.json"), br#"{"deny_chats":["team"]}"#).unwrap();
        assert_eq!(read(&mut s, "2026-12-04", "work")["rows"], json!([]));
        atomic_write(&root.path().join("inbox/wechat/buckets.json"), b"{").unwrap();
        assert_eq!(read(&mut s, "2026-12-04", "personal")["status"], "invalid_json");
        atomic_write(&root.path().join("inbox/wechat/buckets.json"), b"{}").unwrap();
        atomic_write(&root.path().join("config/domains.json"), b"{").unwrap();
        assert_eq!(read(&mut s, "2026-12-04", "personal")["status"], "invalid_config");
        // Without domains.json the root runs on the built-in `personal` pool.
        std::fs::remove_file(root.path().join("config/domains.json")).unwrap();
        assert_eq!(read(&mut s, "2026-12-04", "personal")["status"], "ok");
    }
}
