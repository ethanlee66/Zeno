//! The public message-context API over the native message store.
use crate::base::{
    chat_rows, config::Domains, files::Files, store::{Operation, Request, Store, StoreError}, timestamps,
};
use serde_json::{Value, json};
use std::path::PathBuf;

pub struct Context { root: PathBuf, store: Store, configs: Files }

fn text(v: &Value) -> &str { v.as_str().unwrap_or("") }

pub fn public_message(row: &Value) -> Value {
    let ts = match row["_dt"].as_str() {
        Some(iso) if iso.as_bytes().get(19) == Some(&b'.') => {
            let end = iso[20..].find(['+', '-']).map_or(iso.len(), |i| i + 20);
            format!("{}{}", &iso[..19], &iso[end..])
        }
        Some(iso) => iso.to_string(),
        None => text(&row[if row["_channel"] == "wechat" { "timestamp" } else { "create_time" }]).into(),
    };
    let dir = text(&row["direction"]);
    json!({
        "id": text(&row["id"]), "channel": row["_channel"], "timestamp": ts,
        "chat_name": text(&row["chat_name"]), "chat_type": text(&row["chat_type"]),
        "sender": text(&row["sender"]), "direction": if dir.is_empty() { "in" } else { dir },
        "content": text(&row["content"]),
    })
}

/// A mail record in the context shape: subject as the "chat", snippet as content (both untrusted external text).
fn mail_message(rec: &Value) -> Value {
    let (name, addr) = (text(&rec["from"]["name"]), text(&rec["from"]["addr"]));
    let mut msg = json!({
        "id": text(&rec["id"]), "channel": "mail", "timestamp": text(&rec["date"]), "chat_name": text(&rec["subject"]),
        "chat_type": "mail", "sender": if name.is_empty() { addr.to_string() } else { format!("{name} <{addr}>") },
        "direction": if rec["direction"] == "out" { "out" } else { "in" }, "content": text(&rec["snippet"]),
    });
    if rec["attachments"].as_array().is_some_and(|a| !a.is_empty()) {
        msg["attachments"] = rec["attachments"].clone();
    }
    msg
}

/// Snapshot dirs of a domain's extra (non-primary) `channel` connections, e.g. `<inbox>/dingtalk/<connection>`.
fn extra_dirs(root: &std::path::Path, reg: &Domains, domain: &str, channel: &str) -> Vec<PathBuf> {
    crate::base::sources::load(root, reg).map(|(_, cols)| cols.into_iter()
        .filter(|c| c.domain == domain && c.kind == channel && !c.primary).map(|c| root.join(c.out_rel())).collect()).unwrap_or_default()
}

fn event_stream_rows(root: &std::path::Path, inbox: &str, channel: &str, api_file: &str, extra: &[PathBuf]) -> Vec<Value> {
    let inbox_base = root.join(inbox);
    let sub_dir = inbox_base.join(channel);
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    let mut push = |row: Value| {
        let id = text(&row["id"]).trim().to_string();
        if !id.is_empty() && seen.insert(id) { out.push(row); }
    };
    let scan_jsonl = |dir: &std::path::Path, prefix: &str, push: &mut dyn FnMut(Value)| {
        if let Ok(rd) = std::fs::read_dir(dir) {
            let mut paths: Vec<_> = rd.flatten().map(|e| e.path())
                .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "jsonl") && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(prefix)))
                .collect();
            paths.sort();
            for p in paths {
                for row in crate::base::util::jsonl(&p) { push(row); }
            }
        }
    };
    scan_jsonl(&sub_dir, "events", &mut push);
    scan_jsonl(&inbox_base, &format!("{channel}_events"), &mut push);
    if channel == "wecom" {
        scan_jsonl(&inbox_base, "events-", &mut push);
    }
    for dir in extra { scan_jsonl(dir, "events", &mut push); }
    for api_path in [sub_dir.join(api_file), inbox_base.join(api_file)].into_iter().chain(extra.iter().map(|d| d.join(api_file))) {
        for row in crate::base::util::read_json(&api_path)["events"].as_array().cloned().unwrap_or_default() {
            push(row);
        }
    }
    out
}

fn stream_event_message(row: &Value, channel: &str) -> Value {
    let ts = [text(&row["timestamp"]), text(&row["create_time"]), text(&row["received_at"])]
        .into_iter().find(|s| !s.trim().is_empty()).unwrap_or("");
    let chat_name = {
        let cn = text(&row["chat_name"]);
        if !cn.is_empty() { cn } else { text(&row["chat_id"]) }
    };
    let dir = text(&row["direction"]);
    json!({
        "id": text(&row["id"]), "channel": channel, "timestamp": ts,
        "chat_name": chat_name, "chat_type": text(&row["chat_type"]),
        "sender": text(&row["sender"]), "direction": if dir.is_empty() { "in" } else { dir },
        "content": text(&row["content"]),
    })
}

fn mail_records(root: &std::path::Path, inbox: &str) -> Vec<Value> {
    let Ok(rd) = std::fs::read_dir(root.join(inbox).join("mail")) else { return vec![] };
    rd.flatten().flat_map(|e| crate::base::util::read_json(&e.path().join("latest.json"))["messages"].as_array().cloned().unwrap_or_default()).collect()
}

fn sort_key(row: &Value) -> (i64, String) {
    (timestamps::parse(&row["_dt"]).map_or_else(timestamps::minimum_micros, |t| t.micros), text(&row["id"]).into())
}

impl Context {
    /// `mail:` ids resolve against this domain's mail snapshots only; the rest of the same thread is the context.
    fn mail_context(&self, reg: &Domains, domain: &str, id: &str) -> (u16, Value) {
        let err = |st, code: &str, msg: &str| (st, json!({"ok": false, "code": code, "error": msg}));
        let Some(d) = reg.domains.iter().find(|d| d.id == domain) else { return err(400, "invalid_domain", "未知域") };
        let recs = mail_records(&self.root, &d.inbox);
        let Some(target) = recs.iter().find(|r| r["id"] == id) else {
            let elsewhere = reg.domains.iter().any(|o| o.id != domain && mail_records(&self.root, &o.inbox).iter().any(|r| r["id"] == id));
            return if elsewhere { err(403, "domain_mismatch", "该消息不属于此域") } else { err(404, "not_found", "本地仅保留近 30 天邮件，未找到该邮件") };
        };
        let (key, at) = (text(&target["thread_key"]), text(&target["date"]));
        let mut thread: Vec<&Value> = recs.iter().filter(|r| r["id"] != id && !key.is_empty() && text(&r["thread_key"]) == key && r["account"] == target["account"]).collect();
        thread.sort_by_key(|r| text(&r["date"]).to_string());
        let (before, after): (Vec<&Value>, Vec<&Value>) = thread.into_iter().partition(|r| text(&r["date"]) < at);
        (200, json!({"ok": true, "domain": domain, "message": mail_message(target), "before": before.into_iter().map(mail_message).collect::<Vec<_>>(), "after": after.into_iter().map(mail_message).collect::<Vec<_>>()}))
    }

    /// `wecom:` / `dingtalk:` (`dt:`) event ids resolve strictly within this domain's stream snapshots, with
    /// surrounding messages from the same chat (`chat_id`, else `chat_name`).
    fn stream_context(&self, reg: &Domains, domain: &str, id: &str, channel: &str, api_file: &str) -> (u16, Value) {
        let err = |st, code: &str, msg: &str| (st, json!({"ok": false, "code": code, "error": msg}));
        let Some(d) = reg.domains.iter().find(|d| d.id == domain) else { return err(400, "invalid_domain", "未知域") };
        let recs = event_stream_rows(&self.root, &d.inbox, channel, api_file, &extra_dirs(&self.root, reg, domain, channel));
        let Some(target) = recs.iter().find(|r| r["id"] == id) else {
            let elsewhere = reg.domains.iter().any(|o| o.id != domain && event_stream_rows(&self.root, &o.inbox, channel, api_file, &extra_dirs(&self.root, reg, &o.id, channel)).iter().any(|r| r["id"] == id));
            return if elsewhere { err(403, "domain_mismatch", "该消息不属于此域") } else { err(404, "not_found", "本地快照中未找到该消息") };
        };
        let chat_key_of = |r: &Value| {
            let cid = text(&r["chat_id"]).trim();
            if !cid.is_empty() { cid.to_string() } else { text(&r["chat_name"]).trim().to_string() }
        };
        let row_order = |r: &Value| {
            let ts_val = [&r["timestamp"], &r["create_time"], &r["received_at"]]
                .into_iter().find(|v| !text(v).trim().is_empty()).unwrap_or(&Value::Null);
            (timestamps::parse(ts_val).map_or_else(timestamps::minimum_micros, |t| t.micros), text(&r["id"]).to_string())
        };
        let target_chat = chat_key_of(target);
        let target_ord = row_order(target);
        let (mut before, mut after) = (vec![], vec![]);
        if !target_chat.is_empty() {
            let mut keyed: Vec<((i64, String), &Value)> = recs.iter()
                .filter(|r| r["id"] != id && chat_key_of(r) == target_chat)
                .map(|r| (row_order(r), r))
                .collect();
            keyed.sort_by(|a, b| a.0.cmp(&b.0));
            let split = keyed.partition_point(|(ord, _)| *ord < target_ord);
            before = keyed[split.saturating_sub(8)..split].iter().map(|(_, r)| stream_event_message(r, channel)).collect();
            after = keyed[split..].iter().take(4).map(|(_, r)| stream_event_message(r, channel)).collect();
        }
        (200, json!({"ok": true, "domain": domain, "message": stream_event_message(target, channel), "before": before, "after": after}))
    }

    /// Ids of [`chat_rows::KINDS`] resolve strictly within this domain, with the message's thread around it, else the
    /// messages before and after it in the same chat.
    fn rows_context(&self, reg: &Domains, domain: &str, id: &str, kind: &'static chat_rows::ChatKind) -> (u16, Value) {
        let err = |st, code: &str, msg: &str| (st, json!({"ok": false, "code": code, "error": msg}));
        let Some(d) = reg.domains.iter().find(|d| d.id == domain) else { return err(400, "invalid_domain", "未知域") };
        let Some(target) = chat_rows::find(&self.root, &d.inbox, id) else {
            let elsewhere = reg.domains.iter().any(|o| o.id != domain && chat_rows::find(&self.root, &o.inbox, id).is_some());
            return if elsewhere { err(403, "domain_mismatch", "该消息不属于此域") } else { err(404, "not_found", "本地快照中未找到该消息") };
        };
        let order = |r: &Value| (timestamps::parse(&r["create_time"]).map_or_else(timestamps::minimum_micros, |t| t.micros), text(&r["id"]).to_string());
        let at = order(&target);
        // Everything of a thread is stored after its first message was sent. A month is plenty of context for most
        // chats; only a quiet one needs the older files.
        let first = [id, text(&target["thread_id"])].into_iter().filter_map(chat_rows::first_day).min();
        let load = |since| chat_rows::in_chat(&self.root, &d.inbox, kind, text(&target["chat_id"]), since);
        let mut recs = load(first.map(|day| day - chrono::Duration::days(30)));
        let enough = !chat_rows::thread_of(&recs, &target).is_empty() || recs.iter().filter(|r| order(r) < at).count() >= 8;
        if first.is_some() && !enough { recs = load(None); }
        let thread = chat_rows::thread_of(&recs, &target);
        let in_thread = !thread.is_empty();
        let mut around = if in_thread { thread } else { recs.iter().filter(|r| r["id"] != id).collect() };
        around.sort_by_cached_key(|r| order(r));
        let split = around.partition_point(|r| order(r) < at);
        let from = split.saturating_sub(8);
        let mut before = around[from..split].to_vec();
        // What the thread is about stays visible however long it is.
        if in_thread && from > 0 { before[0] = around[0]; }
        let shape = |rows: &[&Value]| rows.iter().map(|r| stream_event_message(r, kind.kind)).collect::<Vec<_>>();
        (200, json!({"ok": true, "domain": domain, "message": stream_event_message(&target, kind.kind), "before": shape(&before), "after": shape(&around[split..around.len().min(split + 4)])}))
    }

    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self { store: Store::new(&root), root, configs: Files::default() }
    }

    pub fn query(&mut self, day: String, domain: &str, id: &str) -> Result<(u16, Value), StoreError> {
        let err = |st, code, msg: String| Ok((st, json!({"ok": false, "code": code, "error": msg})));
        let reg = Domains::load(&self.root, &mut self.configs)?;
        let Some(domain) = reg.resolve(domain) else {
            return err(400, "invalid_domain", format!("domain 必须为 {} 之一", crate::base::sources::choices(&reg)));
        };
        let id = id.trim();
        if id.is_empty() { return err(400, "invalid_id", "id 不能为空".into()); }
        if id.starts_with("mail:") { return Ok(self.mail_context(&reg, &domain, id)); }
        if id.starts_with("wecom:") { return Ok(self.stream_context(&reg, &domain, id, "wecom", "wecom_api.json")); }
        if id.starts_with("dingtalk:") || id.starts_with("dt:") { return Ok(self.stream_context(&reg, &domain, id, "dingtalk", "dingtalk_api.json")); }
        if let Some(kind) = chat_rows::of_id(id) { return Ok(self.rows_context(&reg, &domain, id, kind)); }
        let mut res = Value::Null;
        for days in [7usize, 90, 366] {
            res = self.store.handle(Request { day: day.clone(), days, operation: Operation::Lookup { domain: domain.clone(), id: id.into() } });
            if res["status"].as_str() != Some("not_found") { break; }
        }
        match res["status"].as_str() {
            Some("not_found") => return err(404, "not_found", "本地快照中未找到该消息".into()),
            Some("domain_mismatch") => return err(403, "domain_mismatch", "该消息不属于此域".into()),
            Some("ok") => (),
            _ => return Err(StoreError::UnsupportedData),
        }
        let (target, key) = (&res["message"], sort_key(&res["message"]));
        let (mut before, mut after) = (vec![], vec![]);
        for row in res["rows"].as_array().ok_or(StoreError::UnsupportedData)? {
            if sort_key(row) < key { before.push(public_message(row)); } else { after.push(public_message(row)); }
        }
        Ok((200, json!({"ok": true, "domain": domain, "message": public_message(target), "before": before, "after": after})))
    }
}

#[cfg(test)]
mod mail_tests {
    use super::*;

    #[test]
    fn mail_ids_resolve_within_their_domain_with_thread_context() {
        let root = crate::base::testkit::root_with_domains(json!([{"id": "work"}, {"id": "personal", "is_default": true}]));
        let r = root.path();
        let rec = |id: &str, date: &str, thread: &str| json!({"id": id, "account": "main", "date": date, "thread_key": thread, "subject": "Q", "snippet": "body", "from": {"name": "A", "addr": "a@example.org"}});
        crate::base::util::write_private_json(&r.join("inbox/work/mail/main/latest.json"), &json!({"messages": [
            rec("mail:00000000000a", "2026-12-08T10:00:00+08:00", "t1"), rec("mail:00000000000b", "2026-12-08T09:00:00+08:00", "t1"), rec("mail:00000000000c", "2026-12-08T11:00:00+08:00", "t2"),
        ]})).unwrap();
        let mut ctx = Context::new(r);
        let (st, v) = ctx.query("2026-12-08".into(), "work", "mail:00000000000a").unwrap();
        assert_eq!((st, v["message"]["sender"].as_str(), v["before"].as_array().unwrap().len(), v["after"].as_array().unwrap().len()), (200, Some("A <a@example.org>"), 1, 0));
        assert_eq!(ctx.query("2026-12-08".into(), "personal", "mail:00000000000a").unwrap().0, 403);
        assert_eq!(ctx.query("2026-12-08".into(), "work", "mail:ffffffffffff").unwrap().0, 404);
    }

    #[test]
    fn dingtalk_ids_resolve_in_extra_connections_and_keep_domain_walls() {
        let root = crate::base::testkit::root_with_domains(json!([{"id": "work"}, {"id": "personal", "is_default": true}]));
        let r = root.path();
        crate::base::util::write_json(&r.join("config/sources.json"), &json!({"version": 2, "connections": [
            {"id": "dt-2", "kind": "dingtalk", "workspace": "work", "primary": false, "config": {}},
        ]})).unwrap();
        crate::base::util::write_json(&r.join("inbox/work/dingtalk/dt-2/dingtalk_api.json"), &json!({"events": [
            {"id": "dingtalk:evt1", "chat_id": "c1", "timestamp": "2026-12-08T10:00:00+08:00", "content": "hi"},
        ]})).unwrap();
        let mut ctx = Context::new(r);
        assert_eq!(ctx.query("2026-12-08".into(), "work", "dingtalk:evt1").unwrap().0, 200);
        assert_eq!(ctx.query("2026-12-08".into(), "personal", "dingtalk:evt1").unwrap().0, 403);
    }

    #[test]
    fn chat_rows_show_their_thread_or_their_chat_and_keep_domain_walls() {
        let root = crate::base::testkit::root_with_domains(json!([{"id": "work"}, {"id": "personal", "is_default": true}]));
        let r = root.path();
        let row = |n: u32, chat: &str, thread: &str, tag: &str| json!({"id": format!("slack:T1-{chat}-17667{n:05}-000100"), "source_tag": tag, "chat_id": chat, "chat_name": "#dev", "chat_type": "group",
            "sender": "Bob", "direction": "in", "create_time": format!("2026-12-08T10:{:02}:{:02}+08:00", n / 60, n % 60), "content": format!("m{n}"), "thread_id": thread});
        let id = |n: u32| format!("slack:T1-C1-17667{n:05}-000100");
        let day = |d: &str| r.join(format!("inbox/work/slack/{d}.jsonl"));
        let mut rows: Vec<Value> = (1..=12).map(|n| row(n, "C1", "", if n == 11 { "context" } else { "watch" })).collect();
        rows.push(row(9, "C2", "", "watch"));
        crate::base::util::append_jsonl(&day("2026-12-08"), &rows).unwrap();
        // Replies to the first message; the last one arrived a day later through an extra connection's directory.
        let parent = id(1);
        crate::base::util::append_jsonl(&day("2026-12-08"), &(20..=30).map(|n| row(n, "C1", &parent, "thread")).collect::<Vec<_>>()).unwrap();
        crate::base::util::append_jsonl(&r.join("inbox/work/slack/client/2026-12-09.jsonl"), &[row(31, "C1", &parent, "thread")]).unwrap();
        let mut ctx = Context::new(r);
        let mut texts = |n: u32| {
            let (st, v) = ctx.query("2026-12-08".into(), "work", &id(n)).unwrap();
            assert_eq!((st, v["message"]["content"].as_str(), v["message"]["channel"].as_str()), (200, Some(format!("m{n}").as_str()), Some("slack")));
            let of = |k: &str| v[k].as_array().unwrap().iter().map(|m| text(&m["content"]).to_string()).collect::<Vec<_>>().join(" ");
            (of("before"), of("after"))
        };
        assert_eq!(texts(10), ("m2 m3 m4 m5 m6 m7 m8 m9".into(), "m11 m12 m20 m21".into()), "context rows are shown, other chats are not");
        assert_eq!(texts(30), ("m1 m23 m24 m25 m26 m27 m28 m29".into(), "m31".into()), "the thread's first message comes first");
        assert_eq!(texts(1), (String::new(), "m20 m21 m22 m23".into()));
        assert_eq!(ctx.query("2026-12-08".into(), "personal", &id(10)).unwrap().1["code"], "domain_mismatch");
        assert_eq!(ctx.query("2026-12-08".into(), "work", &id(99)).unwrap().1["code"], "not_found");
        assert_eq!(ctx.query("2026-12-08".into(), "work", &id(10).to_lowercase()).unwrap().0, 404, "case matters");
    }

    #[test]
    fn feishu_historical_lookup_expands_past_seven_days_and_resolves_p2p_peer_name() {
        let root = crate::base::testkit::root_with_domains(json!([{"id": "work"}, {"id": "personal", "is_default": true}]));
        let r = root.path();
        let cid = "oc_00000000000000000000000000000001";
        crate::base::util::append_jsonl(&r.join("inbox/work/feishu/2026-12-09.jsonl"), &[
            json!({
                "id": "om_peer_in", "chat_id": cid, "chat_name": cid, "chat_type": "p2p",
                "sender": "Alice", "sender_id": "ou_11111111111111111111111111111111",
                "direction": "in", "create_time": "2026-12-09 17:41", "content": "了解下",
            }),
            json!({
                "id": "om_me_out", "chat_id": cid, "chat_name": cid, "chat_type": "p2p",
                "sender": "Owner", "sender_id": "ou_22222222222222222222222222222222",
                "direction": "out", "create_time": "2026-12-09 17:42", "content": "行 这块我学习下",
            }),
        ]).unwrap();
        let mut ctx = Context::new(r);
        let (st, v) = ctx.query("2026-12-19".into(), "work", "om_me_out").unwrap();
        assert_eq!(st, 200);
        assert_eq!(v["message"]["chat_name"].as_str(), Some("Alice"));
        assert_eq!(v["before"][0]["chat_name"].as_str(), Some("Alice"));
        assert_eq!(ctx.query("2026-12-19".into(), "personal", "om_me_out").unwrap().0, 403);
    }

    #[test]
    fn context_preserves_full_untruncated_text_and_resolves_wecom_and_dingtalk_threads() {
        let root = crate::base::testkit::root_with_domains(json!([
            {"id": "work", "inbox_dir": "inbox/work"},
            {"id": "personal", "inbox_dir": "inbox/personal", "is_default": true}
        ]));
        let r = root.path();
        let long_body = "长文本验证ABC123_".repeat(320); // > 4000 chars (well above old 1000-char limit)
        crate::base::util::append_jsonl(&r.join("inbox/work/wecom_events.jsonl"), &[
            json!({"id": "wecom:m1", "chat_id": "wc_room_1", "chat_name": "企微架构群", "sender": "王五", "timestamp": "2026-12-19T10:00:00+08:00", "content": "前置讨论"}),
            json!({"id": "wecom:m2", "chat_id": "wc_room_1", "chat_name": "企微架构群", "sender": "赵六", "timestamp": "2026-12-19T10:01:00+08:00", "content": long_body}),
            json!({"id": "wecom:m3", "chat_id": "wc_room_1", "chat_name": "企微架构群", "sender": "王五", "timestamp": "2026-12-19T10:02:00+08:00", "content": "补充链接 https://example.com/spec"}),
        ]).unwrap();
        crate::base::util::append_jsonl(&r.join("inbox/work/dingtalk_events.jsonl"), &[
            json!({"id": "dt:d1", "chat_id": "dt_chat_9", "chat_name": "钉钉发布群", "sender": "孙七", "timestamp": "2026-12-19T11:00:00+08:00", "content": "钉钉消息正文"}),
        ]).unwrap();

        let mut ctx = Context::new(r);
        let (st, v) = ctx.query("2026-12-19".into(), "work", "wecom:m2").unwrap();
        assert_eq!(st, 200);
        assert_eq!(v["message"]["content"].as_str(), Some(long_body.as_str()));
        assert_eq!(v["before"][0]["id"].as_str(), Some("wecom:m1"));
        assert_eq!(v["after"][0]["id"].as_str(), Some("wecom:m3"));
        assert_eq!(ctx.query("2026-12-19".into(), "personal", "wecom:m2").unwrap().0, 403);

        let (st_dt, v_dt) = ctx.query("2026-12-19".into(), "work", "dt:d1").unwrap();
        assert_eq!((st_dt, v_dt["message"]["chat_name"].as_str()), (200, Some("钉钉发布群")));
        assert_eq!(ctx.query("2026-12-19".into(), "personal", "dt:d1").unwrap().0, 403);
    }
}
