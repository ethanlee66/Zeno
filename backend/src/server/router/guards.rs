use super::*;
use crate::{
    base::{chat_rows, sources},
    data::{signals::{OpenChats, Signals}, todos::{self, Todos}, triage_ledger},
    channels::{external_refs::{collector_doc, snapshot_items}, inbox_rows},
};
use indexmap::IndexSet;
use std::collections::{BTreeMap, HashSet};

pub(super) fn set(v: &Value) -> IndexSet<String> { array(v).iter().map(s).collect() }
fn capped(ids: &IndexSet<String>, limit: usize) -> Value { json!(util::retained_tail(ids.iter().cloned().collect(), limit)) }
fn id_of(raw: &str, from_right: bool) -> &str {
    (if from_right { raw.rsplit_once('|') } else { raw.split_once('|') }).map_or(raw, |(h, _)| h)
}

pub(super) type Dispatch<'a> = dyn FnMut(&str, &str, &Value, Option<&str>) -> bool + 'a;

pub(super) fn read_state(root: &Path) -> Result<Value> {
    Ok(object(&util::read_json_opt(&root.join("state/event_state.json"))?.unwrap_or_default()))
}

/// One new message waiting for triage.
#[derive(Clone, Default)]
pub(super) struct Held {
    /// Original message ID for the dispatch summary. `id` is the internal review key.
    pub message_id: String,
    pub id: String, pub channel: &'static str, pub signal: String, pub chat: String,
    /// Channel + chat id (or name): messages of one conversation.
    pub chat_key: String,
    /// Unix seconds; 0 = missing, unparsable or in the future, i.e. already due.
    pub at: i64,
    /// Someone else mentions the owner or writes to them privately.
    pub fast: bool,
}

/// Every id in the inbox windows, and per workspace the ones triage still has to see.
#[derive(Default)]
pub(super) struct Scan { pub all: Vec<String>, pub noise: usize, pub held: BTreeMap<String, Vec<Held>> }

/// Signals that ask the owner for something directly.
const FAST_SIGNALS: &[&str] = &["wechat_at_me", "wechat_p2p_in", "feishu_at_me", "feishu_p2p", "wecom_at_me", "wecom_p2p", "mail_direct", "mail_invite"];
fn is_fast(signal: &str) -> bool { FAST_SIGNALS.contains(&signal) || chat_rows::KINDS.iter().any(|k| signal == k.at_me_signal || signal == k.p2p_signal) }

fn event_time(raw: &Value, now: i64) -> i64 {
    parse_time(raw).map(|t| t.timestamp()).filter(|t| (1..=now + 60).contains(t)).unwrap_or(0)
}

/// Reads the same windows as `triage::single_shot`, so a held message stays visible until it is triaged.
pub(super) fn scan(root: &Path, reg: &Domains, collectors: &[sources::Collector], seen: &IndexSet<String>, now: i64) -> Scan {
    let (store, signals) = (Todos::new(root), Signals::load(root));
    let open_chats: BTreeMap<_, _> = reg.domains.iter().filter_map(|d| {
        Some((d.id.clone(), OpenChats::new(&store.list(&d.id, false).ok()?)))
    }).collect();
    let reviewed = triage_ledger::reviewed_by_domain(root);
    let converted: BTreeMap<_, _> = reg.domains.iter().map(|d| {
        (&d.id, todos::converted_for_domain(root, &d.id).unwrap_or_default())
    }).collect();
    let mut out = Scan::default();
    let mut add = |row: &Value, ch: &'static str, ts_key: &str, domain: Option<String>| {
        let message_id = s(&row["id"]);
        if message_id.is_empty() { return; }
        out.all.push(message_id.clone());
        let Some(domain) = domain else { return };
        if converted.get(&domain).is_some_and(|ids| ids.contains(&message_id)) { return; }
        let chats = open_chats.get(&domain);
        let key = chats.and_then(|c| c.reply_review_key(row, ch));
        if let Some(key) = &key { out.all.push(key.clone()); }
        let id = key.unwrap_or_else(|| message_id.clone());
        if seen.contains(&id) || reviewed.get(&domain).is_some_and(|ids| ids.contains(&id)) || !signals.actionable(row, ch) { return; }
        let chat = s(&row["chat_name"]);
        let has_open = chats.is_some_and(|chats| chats.has_open(row, ch));
        if signals.is_noise_for_chat(row, ch, has_open) { out.noise += 1; return; }
        let signal = signals.classify(row, ch);
        let own = if ch == "feishu" { signals.is_self(row) } else { row["direction"] == "out" };
        out.held.entry(domain).or_default().push(Held {
            id, message_id, channel: ch, signal: signal.map_or_else(|| format!("{ch}_delta"), str::to_string),
            chat_key: format!("{ch}|{}", first_str(row, &["chat_id", "chat_username", "chat_name"])), chat,
            at: event_time(&row[ts_key], now), fast: !own && signal.is_some_and(is_fast),
        });
    };
    for col in collectors.iter().filter(|c| c.enabled()) {
        match col.kind.as_str() {
            "feishu" => {
                for row in array(&inbox_rows::feishu(root, &col.inbox, 2)["window_messages"]).iter().rev() {
                    add(row, "feishu", "create_time", Some(col.domain.clone()));
                }
            }
            "wecom" => for row in inbox_rows::wecom_rows(root, &col.out_rel(), 24) { add(&row, "wecom", "received_at", Some(col.domain.clone())); },
            "mail" => {
                let doc = util::read_json(&root.join(col.out_rel()).join("latest.json"));
                for row in array(&doc["messages"]).iter().filter(|r| crate::channels::sync::mail::is_recent(r, crate::channels::sync::mail::TRIAGE_HOURS)) {
                    // Mail rows have no chat / content: map the subject and sender for the candidate summary only.
                    let mut r = row.clone();
                    r["chat_name"] = row["subject"].clone();
                    r["sender"] = row["from"]["addr"].clone();
                    add(&r, "mail", "date", Some(col.domain.clone()));
                }
            }
            kind => if let Some(k) = chat_rows::of_kind(kind) {
                for row in chat_rows::rows(&root.join(col.out_rel()), 24) { add(&row, k.kind, "create_time", Some(col.domain.clone())); }
            }
        }
    }
    for row in inbox_rows::wechat_rows(root, 24, 1000) { add(&row, "wechat", "timestamp", message_domain(reg, &row["domain"])); }
    // Old timestamps must not shorten the quiet period of a live conversation.
    // Defer the whole history batch, including its prescreen acknowledgement.
    for col in collectors.iter().filter(|c| c.enabled() && c.kind == "feishu") {
        if out.held.contains_key(&col.domain) { continue; }
        let todos = store.list(&col.domain, false).unwrap_or_default();
        for evidence in crate::work::proposals::feishu_replies::pending(root, col, &todos) {
            let id = evidence.key;
            let message_id = s(&evidence.row["id"]);
            out.all.push(id.clone());
            if seen.contains(&id) || reviewed.get(&col.domain).is_some_and(|ids| ids.contains(&id))
                || converted.get(&col.domain).is_some_and(|ids| ids.contains(&message_id)) { continue; }
            out.held.entry(col.domain.clone()).or_default().push(Held {
                id, message_id, channel: "feishu", signal: "feishu_history".into(),
                chat: s(&evidence.row["chat_name"]), ..Default::default()
            });
        }
    }
    out
}

/// Marks every scanned id except the `pending` ones as seen. Scanned ids go last, so the cap only drops ids that have
/// left the inbox windows.
pub(super) fn mark_seen(st: &mut Value, all: &[String], pending: &HashSet<String>) {
    let scanned: HashSet<&String> = all.iter().collect();
    let mut ids: IndexSet<String> = set(&st["prescreened_msg_ids"]).into_iter().filter(|i| !scanned.contains(i)).collect();
    ids.extend(all.iter().filter(|i| !pending.contains(*i)).cloned());
    st["prescreened_msg_ids"] = capped(&ids, all.len().max(5000));
}

/// Sends one workspace's messages to triage. Returns whether that worked and the ids to offer again: all of them after
/// a failure, else those a ledger-tracked run did not get to.
pub(super) fn send_batch(root: &Path, domain: &str, items: &[Held], manual: bool, send: &mut Dispatch<'_>) -> (bool, HashSet<String>) {
    let uniq = |f: fn(&Held) -> &str| -> BTreeSet<&str> { items.iter().map(f).filter(|v| !v.is_empty()).collect() };
    let id = event_id(if manual { "manual_triage" } else { "prescreen" }, domain, items.iter().map(|h| h.id.clone()));
    let sent = send(
        domain, if manual { "manual_console_triage" } else { "prescreen_guard" },
        &json!({"candidate_count": items.len(), "channels": uniq(|h| h.channel), "signals": uniq(|h| &h.signal), "chats": uniq(|h| &h.chat).into_iter().take(6).collect::<Vec<_>>(), "message_ids": items.iter().map(|h| &h.message_id).take(40).collect::<Vec<_>>()}),
        Some(&id),
    );
    let mut left: HashSet<String> = items.iter().map(|h| h.id.clone()).collect();
    if sent && let Some(reviewed) = triage_ledger::reviewed_after_commit(root, &id, domain) {
        let converted = todos::converted_for_domain(root, domain).unwrap_or_default();
        for h in items {
            if reviewed.contains(&h.id) || converted.contains(&h.message_id) { left.remove(&h.id); }
        }
    } else if sent { left.clear(); }
    (sent, left)
}

/// `last_prescreen_result` after messages were sent.
pub(super) fn sent_note(count: usize, failed: usize, unconsumed: usize) -> String {
    if failed > 0 { format!("partial_failure ({} msgs pending retry)", failed + unconsumed) }
    else if unconsumed > 0 { format!("triggered_partial ({}/{count} msgs reviewed, {unconsumed} remaining)", count.saturating_sub(unconsumed)) }
    else { format!("triggered ({count} msgs)") }
}
pub(super) fn idle_note(noise: usize) -> String {
    if noise > 0 { format!("noise_only_skipped ({noise} msgs)") } else { "no_new_messages_skipped".into() }
}

/// Delivers `domain`'s waiting catch-up and removes it from `pending` on success; `None` = nothing waits.
pub(super) fn deliver_catchup(pending: &mut Value, domain: &str, send: &mut Dispatch<'_>) -> Option<bool> {
    let summary = pending.get(domain)?.clone();
    let ok = send(domain, "catchup_guard", &summary, None);
    if ok { pending.as_object_mut()?.remove(domain); }
    Some(ok)
}

pub struct Guard<'a> {
    root: &'a Path,
    cfg: &'a Value,
    options: &'a Options,
    sync_results: Vec<Value>,
}

impl<'a> Guard<'a> {
    pub fn new(root: &'a Path, cfg: &'a Value, options: &'a Options) -> Self {
        Self { root, cfg, options, sync_results: vec![] }
    }

    pub(super) fn run_sync(&mut self, only: &str) -> Value {
        let result = (|| -> Result<Value> {
            let binary = runtime::binary("zeno-sync")?;
            let out = runtime::run(self.root, &runtime::strings(&[&binary.to_string_lossy(), "--only", only]), crate::channels::sync::process_timeout(self.root, only), None, None);
            if out.code == crate::channels::sync::EXIT_BUSY { return Ok(json!({"ok": false, "busy": true, "error": "busy"})); }
            if out.code != 0 {
                return Err(if out.code == 124 { "timeout".into() } else { format!("rc={}: {}", out.code, redact(&out.stderr, 160)) });
            }
            let mut doc = serde_json::from_str::<Value>(&out.stdout).ok().filter(Value::is_object)
                .ok_or_else(|| format!("zeno-sync stdout is not a JSON object: {}", redact(&out.stdout, 160)))?;
            doc["ok"] = json!(true);
            Ok(doc)
        })().unwrap_or_else(|e| json!({"ok": false, "error": e}));
        if result["ok"] == false { log_error(self.root, &format!("sync --only {only}: {}", s(&result["error"]))); }
        self.sync_results.push(json!({"only": only, "ok": result["ok"], "busy": result["busy"] == true, "error": result["error"]}));
        result
    }

    pub(super) fn sync_summary(&self) -> Option<Value> {
        let runs: Vec<_> = self.sync_results.iter().filter(|r| r["busy"] != true).collect();
        if runs.is_empty() { return None; }
        let errors: Vec<_> = runs.iter().filter(|r| r["ok"] == false).map(|r| format!("{}: {}", s(&r["only"]), s(&r["error"]))).collect();
        Some(if errors.is_empty() { json!({"ok": true}) } else { json!({"ok": false, "error": errors.join("; ")}) })
    }

    pub fn prescreen(&mut self) -> Result<Value> {
        let (root, cfg, dry) = (self.root, self.cfg, self.options.dry_run);
        self.prescreen_with(&mut |d, s, v, i| webhook(root, cfg, d, s, v, i, dry))
    }

    pub fn prescreen_with(&mut self, send: &mut Dispatch<'_>) -> Result<Value> {
        if self.cfg["triage_prescreen"]["enabled"] == false && !self.options.force { return Ok(json!({"ok": true, "skipped": true})); }
        if !self.options.force && !self.options.dry_run && !self.options.seed && !in_active_hours(self.cfg, Local::now().timestamp()) {
            return Ok(json!({"ok": true, "skipped": true}));
        }
        let seen = set(&read_state(self.root)?["prescreened_msg_ids"]);
        let reg = Todos::new(self.root).registry()?;
        let (_, collectors) = sources::load(self.root, &reg)?;
        if !self.options.skip_sync {
            self.run_sync("wechat");
            self.run_sync("feishu");
            if collectors.iter().any(|c| c.enabled() && c.kind == "wecom") { self.run_sync("wecom"); }
            if collectors.iter().any(|c| c.enabled() && c.kind == "mail") { self.run_sync("mail"); }
            for k in chat_rows::KINDS { if collectors.iter().any(|c| c.enabled() && c.kind == k.kind) { self.run_sync(k.kind); } }
        }
        let Scan { all, noise: noise_skipped, held: candidates } = scan(self.root, &reg, &collectors, &seen, Local::now().timestamp());
        let count: usize = candidates.values().map(Vec::len).sum();
        if self.options.seed || (count == 0 && !self.options.force) {
            let msg = if self.options.seed { format!("seeded_baseline ({} msgs)", all.len()) } else { idle_note(noise_skipped) };
            if !self.options.dry_run {
                update_state(self.root, |st| {
                    mark_seen(st, &all, &HashSet::new());
                    st["last_prescreen_at"] = json!(util::iso_now());
                    st["last_prescreen_result"] = json!(msg);
                })?;
            }
            return Ok(json!({"ok": true, "skipped": true, "candidates": count, "noise_skipped": noise_skipped}));
        }

        let (mut ok, mut failed, mut unconsumed, mut done) = (true, HashSet::new(), HashSet::new(), vec![]);
        if count == 0 && self.options.force {
            ok = send("all", "manual_console_triage", &json!({"reason": "user_clicked_ai_triage", "new_candidates": 0}), None);
        }
        for domain in &reg.domains {
            let Some(items) = candidates.get(&domain.id) else { continue };
            let (sent, left) = send_batch(self.root, &domain.id, items, self.options.force, send);
            if sent { unconsumed.extend(left); done.push(&domain.id); } else { failed.extend(left); }
            ok &= sent;
        }
        let (failed_count, unconsumed_count) = (failed.len(), unconsumed.len());
        if !self.options.dry_run && (ok || count > 0) {
            let msg = if count > 0 { sent_note(count, failed_count, unconsumed_count) } else { "manual_triggered".into() };
            failed.extend(unconsumed);
            update_state(self.root, |st| {
                mark_seen(st, &all, &failed);
                for domain in done { tick::settle(st, domain, true, 0); }
                st["last_prescreen_at"] = json!(util::iso_now());
                st["last_prescreen_result"] = json!(msg);
            })?;
        }
        Ok(json!({"ok": ok, "candidates": count, "pending": failed_count, "remaining": unconsumed_count}))
    }

    pub fn catchup(&mut self) -> Result<Value> {
        let sync = self.run_sync("all");
        let (root, cfg, dry) = (self.root, self.cfg, self.options.dry_run);
        self.catchup_with(&sync, &mut |d, r, s, i| webhook(root, cfg, d, r, s, i, dry))
    }

    fn catchup_with(&mut self, sync: &Value, dispatch: &mut Dispatch<'_>) -> Result<Value> {
        let state = read_state(self.root)?;
        let reg = Todos::new(self.root).registry()?;
        let (_, collectors) = sources::load(self.root, &reg)?;
        let check = self.cfg["catchup"].get("include_repo_fallback").is_none_or(|v| *v == true);
        let mut fingerprints = object(&state["collector_fingerprints"]);
        let (mut per_domain, mut wc) = (json!({}), json!({}));
        for d in &reg.domains { per_domain[&d.id] = json!({}); wc[&d.id] = json!(0); }
        for col in collectors.iter().filter(|c| c.enabled()) {
            let (doc, sync_source) = (collector_doc(self.root, col), &sync["sources"][&col.source_key]);
            let healthy = snapshot_is_healthy(&doc, sync_source, &col.kind);
            let prev_opt = state["collector_fingerprints"].get(&col.source_key).filter(|v| v.is_object());
            if col.kind == "feishu" {
                let (mut entry, fp) = (json!({"new": integer(&sync_source["new_count"], 0)}), fingerprint_doc("feishu", &doc));
                if let Some(prev) = prev_opt {
                    for (k, v) in changes("feishu", &fp, prev, healthy).as_object().into_iter().flatten() { entry[k] = v.clone(); }
                }
                entry["new_refs"] = new_refs(&fp, prev_opt);
                per_domain[&col.domain]["feishu"] = entry;
                if healthy { fingerprints[&col.source_key] = fp; } else { merge_refs(fingerprints.get_mut(&col.source_key), &fp); }
            } else if matches!(col.kind.as_str(), "gitlab" | "cnb" | "github" | "dingtalk" | "wecom" | "mail") {
                let fp = fingerprint_doc(&col.kind, &doc);
                let reported = check && !is_hard_failure(&doc, sync_source);
                if reported {
                    let mut entry = changes(&col.kind, &fp, prev_opt.unwrap_or(&fp), healthy);
                    if col.kind != "mail" { entry["new_refs"] = new_refs(&fp, prev_opt); }
                    // Keyed per mail account / extra connection so two instances in one domain never overwrite each other.
                    per_domain[&col.domain][&col.instance_key()] = entry;
                }
                if healthy {
                    fingerprints[&col.source_key] = fp;
                } else if reported {
                    if col.kind == "wecom" && s(&doc["api_status"]) == "stream_only" {
                        // Stream-only WeCom has no CLI OA snapshot, so keep `allow_removals = false` while still
                        // advancing its event baseline (otherwise `new_events` either never fires or repeats forever).
                        match fingerprints.get_mut(&col.source_key).filter(|b| b.is_object()) {
                            Some(base) => {
                                base["events"] = fp["events"].clone();
                                merge_refs(Some(base), &fp);
                            }
                            None => { fingerprints[&col.source_key] = fp; }
                        }
                    } else {
                        merge_refs(fingerprints.get_mut(&col.source_key), &fp);
                    }
                }
            }
        }
        let count = integer(&sync["sources"]["wechat"]["new_count"], 0).max(0) as usize;
        if count > 0 {
            let items = array(&util::read_json(&self.root.join("inbox/wechat/latest.json"))["recent_items"]).to_vec();
            for item in items.iter().skip(items.len().saturating_sub(count)) {
                if let Some(d) = message_domain(&reg, &item["domain"]) { wc[&d] = json!(integer(&wc[&d], 0) + 1); }
            }
        }
        if self.options.seed {
            if !self.options.dry_run {
                update_state(self.root, |st| {
                    st["collector_fingerprints"] = fingerprints;
                    st["last_catchup_at"] = json!(util::iso_now());
                    st["last_catchup_result"] = json!("seeded_baseline");
                })?;
            }
            return Ok(json!({"ok": true, "seeded": true}));
        }
        let domains: HashSet<String> = reg.domains.iter().filter(|d| {
            per_domain[&d.id].as_object().unwrap().values().any(|v| v.as_object().unwrap().values().any(|n| integer(n, 0) > 0 || !array(n).is_empty()))
                || integer(&wc[&d.id], 0) > 0
        }).map(|d| d.id.clone()).collect();
        let mut pending = object(&state["catchup_pending"]);
        for domain in &domains {
            let label = &reg.domains.iter().find(|d| &d.id == domain).unwrap().label;
            // An undelivered catch-up is replaced, but the new items it still carries are not lost.
            for (key, old) in pending[domain]["collectors"].as_object().into_iter().flatten() {
                let refs: BTreeSet<String> = array(&old["new_refs"]).iter().chain(array(&per_domain[domain][key]["new_refs"])).map(s).collect();
                if !refs.is_empty() { per_domain[domain][key]["new_refs"] = json!(refs); }
            }
            pending[domain] = json!({"domain_label": label, "collectors": per_domain[domain], "wechat_new": wc[domain]});
        }
        if !self.options.dry_run {
            update_state(self.root, |st| { st["catchup_pending"] = pending.clone(); st["collector_fingerprints"] = fingerprints; })?;
        }
        let mut ok = true;
        for domain in &reg.domains {
            ok &= deliver_catchup(&mut pending, &domain.id, dispatch).unwrap_or(true);
        }
        if !self.options.dry_run {
            let msg = if !ok { "partial_failure" } else if domains.is_empty() { "no_changes_skipped" } else { "triggered_ai" };
            update_state(self.root, |st| { st["catchup_pending"] = pending; st["last_catchup_at"] = json!(util::iso_now()); st["last_catchup_result"] = json!(msg); })?;
        }
        Ok(json!({"ok": ok}))
    }
}

/// Items not in the previous fingerprint. Without a baseline that lists refs (first run, upgrade) nothing is new.
fn new_refs(fp: &Value, prev: Option<&Value>) -> Value {
    let Some(prev) = prev.filter(|p| p["refs"].is_array()).map(|p| set(&p["refs"])) else { return json!([]) };
    json!(set(&fp["refs"]).into_iter().filter(|r| !prev.contains(r)).collect::<Vec<_>>())
}

/// An unhealthy snapshot keeps the old baseline; only the refs it just reported are added, so they are not repeated.
fn merge_refs(baseline: Option<&mut Value>, fp: &Value) {
    let Some(baseline) = baseline.filter(|b| b["refs"].is_array()) else { return };
    let known: BTreeSet<String> = set(&baseline["refs"]).into_iter().chain(set(&fp["refs"])).collect();
    baseline["refs"] = json!(known);
}

fn snapshot_is_healthy(doc: &Value, sync_source: &Value, kind: &str) -> bool {
    if !doc.is_object() || doc["stale"] == true || !array(&doc["errors"]).is_empty()
        || sync_source["stale"] == true || matches!(s(&sync_source["status"]).as_str(), "error" | "partial")
    {
        return false;
    }
    if kind == "feishu" {
        return doc["incomplete"] != true && !array(&doc["warnings"]).iter().any(|w| { let t = s(w); t.starts_with("flags:") || t.starts_with("tasks:") });
    }
    let st = s(&doc["api_status"]);
    st.is_empty() || st == "ok"
}

fn is_hard_failure(doc: &Value, sync_source: &Value) -> bool {
    let st = s(&doc["api_status"]);
    s(&sync_source["status"]) == "error" || st.starts_with("error:")
        || matches!(st.as_str(), "credential_missing" | "auth_failed" | "cli_missing" | "token_not_configured" | "no_repos")
}

fn first_str(v: &Value, keys: &[&str]) -> String {
    keys.iter().map(|k| s(&v[*k]).trim().to_string()).find(|val| !val.is_empty()).unwrap_or_default()
}

fn fingerprint_doc(kind: &str, doc: &Value) -> Value {
    let refs: BTreeSet<String> = snapshot_items(kind, doc).into_iter().map(|i| i.id).collect();
    if kind == "feishu" {
        let flags: BTreeSet<_> = array(&doc["flags"]).iter().filter(|v| v.is_object()).map(|v| first_str(v, &["item_id", "message_id", "id"])).filter(|id| !id.is_empty()).collect();
        let tasks: BTreeSet<_> = array(&doc["tasks"]).iter().filter(|v| v.is_object()).filter_map(|v| {
            let id = first_str(v, &["guid", "id", "task_id"]);
            (!id.is_empty()).then(|| format!("{id}|{}", first_str(v, &["updated_at", "summary"])))
        }).collect();
        return json!({"flags": flags, "tasks": tasks, "refs": refs});
    }
    let specs: &[(&str, &[&str])] = match kind {
        "gitlab" => &[("todos", &["id", "action"]), ("assigned_mrs", &["iid", "updated_at"]), ("created_mrs", &["iid", "updated_at"]), ("assigned_issues", &["iid", "updated_at"])],
        "dingtalk" => &[("todos", &["id", "title"]), ("events", &["id", "created_at"])],
        "wecom" => &[("todos", &["id", "title"]), ("schedules", &["id", "start_time", "title"]), ("meetings", &["id", "start_time", "title"]), ("approvals", &["id", "status"]), ("events", &["id", "received_at"])],
        "mail" => {
            // Actionable mail only (direct / invites / own sends); bulk never triggers a catch-up.
            let ids: BTreeSet<String> = array(&doc["messages"]).iter().filter(|m| crate::data::signals::mail_actionable(m))
                .map(|m| s(&m["id"])).filter(|id| !id.is_empty()).collect();
            return json!({"messages": ids});
        }
        _ => &[("pulls", &["repo", "number", "updated_at"]), ("issues", &["repo", "number", "updated_at"])],
    };
    let mut out = json!({"refs": refs});
    for (key, fields) in specs {
        out[key] = json!(array(&doc[key]).iter().filter(|v| v.is_object()).map(|v| fields.iter().map(|k| s(&v[k])).collect::<Vec<_>>().join("|")).collect::<BTreeSet<_>>());
    }
    out
}

/// Table-driven diff: `(fp_keys, added_field, Option<(removed_field, split_from_right)>)`.
fn changes(kind: &str, fp: &Value, prev: &Value, allow_removals: bool) -> Value {
    type ChangeSpec<'a> = (&'a [&'a str], &'a str, Option<(&'a str, bool)>);
    let specs: &[ChangeSpec<'_>] = match kind {
        "gitlab" => &[(&["todos"], "new_todos", Some(("closed_todos", false))), (&["assigned_mrs", "created_mrs"], "new_mrs", Some(("closed_mrs", true))), (&["assigned_issues"], "new_issues", Some(("closed_issues", true)))],
        "dingtalk" => &[(&["todos"], "new_todos", Some(("closed_todos", false))), (&["events"], "new_events", None)],
        "wecom" => &[(&["todos"], "new_todos", Some(("closed_todos", false))), (&["schedules"], "new_schedules", None), (&["meetings"], "new_meetings", None), (&["approvals"], "new_approvals", Some(("closed_approvals", false))), (&["events"], "new_events", None)],
        "mail" => &[(&["messages"], "new_mail", None)],
        "feishu" => &[(&["flags"], "new_flags", Some(("cleared_flags", false))), (&["tasks"], "new_tasks", Some(("closed_tasks", false)))],
        _ => &[(&["pulls"], "updated_pulls", Some(("closed_pulls", true))), (&["issues"], "updated_issues", Some(("closed_issues", true)))],
    };
    let mut out = json!({});
    for (keys, added_key, removed_spec) in specs {
        let (mut prev_set, mut cur_set) = (IndexSet::new(), IndexSet::new());
        for k in *keys { prev_set.extend(set(&prev[k])); cur_set.extend(set(&fp[k])); }
        out[added_key] = json!(keys.iter().map(|k| array(&fp[k]).iter().filter(|v| !prev_set.contains(&s(v))).count()).sum::<usize>());
        if let Some((rem_key, from_right)) = removed_spec {
            out[rem_key] = json!(if !allow_removals { 0 } else {
                let cur_ids: HashSet<_> = cur_set.iter().map(|v| id_of(v, *from_right)).filter(|i| !i.is_empty()).collect();
                prev_set.iter().map(|v| id_of(v, *from_right)).filter(|i| !i.is_empty()).collect::<HashSet<_>>().into_iter().filter(|id| !cur_ids.contains(id)).count()
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct GuardFixture { root: tempfile::TempDir }
    impl GuardFixture {
        fn new(domains: Value, sources: Value) -> Self {
            let root = crate::base::testkit::root_with_domains(domains);
            util::write_json(&root.path().join("config/sources.json"), &sources).unwrap();
            Self { root }
        }
        fn path(&self) -> &Path { self.root.path() }
        fn write(&self, rel: &str, val: &Value) { util::write_json(&self.path().join(rel), val).unwrap(); }
        fn catchup(&self, sync: &Value, cb: &mut Dispatch<'_>) -> Value { Guard::new(self.path(), &json!({}), &Options::default()).catchup_with(sync, cb).unwrap() }
        fn prescreen(&self, opts: &Options, cb: &mut Dispatch<'_>) -> Value { Guard::new(self.path(), &json!({}), opts).prescreen_with(cb).unwrap() }
        fn state(&self) -> Value { read_state(self.path()).unwrap() }
    }

    #[test]
    fn catchup_keeps_failed_delivery_after_incremental_counts_return_to_zero() {
        let fx = GuardFixture::new(json!([{"id": "work"}, {"id": "personal", "is_default": true}]), json!({"version": 2, "connections": [{"id": "work-feishu", "kind": "feishu", "workspace": "work", "enabled": true, "config": {"profile": "test"}}]}));
        fx.write("inbox/wechat/latest.json", &json!({"recent_items": [{"id": "wx-1", "domain": "personal", "content": "note"}]}));
        let (_, cols) = sources::load(fx.path(), &Todos::new(fx.path()).registry().unwrap()).unwrap();
        let mut sync = json!({"sources": {"wechat": {"new_count": 1}}});
        sync["sources"][&cols[0].source_key] = json!({"new_count": 1});
        let (mut first, mut retried) = (vec![], vec![]);
        assert_eq!(fx.catchup(&sync, &mut |d, _, _, _| { first.push(d.to_owned()); d == "work" })["ok"], false);
        fx.catchup(&json!({}), &mut |d, _, s, _| { retried.push(d.to_owned()); assert_eq!(s["wechat_new"], 1); true });
        assert_eq!((first, retried), (vec!["work".into(), "personal".into()], vec!["personal".into()]));
        fx.catchup(&json!({}), &mut |_, _, _, _| panic!("already acknowledged"));
    }

    #[test]
    fn collector_without_baseline_is_seeded_silently_not_from_legacy_keys() {
        let fx = GuardFixture::new(json!([{"id": "shop"}, {"id": "personal", "is_default": true}]), json!({"version": 2, "connections": [{"id": "shop-cnb", "kind": "cnb", "workspace": "shop", "enabled": true, "config": {"repos": ["a/b"]}}]}));
        fx.write("state/event_state.json", &json!({"cnb_fingerprint": {"pulls": ["x/y|9|t"], "issues": []}}));
        fx.write("inbox/shop/cnb/cnb_api.json", &json!({"pulls": [{"repo": "a/b", "number": 1, "updated_at": "t1"}]}));
        let mut sent = vec![];
        fx.catchup(&json!({}), &mut |d, _, _, _| { sent.push(d.to_owned()); true });
        assert!(sent.is_empty());
        fx.write("inbox/shop/cnb/cnb_api.json", &json!({"pulls": [{"repo": "a/b", "number": 1, "updated_at": "t2"}]}));
        fx.catchup(&json!({}), &mut |d, _, _, _| { sent.push(d.to_owned()); true });
        assert_eq!(sent, vec!["shop"]);
    }

    #[test]
    fn catchup_keys_extra_connections_apart_from_the_primary() {
        let fx = GuardFixture::new(json!([{"id": "shop", "is_default": true}]), json!({"version": 2, "connections": [
            {"id": "cnb-main", "kind": "cnb", "enabled": true, "config": {"repos": ["a/b"]}},
            {"id": "cnb-oss", "kind": "cnb", "enabled": true, "primary": false, "config": {"repos": ["c/d"]}},
        ]}));
        let pulls = |n: &str| json!({"api_status": "ok", "stale": false, "issues": [], "pulls": [{"repo": "a/b", "number": 1, "updated_at": n}]});
        fx.write("inbox/shop/cnb/cnb_api.json", &pulls("t1"));
        fx.write("inbox/shop/cnb/cnb-oss/cnb_api.json", &pulls("t1"));
        let mut calls = vec![];
        fx.catchup(&json!({}), &mut |_, _, s, _| { calls.push(s.clone()); true });
        assert!(calls.is_empty());
        assert!(fx.state()["collector_fingerprints"]["shop_cnb_cnb-oss"].is_object());
        fx.write("inbox/shop/cnb/cnb-oss/cnb_api.json", &pulls("t2"));
        fx.catchup(&json!({}), &mut |_, _, s, _| { calls.push(s.clone()); true });
        assert_eq!((calls.len(), &calls[0]["collectors"]["cnb:cnb-oss"]["updated_pulls"], &calls[0]["collectors"]["cnb"]["updated_pulls"]), (1, &json!(1), &json!(0)));
    }

    #[test]
    fn failed_prescreen_retries_only_failed_domain_and_dry_run_does_not_ack() {
        let fx = GuardFixture::new(json!([{"id": "work", "label": "Work"}, {"id": "personal", "label": "Personal", "is_default": true}]), json!({"version": 2, "connections": []}));
        util::append_jsonl(&fx.path().join(format!("inbox/wechat/processed-{}.jsonl", date())), &[
            json!({"id": "a", "domain": "work", "content": "check"}),
            json!({"id": "b", "domain": "personal", "content": "reply"}),
            json!({"id": "bad", "domain": "unknown", "content": "secret"}),
        ]).unwrap();
        let opts = Options { mode: "prescreen".into(), force: true, skip_sync: true, ..Default::default() };
        let (mut summaries, mut calls) = (BTreeMap::new(), vec![]);
        let first = fx.prescreen(&opts, &mut |d, _, s, _| { summaries.insert(d.to_string(), s.clone()); d == "work" });
        assert_eq!((&first["pending"], &summaries["work"]["message_ids"], &summaries["personal"]["message_ids"]), (&json!(1), &json!(["a"]), &json!(["b"])));
        assert!(!summaries["work"].to_string().contains("bad"));
        fx.prescreen(&opts, &mut |d, _, _, _| { calls.push(d.to_string()); true });
        assert_eq!(calls, vec!["personal"]);
        let before = fx.state();
        fx.prescreen(&Options { dry_run: true, ..opts }, &mut |_, _, _, _| true);
        assert_eq!(before, fx.state());
    }

    #[test]
    fn catchup_triggers_on_closed_items_without_false_closure_on_update() {
        let fx = GuardFixture::new(json!([{"id": "work"}, {"id": "personal", "is_default": true}]), json!({"version": 2, "connections": [{"id": "work-cnb", "kind": "cnb", "workspace": "work", "enabled": true, "config": {"repos": ["a/b"]}}, {"id": "work-gitlab", "kind": "gitlab", "workspace": "work", "enabled": true, "config": {"base_url": "https://gl.invalid"}}, {"id": "work-feishu", "kind": "feishu", "workspace": "work", "enabled": true, "config": {"profile": "p"}}]}));
        fx.write("inbox/work/cnb/cnb_api.json", &json!({"api_status": "ok", "stale": false, "pulls": [{"repo": "a/b", "number": 1, "updated_at": "t1"}], "issues": []}));
        fx.write("inbox/work/gitlab/gitlab_api.json", &json!({"api_status": "ok", "stale": false, "todos": [], "assigned_mrs": [{"iid": 10, "updated_at": "t1"}], "created_mrs": [], "assigned_issues": []}));
        fx.write("inbox/work/feishu/latest.json", &json!({"incomplete": false, "errors": [], "warnings": [], "flags": [], "tasks": [{"guid": "tsk_1", "summary": "Task 1"}]}));
        let mut calls = vec![];
        fx.catchup(&json!({}), &mut |_, _, s, _| { calls.push(s.clone()); true });
        assert!(calls.is_empty());
        fx.write("inbox/work/cnb/cnb_api.json", &json!({"api_status": "ok", "stale": false, "pulls": [{"repo": "a/b", "number": 1, "updated_at": "t2"}], "issues": []}));
        fx.catchup(&json!({}), &mut |_, _, s, _| { calls.push(s.clone()); true });
        assert_eq!((calls.len(), &calls[0]["collectors"]["cnb"]["updated_pulls"], &calls[0]["collectors"]["cnb"]["closed_pulls"]), (1, &json!(1), &json!(0)));
        fx.write("inbox/work/cnb/cnb_api.json", &json!({"api_status": "ok", "stale": false, "pulls": [], "issues": []}));
        fx.write("inbox/work/gitlab/gitlab_api.json", &json!({"api_status": "ok", "stale": false, "todos": [], "assigned_mrs": [], "created_mrs": [], "assigned_issues": []}));
        fx.write("inbox/work/feishu/latest.json", &json!({"incomplete": false, "errors": [], "warnings": [], "flags": [], "tasks": []}));
        fx.catchup(&json!({}), &mut |_, _, s, _| { calls.push(s.clone()); true });
        assert_eq!((calls.len(), &calls[1]["collectors"]["cnb"]["closed_pulls"], &calls[1]["collectors"]["gitlab"]["closed_mrs"], &calls[1]["collectors"]["feishu"]["closed_tasks"]), (2, &json!(1), &json!(1), &json!(1)));
    }

    #[test]
    fn catchup_ignores_removals_and_preserves_baseline_when_snapshot_unhealthy() {
        let fx = GuardFixture::new(json!([{"id": "work"}, {"id": "personal", "is_default": true}]), json!({"version": 2, "connections": [{"id": "work-gitlab", "kind": "gitlab", "workspace": "work", "enabled": true, "config": {"base_url": "https://gl.invalid"}}]}));
        fx.write("inbox/work/gitlab/gitlab_api.json", &json!({"api_status": "ok", "stale": false, "todos": [], "assigned_mrs": [{"iid": 7, "updated_at": "t1"}], "created_mrs": [], "assigned_issues": []}));
        let mut dispatches = vec![];
        fx.catchup(&json!({}), &mut |_, _, s, _| { dispatches.push(s.clone()); true });
        let baseline = fx.state()["collector_fingerprints"].clone();
        assert!(dispatches.is_empty());
        for bad in [
            json!({"api_status": "partial", "stale": true, "errors": ["assigned_mrs: HTTP 500"], "todos": [], "assigned_mrs": [], "created_mrs": [], "assigned_issues": []}),
            json!({"api_status": "error: HTTP 500", "stale": true, "errors": ["user: HTTP 500"], "todos": [], "assigned_mrs": [], "created_mrs": [], "assigned_issues": []}),
        ] {
            fx.write("inbox/work/gitlab/gitlab_api.json", &bad);
            fx.catchup(&json!({}), &mut |_, _, s, _| { dispatches.push(s.clone()); true });
            assert!(dispatches.is_empty() && fx.state()["collector_fingerprints"] == baseline);
        }
        fx.write("inbox/work/gitlab/gitlab_api.json", &json!({"api_status": "ok", "stale": false, "errors": [], "todos": [], "assigned_mrs": [], "created_mrs": [], "assigned_issues": []}));
        fx.catchup(&json!({}), &mut |_, _, s, _| { dispatches.push(s.clone()); true });
        assert_eq!((dispatches.len(), &dispatches[0]["collectors"]["gitlab"]["closed_mrs"]), (1, &json!(1)));
    }

    #[test]
    fn catchup_names_new_items_once_and_keeps_them_until_delivered() {
        let fx = GuardFixture::new(json!([{"id": "work", "is_default": true}]), json!({"version": 2, "connections": [{"id": "work-gitlab", "kind": "gitlab", "enabled": true, "config": {"base_url": "https://gl.invalid"}}]}));
        let snap = |issues: &[u64], ok: bool| {
            let list: Vec<Value> = issues.iter().map(|i| json!({"iid": i, "updated_at": "t1", "url": format!("https://gitlab.example/g/p/-/issues/{i}")})).collect();
            fx.write("inbox/work/gitlab/gitlab_api.json", &json!({"api_status": if ok { "ok" } else { "partial" }, "stale": !ok, "errors": [], "todos": [], "assigned_mrs": [], "created_mrs": [{"iid": 90 + issues.len(), "ref": "g/p!90", "updated_at": "t1"}], "assigned_issues": list}));
        };
        // `None` = nothing was dispatched.
        let run = |deliver: bool| {
            let mut got = None;
            fx.catchup(&json!({}), &mut |_, _, s, _| { got = Some(array(&s["collectors"]["gitlab"]["new_refs"]).iter().map(s_num).collect::<Vec<_>>()); deliver });
            got
        };
        fn s_num(r: &Value) -> String { s(r).rsplit(['#', '!']).next().unwrap().to_string() }
        snap(&[1, 2], true);
        assert_eq!(run(true), None, "the first run only sets the baseline");
        // A fingerprint from before the upgrade lists no refs: counts work, nothing is called new.
        update_state(fx.path(), |st| { st["collector_fingerprints"]["work_gitlab"].as_object_mut().unwrap().remove("refs"); }).unwrap();
        snap(&[1, 2, 3], true);
        assert_eq!(run(true), Some(vec![]));
        snap(&[1, 2, 3, 4], true);
        assert_eq!(run(false), Some(vec!["4".into()]), "own MRs are not listed");
        // The undelivered catch-up is replaced by a newer one, which carries both items.
        snap(&[1, 2, 3, 4, 5], true);
        assert_eq!(run(false), Some(vec!["4".into(), "5".into()]));
        assert_eq!(run(true), Some(vec!["4".into(), "5".into()]));
        assert_eq!(run(true), None);
        // A partly failed sync still reports what it did see, once; an item it dropped is not new again afterwards.
        snap(&[1, 6], false);
        assert_eq!(run(true), Some(vec!["6".into()]));
        assert!(run(true).is_none_or(|refs| refs.is_empty()), "no repeats");
        snap(&[1, 2, 3, 4, 5, 6, 7], true);
        assert_eq!(run(true), Some(vec!["7".into()]));
    }

    #[test]
    fn feishu_short_reply_follows_its_open_source_when_the_chat_name_changes() {
        let fx = GuardFixture::new(json!([{"id":"work","is_default":true}]), json!({"version":2,"connections":[
            {"id":"fs","kind":"feishu","enabled":true,"config":{"profile":"p"}}
        ]}));
        util::atomic_write(&fx.path().join("todos/work.md"), b"- [ ] Confirm schedule `om_ask`\n- [x] Done `om_done`\n").unwrap();
        let raw = json!({"messages":[
            {"message_id":"om_yes","reply_to":"om_ask","sender":{"id":"ou_me"},"content":"可以"},
            {"message_id":"om_other","reply_to":"om_ask2","sender":{"id":"ou_me"},"content":"可以"},
            {"message_id":"om_old","reply_to":"om_done","sender":{"id":"ou_me"},"content":"可以"}
        ]});
        let rows = crate::channels::sync::feishu::normalize(&raw, "p2p", "New name", "p2p", Some("ou_me"));
        fx.write("inbox/work/feishu/latest.json", &json!({"window_messages":rows}));
        let opts = Options { force: true, skip_sync: true, ..Default::default() };
        let mut batch = Value::Null;
        fx.prescreen(&opts, &mut |_, _, summary, _| { batch = summary.clone(); true });
        assert_eq!(batch["message_ids"], json!(["om_yes"]));
    }

    #[test]
    fn prescreen_keeps_unconsumed_overflow_ids_for_next_batch() {
        let fx = GuardFixture::new(json!([{"id": "work", "label": "Work", "is_default": true}]), json!({"version": 2, "connections": []}));
        util::append_jsonl(&fx.path().join(format!("inbox/wechat/processed-{}.jsonl", date())), &[
            json!({"id": "wx3:1", "domain": "work", "content": "m1"}), json!({"id": "wx3:2", "domain": "work", "content": "m2"}),
            json!({"id": "wx3:3", "domain": "work", "content": "m3"}), json!({"id": "wx3:4", "domain": "work", "content": "m4"}),
            json!({"id": "wx3:noise", "domain": "work", "chat_username": "filehelper", "content": "chatter"}),
        ]).unwrap();
        let opts = Options { mode: "prescreen".into(), force: true, skip_sync: true, ..Default::default() };
        let first = fx.prescreen(&opts, &mut |d, _, _, evt| {
            crate::data::triage_ledger::record_served(fx.path(), evt.unwrap(), &[("wx3:3".into(), d.into()), ("wx3:4".into(), d.into())]).unwrap();
            crate::data::triage_ledger::commit_served(fx.path(), evt.unwrap()).unwrap();
            true
        });
        let prescreened: HashSet<_> = array(&fx.state()["prescreened_msg_ids"]).iter().map(s).collect();
        assert_eq!((&first["candidates"], &first["remaining"]), (&json!(4), &json!(2)));
        assert!(["wx3:3", "wx3:4", "wx3:noise"].iter().all(|id| prescreened.contains(*id)) && !prescreened.contains("wx3:1") && !prescreened.contains("wx3:2"));
        let mut second_ids = vec![];
        let second = fx.prescreen(&opts, &mut |d, _, summary, evt| {
            second_ids = array(&summary["message_ids"]).iter().map(s).collect();
            let pairs: Vec<_> = second_ids.iter().map(|id| (id.clone(), d.to_string())).collect();
            crate::data::triage_ledger::record_served(fx.path(), evt.unwrap(), &pairs).unwrap();
            crate::data::triage_ledger::commit_served(fx.path(), evt.unwrap()).unwrap();
            true
        });
        assert_eq!((&second["candidates"], &second["remaining"], second_ids), (&json!(2), &json!(0), vec!["wx3:1".into(), "wx3:2".into()]));
    }

    #[test]
    fn prescreen_and_catchup_see_mail_per_account_without_bulk() {
        let acct = |id: &str| json!({"id": id, "host": "imap.example.com", "username": "you@example.com", "env_var": "X"});
        let fx = GuardFixture::new(json!([{"id": "work", "label": "Work", "is_default": true}]), json!({"version": 2, "connections": [{"id": "work-mail", "kind": "mail", "workspace": "work", "enabled": true, "config": {"accounts": [acct("a"), acct("b")]}}]}));
        let now = util::iso_now();
        let rec = |id: &str, extra: Value| { let mut v = json!({"id": id, "date": now, "subject": "s", "from": {"addr": "x@example.org"}, "is_direct": true, "direction": "in"}); crate::channels::sync::merge_obj(&mut v, extra); v };
        fx.write("inbox/work/mail/a/latest.json", &json!({"api_status": "ok", "messages": [rec("mail:00000000000a", json!({})), rec("mail:00000000000b", json!({"is_bulk": true}))]}));
        fx.write("inbox/work/mail/b/latest.json", &json!({"api_status": "ok", "messages": [rec("mail:00000000000c", json!({"is_direct": false, "invites": [{"summary": "sync"}]})), rec("mail:00000000000d", json!({"is_direct": false, "cc_only": true}))]}));
        let opts = Options { mode: "prescreen".into(), force: true, skip_sync: true, ..Default::default() };
        let mut ids = vec![];
        fx.prescreen(&opts, &mut |_, _, sum, _| { ids = array(&sum["message_ids"]).iter().map(s).collect(); true });
        ids.sort();
        assert_eq!(ids, vec!["mail:00000000000a".to_string(), "mail:00000000000c".into()]);
        // Catch-up: first run seeds, a new direct mail on account b is reported under its own key.
        fx.catchup(&json!({}), &mut |_, _, _, _| true);
        fx.write("inbox/work/mail/b/latest.json", &json!({"api_status": "ok", "messages": [rec("mail:00000000000e", json!({}))]}));
        let mut seen = json!(null);
        fx.catchup(&json!({}), &mut |_, _, s, _| { seen = s.clone(); true });
        assert_eq!((&seen["collectors"]["mail:b"]["new_mail"], &seen["collectors"]["mail:a"]["new_mail"]), (&json!(1), &json!(0)), "{seen}");
    }

    #[test]
    fn stream_only_wecom_advances_event_baseline_without_false_todo_closures() {
        let fx = GuardFixture::new(
            json!([{"id": "work", "label": "Work", "is_default": true}]),
            json!({"version": 2, "connections": [{"id": "work-wecom", "kind": "wecom", "workspace": "work", "enabled": true, "config": {"stream_enabled": true, "bot_id": "bot_1"}}]}),
        );
        // First run: establishes stream_only baseline silently.
        fx.write("inbox/work/wecom/wecom_api.json", &json!({
            "api_status": "stream_only", "stale": false, "errors": [],
            "todos": [{"id": "td_1", "title": "旧待办"}],
            "events": [{"id": "wecom:m1", "received_at": "2026-12-31T10:00:00+08:00"}],
        }));
        let mut calls = vec![];
        fx.catchup(&json!({}), &mut |_, _, s, _| { calls.push(s.clone()); true });
        assert!(calls.is_empty(), "first stream_only run seeds baseline");

        // Second run: new event arrives while todos list is empty in stream_only -> triggers once, never closes todos.
        fx.write("inbox/work/wecom/wecom_api.json", &json!({
            "api_status": "stream_only", "stale": false, "errors": [],
            "todos": [],
            "events": [
                {"id": "wecom:m1", "received_at": "2026-12-31T10:00:00+08:00"},
                {"id": "wecom:m2", "received_at": "2026-12-31T10:05:00+08:00"},
            ],
        }));
        fx.catchup(&json!({}), &mut |_, _, s, _| { calls.push(s.clone()); true });
        assert_eq!(calls.len(), 1);
        assert_eq!((&calls[0]["collectors"]["wecom"]["new_events"], &calls[0]["collectors"]["wecom"]["closed_todos"]), (&json!(1), &json!(0)));

        // Third run with unchanged snapshot: baseline advanced, so no repeat dispatch.
        fx.catchup(&json!({}), &mut |_, _, s, _| { calls.push(s.clone()); true });
        assert_eq!(calls.len(), 1, "stream_only events must not re-trigger catchup");
    }
}
