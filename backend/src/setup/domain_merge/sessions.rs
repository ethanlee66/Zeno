//! Chats, dispatched work and task sessions of a workspace merge: they are rows of the conversation database, not
//! files. Every function fails when it cannot be read, which refuses the merge (and a deletion that asked for
//! references): an unreadable database must never look like a workspace without conversations.
use super::{Run, backups_root};
use crate::{base::util::{self, s}, data::session_store::{self as store, RawChat, RawRunner}};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::path::Path;

/// The conversations of the source workspace: chats with their messages, and the meta of task sessions.
pub(super) fn records(root: &Path, is_from: &dyn Fn(&str) -> bool) -> util::Result<Vec<Value>> {
    store::read(root, |c| {
        let mut out: Vec<Value> = store::raw::runner_metas(c)?.into_iter().map(|(_, m)| m).filter(|m| is_from(&s(&m["domain"]))).collect();
        for (id, head) in store::raw::chat_headers(c)? {
            if !is_from(&s(&head["domain"])) { continue; }
            if let Some(chat) = store::get_chat(c, &id)? { out.push(json!([chat.header, chat.messages])); }
        }
        Ok(out)
    })
}

/// Ids of the source's chats, and of its task sessions that are running.
pub(super) fn in_use(root: &Path, is_from: &dyn Fn(&str) -> bool) -> util::Result<(Vec<String>, Vec<String>)> {
    store::read(root, |c| {
        let mine = |rows: Vec<(String, Value)>, more: fn(&Value) -> bool| -> Vec<String> {
            rows.into_iter().filter(|(_, v)| more(v) && is_from(&s(&v["domain"]))).map(|(id, _)| id).collect()
        };
        Ok((mine(store::raw::chat_headers(c)?, |_| true), mine(store::raw::runner_metas(c)?, |m| m["state"] == "running")))
    })
}

/// A session, child topic or dispatch record (table, id) as stored, and with its workspace references rewritten.
enum Hit { Chat(RawChat, RawChat), Runner(RawRunner, RawRunner), Row(&'static str, String, Value, Value) }

impl Hit {
    fn key(&self) -> String {
        match self {
            Hit::Chat(old, _) => format!("chat_sessions/{}", old.id),
            Hit::Runner(old, _) => format!("runner_sessions/{}", old.session_id),
            Hit::Row(table, id, ..) => format!("{table}/{id}"),
        }
    }
    fn old_json(&self) -> Value {
        match self {
            Hit::Chat(old, _) => json!({"id": old.id, "window_start": old.window_start, "header": old.header, "messages": old.messages}),
            // Messages and events of a task session are append-only history: not rewritten.
            Hit::Runner(old, _) => json!({"id": old.session_id, "meta": old.meta}),
            Hit::Row(_, _, old, _) => old.clone(),
        }
    }
    fn put(&self, c: &Connection) -> util::Result<()> {
        match self {
            Hit::Chat(_, new) => store::put_chat(c, new),
            Hit::Runner(_, new) => store::put_runner(c, new),
            Hit::Row(table, id, _, new) => store::raw::put_row(c, table, id, &store::to_text(new)?),
        }
    }
}

/// Everything naming the source. The history of the main session (before its live window) stays as written, like
/// other append-only records: the source's spellings keep resolving as aliases.
fn hits(run: &Run, c: &Connection) -> util::Result<Vec<Hit>> {
    let mut out = vec![];
    for id in store::chat_ids(c)? {
        let Some(old) = store::get_chat(c, &id)? else { continue };
        let mut new = old.clone();
        let live = usize::try_from(old.window_start - 1).unwrap_or(0);
        let n = run.rewrite_values(&mut new.header) + new.messages.iter_mut().skip(live).map(|m| run.rewrite_values(m)).sum::<usize>();
        if n > 0 { out.push(Hit::Chat(old, new)); }
    }
    for (id, mut meta) in store::raw::runner_metas(c)? {
        if run.rewrite_values(&mut meta) == 0 { continue; }
        let Some(old) = store::get_runner(c, &id)? else { continue };
        let new = RawRunner { meta, ..old.clone() };
        out.push(Hit::Runner(old, new));
    }
    for table in store::raw::ROW_TABLES {
        for (id, old) in store::raw::rows(c, table)? {
            let mut new = old.clone();
            if run.rewrite_values(&mut new) > 0 { out.push(Hit::Row(table, id, old, new)); }
        }
    }
    Ok(out)
}

/// Rewrites them in one transaction (live run) and returns their paths for the plan. The rows as they were are saved
/// first, to `sessions/` in the backup folder (not to `files/`, which can be copied back); a rerun keeps what is saved
/// already, and finds nothing left once the transaction went through.
pub(super) fn rewrite(run: &Run) -> util::Result<Vec<String>> {
    let found = store::read(run.root, |c| hits(run, c))?;
    let keys: Vec<String> = found.iter().map(Hit::key).collect();
    let paths = keys.iter().map(|k| format!("{}/{k}", store::DB_FILE)).collect();
    if !run.live || found.is_empty() { return Ok(paths); }
    let dir = backups_root(run.root).join(format!("domain-merge-{}-{}", run.ctx.from, run.ctx.stamp)).join("sessions");
    for h in &found {
        let path = dir.join(format!("{}.json", h.key()));
        if !path.exists() { util::write_private_json(&path, &h.old_json())?; }
    }
    drop(found);
    store::write(run.root, |c| {
        for h in hits(run, c)? {
            let key = h.key();
            // Changed by a running turn since: without a copy it is not touched, and a rerun picks it up.
            if !keys.contains(&key) { return Err(format!("{}/{key} changed while merging", store::DB_FILE)); }
            h.put(c)?;
        }
        Ok(())
    })?;
    Ok(paths)
}
