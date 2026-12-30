//! `zeno-runtime sessions-export`: conversations as files again. One session to look at, or all of them in the layout
//! the version before the database read, for going back to it (design §7). Nothing in Zeno uses these files.
use super::{RawChat, RawRunner, chat_ids, get_chat, get_runner, import::{CHATS, MAIN_ARCHIVE, RUNNERS}, read, runner_ids};
use crate::{base::{events, platform, util::{self, Result, s}}, data::records::chat::MAIN_SESSION_ID};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::{Path, PathBuf}};

/// The old session file, with the messages from `from` (0-based) on.
fn chat_doc(chat: &RawChat, from: usize) -> Value {
    let mut doc = chat.header.clone();
    doc["messages"] = json!(chat.messages.get(from..).unwrap_or_default());
    if from > 0 { doc["archived_count"] = json!(from); }
    doc
}

/// One chat or task session with everything it holds; `None` when there is none with this id.
pub fn one(root: &Path, id: &str) -> Result<Option<Value>> {
    read(root, |c| {
        if let Some(chat) = get_chat(c, id)? { return Ok(Some(chat_doc(&chat, 0))); }
        Ok(get_runner(c, id)?.map(|r| json!({"meta": r.meta, "messages": r.messages, "events": r.events})))
    })
}

/// `YYYY-MM` of the archive a main-session record belongs to; records without a usable time go to the current month.
fn month(at: &str) -> String {
    let b = at.as_bytes();
    let ok = b.len() >= 7 && b[..7].iter().enumerate().all(|(i, c)| if i == 4 { *c == b'-' } else { c.is_ascii_digit() });
    if ok { at[..7].to_string() } else { events::date()[..7].to_string() }
}

fn lines(rows: &[Value]) -> String { rows.iter().map(|r| format!("{r}\n")).collect() }

/// `to` as an absolute path without links; only its existing part can be resolved.
fn resolve(to: &Path) -> Result<PathBuf> {
    let abs = std::path::absolute(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let (mut cur, mut rest) = (abs.as_path(), vec![]);
    loop {
        if let Ok(real) = util::canonicalize(cur) { return Ok(rest.iter().rev().fold(real, |p: PathBuf, n| p.join(n))); }
        let (Some(parent), Some(name)) = (cur.parent(), cur.file_name()) else { return Err(format!("目标目录无效：{}", to.display())) };
        rest.push(name.to_os_string());
        cur = parent;
    }
}

/// Files and folders only the owner can read, below `dir`.
struct Out { dir: PathBuf }

impl Out {
    fn folder(&self, rel: &str) -> Result<()> {
        let p = self.dir.join(rel);
        fs::create_dir_all(&p).map_err(|e| format!("create {}: {e}", p.display()))?;
        platform::set_private_dir(&p);
        Ok(())
    }
    fn json(&self, rel: &str, v: &Value) -> Result<()> { util::write_private_json(&self.dir.join(rel), v) }
    fn lines(&self, rel: &str, rows: &[Value]) -> Result<()> {
        if rows.is_empty() { return Ok(()); }
        util::write_private(&self.dir.join(rel), lines(rows).as_bytes())
    }
}

fn write_chat(out: &Out, chat: &RawChat) -> Result<()> {
    let from = usize::try_from(chat.window_start - 1).unwrap_or(0).min(chat.messages.len());
    out.json(&format!("{CHATS}/{}.json", chat.id), &chat_doc(chat, from))?;
    if chat.id != MAIN_SESSION_ID { return Ok(()); }
    // The archive held every main-session message, those of the live window included.
    let mut months: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for m in &chat.messages { months.entry(month(&s(&m["at"]))).or_default().push(m.clone()); }
    for (month, rows) in months { out.lines(&format!("{MAIN_ARCHIVE}/main-{month}.jsonl"), &rows)?; }
    Ok(())
}

fn write_runner(out: &Out, run: &RawRunner) -> Result<()> {
    let dir = format!("{RUNNERS}/{}", run.session_id);
    out.json(&format!("{dir}/meta.json"), &run.meta)?;
    out.lines(&format!("{dir}/messages.jsonl"), &run.messages)?;
    out.lines(&format!("{dir}/events.jsonl"), &run.events)
}

/// Writes every session in the old layout under `to`, which must be empty or new and outside the data folder (Zeno
/// would move the files back into the database). Returns a summary line.
pub fn legacy(root: &Path, to: &Path) -> Result<String> {
    let dir = resolve(to)?;
    let data = util::canonicalize(root).map_err(|e| format!("{}: {e}", root.display()))?;
    if dir.starts_with(&data) { return Err(format!("导出目录不能放在数据目录里：{}", dir.display())); }
    match fs::read_dir(&dir) {
        Ok(mut rd) => if rd.next().is_some() { return Err(format!("导出目录不是空的：{}", dir.display())); },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    }
    let (chats, runners) = read(root, |c| {
        let (mut chats, mut runners): (Vec<RawChat>, Vec<RawRunner>) = (vec![], vec![]);
        for id in chat_ids(c)? { chats.extend(get_chat(c, &id)?); }
        for id in runner_ids(c)? { runners.extend(get_runner(c, &id)?); }
        Ok((chats, runners))
    })?;
    let out = Out { dir };
    for d in ["", "state", CHATS, MAIN_ARCHIVE, RUNNERS] { out.folder(d)?; }
    for c in &chats { write_chat(&out, c)?; }
    for r in &runners { write_runner(&out, r)?; }
    let messages = chats.iter().map(|c| c.messages.len()).sum::<usize>() + runners.iter().map(|r| r.messages.len()).sum::<usize>();
    Ok(format!("已按旧格式导出 {} 个对话、{} 个任务会话，共 {messages} 条消息：{}", chats.len(), runners.len(), out.dir.display()))
}

/// `sessions-export --id`: the session as JSON text, or written to `to` (a new file) with a summary line.
pub fn show(root: &Path, id: &str, to: Option<&Path>) -> Result<String> {
    let doc = one(root, id)?.ok_or_else(|| format!("没有这个会话：{id}"))?;
    let Some(to) = to else { return serde_json::to_string_pretty(&doc).map_err(|e| e.to_string()) };
    if fs::symlink_metadata(to).is_ok() { return Err(format!("文件已存在：{}", to.display())); }
    // Not `write_private`: it would make the folder the owner chose private.
    let text = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?;
    platform::create_new_private(to).and_then(|_| fs::write(to, text)).map_err(|e| format!("{}: {e}", to.display()))?;
    Ok(format!("已导出 {} 条消息：{}", doc["messages"].as_array().map_or(0, Vec::len), to.display()))
}

#[cfg(test)]
mod tests {
    use super::super::{open_at_start, put_chat, put_runner, seed_chat, write};
    use super::*;

    fn all(root: &Path) -> (Vec<RawChat>, Vec<RawRunner>) {
        read(root, |c| {
            let chats = chat_ids(c)?.iter().map(|id| -> Result<RawChat> { Ok(get_chat(c, id)?.unwrap()) }).collect::<Result<Vec<_>>>()?;
            let runners = runner_ids(c)?.iter().map(|id| -> Result<RawRunner> { Ok(get_runner(c, id)?.unwrap()) }).collect::<Result<Vec<_>>>()?;
            Ok((chats, runners))
        }).unwrap()
    }

    #[test]
    fn exported_files_import_to_the_same_sessions() {
        let (dir, target) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let r = dir.path();
        let header = |id: &str| json!({"id": id, "domain": "all", "title": "t", "created_at": "", "updated_at": "", "later": {"price": 1.50}});
        let rec = |content: &str, at: &str| json!({"role": "user", "content": content, "at": at, "later": null});
        write(r, |c| {
            put_chat(c, &RawChat { id: "main".into(), header: header("main"), window_start: 3, messages: vec![
                rec("零", "2026-11-30T10:00:00+08:00"), rec("一", "2026-12-01T10:00:00+08:00"), rec("二", "2026-12-02T10:00:00+08:00"), rec("三\n", "2026-12-02T10:00:00+08:00")] })?;
            put_chat(c, &RawChat { id: "s_0001".into(), header: header("s_0001"), window_start: 1, messages: vec![rec("问", ""), rec("问", "")] })?;
            put_runner(c, &RawRunner { session_id: "rs-agy-1".into(), meta: json!({"session_id": "rs-agy-1", "x": null}), messages: vec![json!({"role": "user", "text": "a"})],
                events: vec![json!({"seq": 2, "kind": "text"}), json!({"seq": 7, "kind": "error"})] })?;
            put_runner(c, &RawRunner { session_id: "rs-agy-2".into(), meta: json!({"session_id": "rs-agy-2"}), ..Default::default() })
        }).unwrap();

        let to = target.path().join("a/b");
        let line = legacy(r, &to).unwrap();
        assert!(line.contains("2 个对话、2 个任务会话，共 7 条消息") && !line.contains('\n'), "{line}");
        let main = util::read_json(&to.join("state/chat_sessions/main.json"));
        assert_eq!((main["messages"].as_array().unwrap().len(), &main["archived_count"]), (2, &json!(2)));
        assert_eq!(util::jsonl(&to.join("state/chat/main-2026-12.jsonl")).len(), 3, "the archive holds the live messages too");
        #[cfg(unix)]
        for (p, mode) in [("", 0o700), ("state", 0o700), ("state/runner_sessions/rs-agy-1", 0o700), ("state/chat/main-2026-11.jsonl", 0o600), ("state/chat_sessions/main.json", 0o600)] {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(to.join(p)).unwrap().permissions().mode() & 0o777, mode, "{p}");
        }
        assert!(legacy(r, &to).unwrap_err().contains("不是空的"));
        assert!(legacy(r, &r.join("out/x")).unwrap_err().contains("数据目录") && !r.join("out").exists());

        // As a data folder of its own.
        open_at_start(&to).unwrap();
        assert_eq!(all(&to), all(r));
    }

    #[test]
    fn one_session_is_shown_or_written_once() {
        let (dir, target) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let r = dir.path();
        seed_chat(r, json!({"id": "s_0001", "title": "t", "messages": [{"role": "user", "content": "问"}]}));
        let doc: Value = serde_json::from_str(&show(r, "s_0001", None).unwrap()).unwrap();
        assert_eq!((&doc["title"], &doc["messages"][0]["content"]), (&json!("t"), &json!("问")));
        let to = target.path().join("x.json");
        assert!(show(r, "s_0001", Some(&to)).unwrap().contains("1 条消息"));
        assert_eq!(util::read_json(&to), doc);
        assert!(show(r, "s_0001", Some(&to)).unwrap_err().contains("已存在") && show(r, "s_none", None).is_err());
    }
}
