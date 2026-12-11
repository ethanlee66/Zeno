//! The public message-context API over the native message store.
use crate::{config::Domains, files::Files, store::{Operation, Request, Store, StoreError}, timestamps};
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
        "content": text(&row["content"]).chars().take(1000).collect::<String>(),
    })
}

/// A mail record in the context shape: subject as the "chat", snippet as content (both untrusted external text).
fn mail_message(rec: &Value) -> Value {
    let (name, addr) = (text(&rec["from"]["name"]), text(&rec["from"]["addr"]));
    json!({
        "id": text(&rec["id"]), "channel": "mail", "timestamp": text(&rec["date"]), "chat_name": text(&rec["subject"]),
        "chat_type": "mail", "sender": if name.is_empty() { addr.to_string() } else { format!("{name} <{addr}>") },
        "direction": if rec["direction"] == "out" { "out" } else { "in" }, "content": text(&rec["snippet"]).chars().take(1000).collect::<String>(),
    })
}

fn mail_records(root: &std::path::Path, inbox: &str) -> Vec<Value> {
    let Ok(rd) = std::fs::read_dir(root.join(inbox).join("mail")) else { return vec![] };
    rd.flatten().flat_map(|e| crate::util::read_json(&e.path().join("latest.json"))["messages"].as_array().cloned().unwrap_or_default()).collect()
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

    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self { store: Store::new(&root), root, configs: Files::default() }
    }

    pub fn query(&mut self, day: String, domain: &str, id: &str) -> Result<(u16, Value), StoreError> {
        let err = |st, code, msg: String| Ok((st, json!({"ok": false, "code": code, "error": msg})));
        let reg = Domains::load(&self.root, &mut self.configs)?;
        let Some(domain) = reg.resolve(domain) else {
            return err(400, "invalid_domain", format!("domain 必须为 {} 之一", crate::sources::choices(&reg)));
        };
        let id = id.trim();
        if id.is_empty() { return err(400, "invalid_id", "id 不能为空".into()); }
        if id.starts_with("mail:") { return Ok(self.mail_context(&reg, &domain, id)); }
        let res = self.store.handle(Request { day, days: 7, operation: Operation::Lookup { domain: domain.clone(), id: id.into() } });
        match res["status"].as_str() {
            Some("not_found") => return err(404, "not_found", "本地仅保留近 7 天消息，未找到该消息".into()),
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
        let root = crate::testkit::root_with_domains(json!([{"id": "work"}, {"id": "personal", "is_default": true}]));
        let r = root.path();
        let rec = |id: &str, date: &str, thread: &str| json!({"id": id, "account": "main", "date": date, "thread_key": thread, "subject": "Q", "snippet": "body", "from": {"name": "A", "addr": "a@example.org"}});
        crate::util::write_private_json(&r.join("inbox/work/mail/main/latest.json"), &json!({"messages": [
            rec("mail:00000000000a", "2026-12-08T10:00:00+08:00", "t1"), rec("mail:00000000000b", "2026-12-08T09:00:00+08:00", "t1"), rec("mail:00000000000c", "2026-12-08T11:00:00+08:00", "t2"),
        ]})).unwrap();
        let mut ctx = Context::new(r);
        let (st, v) = ctx.query("2026-12-08".into(), "work", "mail:00000000000a").unwrap();
        assert_eq!((st, v["message"]["sender"].as_str(), v["before"].as_array().unwrap().len(), v["after"].as_array().unwrap().len()), (200, Some("A <a@example.org>"), 1, 0));
        assert_eq!(ctx.query("2026-12-08".into(), "personal", "mail:00000000000a").unwrap().0, 403);
        assert_eq!(ctx.query("2026-12-08".into(), "work", "mail:ffffffffffff").unwrap().0, 404);
    }
}
