use super::*;
use crate::{signals::Signals, sources::{self, Collector}, todos::Todos};
use chrono::Timelike;
use indexmap::IndexSet;
use std::collections::{BTreeMap, HashSet};

fn set(v: &Value) -> IndexSet<String> { array(v).iter().map(s).collect() }
fn capped(ids: &IndexSet<String>, limit: usize) -> Value { json!(util::retained_tail(ids.iter().cloned().collect(), limit)) }
fn id_of(raw: &str, from_right: bool) -> &str {
    (if from_right { raw.rsplit_once('|') } else { raw.split_once('|') }).map_or(raw, |(h, _)| h)
}

type Dispatch<'a> = dyn FnMut(&str, &str, &Value, Option<&str>) -> bool + 'a;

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
            let out = runtime::run(self.root, &runtime::strings(&[&binary.to_string_lossy(), "--only", only]), crate::sync::process_timeout(self.root, only), None, None);
            if out.code == crate::sync::EXIT_BUSY { return Ok(json!({"ok": false, "busy": true, "error": "busy"})); }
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

    fn state(&self) -> Result<Value> {
        Ok(object(&util::read_json_opt(&self.root.join("state/event_state.json"))?.unwrap_or_default()))
    }

    pub fn watch(&mut self) -> Result<Value> {
        let state = self.state()?;
        let sync = self.run_sync("wechat");
        let mut pending = object(&state["watch_pending_wechat"]);
        let count = integer(&sync["sources"]["wechat"]["new_count"], 0).max(0) as usize;
        let reg = Todos::new(self.root).registry()?;
        if count > 0 {
            let items = array(&util::read_json(&self.root.join("inbox/wechat/latest.json"))["recent_items"]).to_vec();
            for item in items.iter().skip(items.len().saturating_sub(count)) {
                let Some(domain) = message_domain(&reg, &item["domain"]) else { continue };
                let id = if util::present(&item["id"]) { s(&item["id"]) } else { util::sha256(util::spaced_json(item, true), 16) };
                pending[id] = json!(domain);
            }
        }
        let map = pending.as_object().unwrap();
        if map.is_empty() { return Ok(json!({"ok": true, "skipped": true})); }
        let domains: BTreeSet<_> = map.values().map(s).collect();
        let domain = if domains.len() == 1 { domains.first().unwrap().as_str() } else { "multi" };
        let id = event_id("watch", domain, map.keys().map(|i| format!("wx:{i}")));
        let ok = webhook(self.root, self.cfg, domain, "local_watch", &json!({"wechat_new": map.len(), "buckets": object(&sync["sources"]["wechat"]["today_buckets"])}), Some(&id), self.options.dry_run);
        if !self.options.dry_run {
            update_state(self.root, |st| {
                if ok { st["watch_pending_wechat"] = json!({}); st["last_watch_trigger_at"] = json!(util::iso_now()); }
                else { st["watch_pending_wechat"] = json!(map.iter().skip(map.len().saturating_sub(500)).map(|(k, v)| (k.clone(), v.clone())).collect::<serde_json::Map<_, _>>()); }
            })?;
        }
        Ok(json!({"ok": ok}))
    }

    pub fn prescreen(&mut self) -> Result<Value> {
        let (root, cfg, dry) = (self.root, self.cfg, self.options.dry_run);
        self.prescreen_with(&mut |d, s, v, i| webhook(root, cfg, d, s, v, i, dry))
    }

    pub fn prescreen_with(&mut self, send: &mut Dispatch<'_>) -> Result<Value> {
        if self.cfg["triage_prescreen"]["enabled"] == false && !self.options.force { return Ok(json!({"ok": true, "skipped": true})); }
        let (start, end) = active_hours(self.cfg);
        if !self.options.force && !self.options.dry_run && !self.options.seed && !(start..=end).contains(&Local::now().hour()) {
            return Ok(json!({"ok": true, "skipped": true}));
        }
        let mut seen = set(&self.state()?["prescreened_msg_ids"]);
        let todos_store = Todos::new(self.root);
        let reg = todos_store.registry()?;
        let (_, collectors) = sources::load(self.root, &reg)?;
        if !self.options.skip_sync {
            self.run_sync("wechat");
            self.run_sync("feishu");
            if collectors.iter().any(|c| c.enabled() && c.kind == "wecom") { self.run_sync("wecom"); }
            if collectors.iter().any(|c| c.enabled() && c.kind == "mail") { self.run_sync("mail"); }
        }
        let signals = Signals::load(self.root);
        let open_blobs: BTreeMap<String, String> = reg.domains.iter().filter_map(|d| {
            let mut blob = String::new();
            for t in todos_store.list(&d.id, false).ok()?.into_iter().filter(|t| !t.done && !t.rejected) {
                blob.push_str(&t.text); blob.push('\n');
                for det in &t.details { blob.push_str(det); blob.push('\n'); }
            }
            Some((d.id.clone(), blob))
        }).collect();

        let (mut all, mut noise_skipped, mut candidates) = (vec![], 0usize, BTreeMap::<String, Vec<Value>>::new());
        let mut scan = |row: &Value, ch: &str, domain: Option<String>| {
            let id = s(&row["id"]);
            if id.is_empty() { return; }
            all.push(id.clone());
            if seen.contains(&id) || !signals.actionable(row, ch) { return; }
            let Some(domain) = domain else { return };
            let chat = s(&row["chat_name"]);
            let has_open = !chat.trim().is_empty() && open_blobs.get(&domain).is_some_and(|b| b.contains(chat.trim()));
            if signals.is_noise_for_chat(row, ch, has_open) { noise_skipped += 1; return; }
            let signal = signals.classify(row, ch).map(str::to_string).unwrap_or_else(|| format!("{ch}_delta"));
            candidates.entry(domain).or_default().push(json!({"id": id, "channel": ch, "signal": signal, "chat": row["chat_name"], "sender": row["sender"]}));
        };
        for col in collectors.iter().filter(|c| c.enabled() && c.kind == "feishu") {
            let doc = util::read_json(&self.root.join(&col.inbox).join("feishu/latest.json"));
            for row in array(&doc["window_messages"]) { scan(row, "feishu", Some(col.domain.clone())); }
        }
        for col in collectors.iter().filter(|c| c.enabled() && c.kind == "wecom") {
            for row in util::jsonl(&self.root.join(col.out_rel()).join(format!("events-{}.jsonl", date()))) {
                scan(&row, "wecom", Some(col.domain.clone()));
            }
        }
        for col in collectors.iter().filter(|c| c.enabled() && c.kind == "mail") {
            let doc = util::read_json(&self.root.join(col.out_rel()).join("latest.json"));
            for row in array(&doc["messages"]).iter().filter(|r| crate::sync::mail::is_recent(r, crate::sync::mail::TRIAGE_HOURS)) {
                // Mail rows have no chat / content: map the subject and sender for the candidate summary only.
                let mut r = row.clone();
                r["chat_name"] = row["subject"].clone();
                r["sender"] = row["from"]["addr"].clone();
                scan(&r, "mail", Some(col.domain.clone()));
            }
        }
        for row in util::jsonl(&self.root.join(format!("inbox/wechat/processed-{}.jsonl", date()))) {
            scan(&row, "wechat", message_domain(&reg, &row["domain"]));
        }
        let count: usize = candidates.values().map(Vec::len).sum();
        if self.options.seed || (count == 0 && !self.options.force) {
            seen.extend(all.iter().cloned());
            let msg = if self.options.seed { format!("seeded_baseline ({} msgs)", all.len()) }
                else if noise_skipped > 0 { format!("noise_only_skipped ({noise_skipped} msgs)") } else { "no_new_messages_skipped".into() };
            if !self.options.dry_run {
                update_state(self.root, |st| {
                    st["prescreened_msg_ids"] = capped(&seen, 5000);
                    st["last_prescreen_at"] = json!(util::iso_now());
                    st["last_prescreen_result"] = json!(msg);
                })?;
            }
            return Ok(json!({"ok": true, "skipped": true, "candidates": count, "noise_skipped": noise_skipped}));
        }

        let (mut ok, mut failed, mut unconsumed) = (true, HashSet::new(), HashSet::new());
        if count == 0 && self.options.force {
            ok = send("all", "manual_console_triage", &json!({"reason": "user_clicked_ai_triage", "new_candidates": 0}), None);
        }
        for domain in &reg.domains {
            let Some(items) = candidates.get(&domain.id) else { continue };
            let uniq = |k: &str| -> BTreeSet<String> { items.iter().map(|r| s(&r[k])).filter(|v| !v.is_empty()).collect() };
            let id = event_id(if self.options.force { "manual_triage" } else { "prescreen" }, &domain.id, items.iter().map(|r| s(&r["id"])));
            let sent = send(
                &domain.id,
                if self.options.force { "manual_console_triage" } else { "prescreen_guard" },
                &json!({"candidate_count": items.len(), "channels": uniq("channel"), "signals": uniq("signal"), "chats": uniq("chat").into_iter().take(6).collect::<Vec<_>>(), "message_ids": items.iter().map(|r| s(&r["id"])).take(40).collect::<Vec<_>>()}),
                Some(&id),
            );
            if !sent {
                failed.extend(items.iter().map(|r| s(&r["id"])));
            } else if crate::triage_ledger::enabled() && crate::triage_ledger::was_committed(self.root, &id) {
                let reviewed = crate::triage_ledger::reviewed_ids(self.root, &domain.id);
                let converted = crate::overview::converted_for_domain(self.root, &domain.id).unwrap_or_default();
                unconsumed.extend(items.iter().map(|r| s(&r["id"])).filter(|m| !m.is_empty() && !reviewed.contains(m) && !converted.contains(m)));
            }
            ok &= sent;
        }
        if !self.options.dry_run && (ok || count > 0) {
            seen.extend(all.into_iter().filter(|i| !failed.contains(i) && !unconsumed.contains(i)));
            let msg = if !ok { format!("partial_failure ({} msgs pending retry)", failed.len() + unconsumed.len()) }
                else if !unconsumed.is_empty() { format!("triggered_partial ({}/{} msgs reviewed, {} remaining)", count.saturating_sub(unconsumed.len()), count, unconsumed.len()) }
                else if count > 0 { format!("triggered ({count} msgs)") } else { "manual_triggered".into() };
            update_state(self.root, |st| {
                st["prescreened_msg_ids"] = capped(&seen, 5000);
                st["last_prescreen_at"] = json!(util::iso_now());
                st["last_prescreen_result"] = json!(msg);
            })?;
        }
        Ok(json!({"ok": ok, "candidates": count, "pending": failed.len(), "remaining": unconsumed.len()}))
    }

    pub fn catchup(&mut self) -> Result<Value> {
        let sync = self.run_sync("all");
        let (root, cfg, dry) = (self.root, self.cfg, self.options.dry_run);
        self.catchup_with(&sync, &mut |d, r, s, i| webhook(root, cfg, d, r, s, i, dry))
    }

    fn catchup_with(&mut self, sync: &Value, dispatch: &mut Dispatch<'_>) -> Result<Value> {
        let state = self.state()?;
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
                per_domain[&col.domain]["feishu"] = entry;
                if healthy { fingerprints[&col.source_key] = fp; }
            } else if matches!(col.kind.as_str(), "gitlab" | "cnb" | "github" | "dingtalk" | "wecom" | "mail") {
                let fp = fingerprint_doc(&col.kind, &doc);
                if check && !is_hard_failure(&doc, sync_source) {
                    // Keyed per mail account / extra connection so two instances in one domain never overwrite each other.
                    per_domain[&col.domain][&col.instance_key()] = changes(&col.kind, &fp, prev_opt.unwrap_or(&fp), healthy);
                }
                if healthy { fingerprints[&col.source_key] = fp; }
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
            per_domain[&d.id].as_object().unwrap().values().any(|v| v.as_object().unwrap().values().any(|n| integer(n, 0) > 0))
                || integer(&wc[&d.id], 0) > 0
        }).map(|d| d.id.clone()).collect();
        let mut pending = object(&state["catchup_pending"]);
        for domain in &domains {
            let label = &reg.domains.iter().find(|d| &d.id == domain).unwrap().label;
            pending[domain] = json!({"domain_label": label, "collectors": per_domain[domain], "wechat_new": wc[domain]});
        }
        if !self.options.dry_run {
            update_state(self.root, |st| { st["catchup_pending"] = pending.clone(); st["collector_fingerprints"] = fingerprints; })?;
        }
        let mut ok = true;
        for domain in &reg.domains {
            let Some(summary) = pending.get(&domain.id).cloned() else { continue };
            if dispatch(&domain.id, "catchup_guard", &summary, None) { pending.as_object_mut().unwrap().remove(&domain.id); } else { ok = false; }
        }
        if !self.options.dry_run {
            let msg = if !ok { "partial_failure" } else if domains.is_empty() { "no_changes_skipped" } else { "triggered_ai" };
            update_state(self.root, |st| { st["catchup_pending"] = pending; st["last_catchup_at"] = json!(util::iso_now()); st["last_catchup_result"] = json!(msg); })?;
        }
        Ok(json!({"ok": ok}))
    }
}

fn collector_doc(root: &Path, col: &Collector) -> Value {
    let dir = root.join(col.out_rel());
    util::read_json(&dir.join(if matches!(col.kind.as_str(), "feishu" | "mail") { "latest.json".into() } else { format!("{}_api.json", col.kind) }))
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
    if kind == "feishu" {
        let flags: BTreeSet<_> = array(&doc["flags"]).iter().filter(|v| v.is_object()).map(|v| first_str(v, &["item_id", "message_id", "id"])).filter(|id| !id.is_empty()).collect();
        let tasks: BTreeSet<_> = array(&doc["tasks"]).iter().filter(|v| v.is_object()).filter_map(|v| {
            let id = first_str(v, &["guid", "id", "task_id"]);
            (!id.is_empty()).then(|| format!("{id}|{}", first_str(v, &["updated_at", "summary"])))
        }).collect();
        return json!({"flags": flags, "tasks": tasks});
    }
    let specs: &[(&str, &[&str])] = match kind {
        "gitlab" => &[("todos", &["id", "action"]), ("assigned_mrs", &["iid", "updated_at"]), ("created_mrs", &["iid", "updated_at"]), ("assigned_issues", &["iid", "updated_at"])],
        "dingtalk" => &[("todos", &["id", "title"]), ("events", &["id", "created_at"])],
        "wecom" => &[("todos", &["id", "title"]), ("schedules", &["id", "start_time", "title"]), ("meetings", &["id", "start_time", "title"]), ("approvals", &["id", "status"]), ("events", &["id", "received_at"])],
        "mail" => {
            // Actionable mail only (direct / invites / own sends); bulk never triggers a catch-up.
            let ids: BTreeSet<String> = array(&doc["messages"]).iter().filter(|m| crate::signals::mail_actionable(m))
                .map(|m| s(&m["id"])).filter(|id| !id.is_empty()).collect();
            return json!({"messages": ids});
        }
        _ => &[("pulls", &["repo", "number", "updated_at"]), ("issues", &["repo", "number", "updated_at"])],
    };
    let mut out = json!({});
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
            let root = crate::testkit::root_with_domains(domains);
            util::write_json(&root.path().join("config/sources.json"), &sources).unwrap();
            Self { root }
        }
        fn path(&self) -> &Path { self.root.path() }
        fn write(&self, rel: &str, val: &Value) { util::write_json(&self.path().join(rel), val).unwrap(); }
        fn catchup(&self, sync: &Value, cb: &mut Dispatch<'_>) -> Value { Guard::new(self.path(), &json!({}), &Options::default()).catchup_with(sync, cb).unwrap() }
        fn prescreen(&self, opts: &Options, cb: &mut Dispatch<'_>) -> Value { Guard::new(self.path(), &json!({}), opts).prescreen_with(cb).unwrap() }
        fn state(&self) -> Value { Guard::new(self.path(), &json!({}), &Options::default()).state().unwrap() }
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
    fn prescreen_keeps_unconsumed_overflow_ids_for_next_batch() {
        let fx = GuardFixture::new(json!([{"id": "work", "label": "Work", "is_default": true}]), json!({"version": 2, "connections": []}));
        util::append_jsonl(&fx.path().join(format!("inbox/wechat/processed-{}.jsonl", date())), &[
            json!({"id": "wx3:1", "domain": "work", "content": "m1"}), json!({"id": "wx3:2", "domain": "work", "content": "m2"}),
            json!({"id": "wx3:3", "domain": "work", "content": "m3"}), json!({"id": "wx3:4", "domain": "work", "content": "m4"}),
            json!({"id": "wx3:noise", "domain": "work", "chat_username": "filehelper", "content": "chatter"}),
        ]).unwrap();
        let opts = Options { mode: "prescreen".into(), force: true, skip_sync: true, ..Default::default() };
        let first = fx.prescreen(&opts, &mut |d, _, _, evt| {
            crate::triage_ledger::record_served(fx.path(), evt.unwrap(), &[("wx3:3".into(), d.into()), ("wx3:4".into(), d.into())]).unwrap();
            crate::triage_ledger::commit_served(fx.path(), evt.unwrap()).unwrap();
            true
        });
        let prescreened: HashSet<_> = array(&fx.state()["prescreened_msg_ids"]).iter().map(s).collect();
        assert_eq!((&first["candidates"], &first["remaining"]), (&json!(4), &json!(2)));
        assert!(["wx3:3", "wx3:4", "wx3:noise"].iter().all(|id| prescreened.contains(*id)) && !prescreened.contains("wx3:1") && !prescreened.contains("wx3:2"));
        let mut second_ids = vec![];
        let second = fx.prescreen(&opts, &mut |d, _, summary, evt| {
            second_ids = array(&summary["message_ids"]).iter().map(s).collect();
            let pairs: Vec<_> = second_ids.iter().map(|id| (id.clone(), d.to_string())).collect();
            crate::triage_ledger::record_served(fx.path(), evt.unwrap(), &pairs).unwrap();
            crate::triage_ledger::commit_served(fx.path(), evt.unwrap()).unwrap();
            true
        });
        assert_eq!((&second["candidates"], &second["remaining"], second_ids), (&json!(2), &json!(0), vec!["wx3:1".into(), "wx3:2".into()]));
    }

    #[test]
    fn prescreen_and_catchup_see_mail_per_account_without_bulk() {
        let acct = |id: &str| json!({"id": id, "host": "imap.example.com", "username": "you@example.com", "env_var": "X"});
        let fx = GuardFixture::new(json!([{"id": "work", "label": "Work", "is_default": true}]), json!({"version": 2, "connections": [{"id": "work-mail", "kind": "mail", "workspace": "work", "enabled": true, "config": {"accounts": [acct("a"), acct("b")]}}]}));
        let now = util::iso_now();
        let rec = |id: &str, extra: Value| { let mut v = json!({"id": id, "date": now, "subject": "s", "from": {"addr": "x@example.org"}, "is_direct": true, "direction": "in"}); crate::sync::merge_obj(&mut v, extra); v };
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
}
