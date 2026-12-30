//! One upgrade pass per connection. Keep the work list and unreviewed evidence
//! outside the live inbox so old replies never count as new conversations.
use super::*;
use crate::{proposals, signals::Signals, todos::Todo, triage_ledger, util::arr};
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, path::PathBuf};

type Stamp = DateTime<FixedOffset>;

/// Failed attempts before a chat or a batch of IDs is given up. Counted only while the rest of the sync works, so
/// being offline costs nothing.
const MAX_FAILURES: u32 = 10;
const ID_BATCH: usize = 50;

mod stamp {
    use super::*;
    pub fn serialize<S: serde::Serializer>(t: &Stamp, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&t.to_rfc3339())
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Stamp, D::Error> {
        DateTime::parse_from_rfc3339(&String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

#[derive(Serialize, Deserialize)]
struct Pass {
    owner: String,
    #[serde(with = "stamp")]
    end: Stamp,
    unresolved: VecDeque<String>,
    resolve_next: bool,
    resolve_failures: u32,
    remaining: VecDeque<Chat>,
    pending: Vec<Candidate>,
}

#[derive(Serialize, Deserialize, Default)]
struct Chat {
    id: String,
    name: String,
    kind: String,
    sources: Vec<Source>,
    token: String,
    /// Start of the listing that `token` continues.
    start: String,
    failures: u32,
}

#[derive(Serialize, Deserialize)]
struct Source {
    id: String,
    #[serde(with = "stamp")]
    asked: Stamp,
    todo_id: String,
    revision: String,
    latest: Option<Value>,
    followup: Option<Value>,
    adjacent: Option<Value>,
    /// The listing has passed the question itself.
    reached: bool,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Candidate {
    pub todo_id: String,
    pub key: String,
    pub row: Value,
    revision: String,
}

fn revision(todo: &Todo) -> String {
    util::sha256(format!("{}\n{}", todo.raw, todo.details.join("\n")), 32)
}

fn eligible(todo: &Todo) -> bool {
    !todo.done
        && !todo.rejected
        && !todo.snoozed
        && !todo.details.iter().any(|d| util::is_match(r"(?:重开|闭环|完成|Reopened|Closed)\s*[（(]", d))
}

impl Candidate {
    pub fn matches(&self, todo: &Todo) -> bool {
        todo.id == self.todo_id
            && eligible(todo)
            && revision(todo) == self.revision
            && todo.source_ids.iter().any(|id| self.row["reply_to"] == *id)
    }
}

fn path(root: &Path, col: &Collector) -> PathBuf {
    let account = util::sha256(json!([col.domain, col.connection, col.config["profile"]]).to_string(), 20);
    root.join(col.out_rel()).join(format!("reply-backfill-v1-{account}.json"))
}

fn enabled(col: &Collector) -> bool {
    col.enabled()
        && cfg_bool(&col.config, "follow_open_todo_chats", true)
        && cfg_i64(&col.config, "max_followup_chats", 10) > 0
}

/// Revalidate at dispatch, including edits made since collection. Read-only:
/// only sync (under sync.lock) advances the checkpoint.
pub(crate) fn pending(root: &Path, col: &Collector, todos: &[Todo]) -> Vec<Candidate> {
    if !enabled(col) {
        return vec![];
    }
    let Ok(Some(pass)) = util::read_typed::<Pass>(&path(root, col)) else { return vec![] };
    if pass.pending.is_empty() {
        return vec![];
    }
    let profile = s(&col.config["profile"]);
    let key = if profile.trim().is_empty() { "default" } else { profile.trim() };
    let owner = s(&util::read_json(&root.join(SELF_CACHE))[key]["open_id"]);
    if !owner.is_empty() && pass.owner != util::sha256(owner.trim(), 32) {
        return vec![];
    }
    pass.pending
        .into_iter()
        .filter(|c| {
            (c.row["chat_type"] != "p2p" || cfg_bool(&col.config, "collect_recent_messages", true))
                && todos.iter().any(|t| c.matches(t))
                && proposals::active_session_for_todo(root, &col.domain, &c.todo_id).is_none()
        })
        .collect()
}

pub(super) struct Scan<'a> {
    pub root: &'a Path,
    pub col: &'a Collector,
    pub me: &'a str,
    pub now: Stamp,
    /// The live queries of this sync worked.
    pub healthy: bool,
    pub threads: &'a IndexMap<String, Vec<Value>>,
    pub live: &'a IndexMap<String, Value>,
}

impl Scan<'_> {
    fn start(&self, todos: &[Todo]) -> Pass {
        let mut sources = IndexMap::new();
        for todo in todos.iter().filter(|t| eligible(t)) {
            for id in todo.source_ids.iter().filter(|id| id.starts_with("om_")) {
                sources.insert(id.clone(), todo);
            }
        }
        let info = source_info(&self.root.join(self.col.out_rel()), &sources.keys().cloned().collect());
        let mut chats = IndexMap::<String, Chat>::new();
        let mut unresolved = VecDeque::new();
        for (id, todo) in sources {
            let Some(meta) = info.get(&id).filter(|m| time(&m["time"]).is_some()) else {
                unresolved.push_back(id);
                continue;
            };
            let Some(asked) = time(&meta["time"]).filter(|at| *at < self.now) else { continue };
            let (cid, kind) = (s(&meta["chat_id"]), s(&meta["chat_type"]));
            if kind == "p2p" && !cfg_bool(&self.col.config, "collect_recent_messages", true) {
                continue;
            }
            let chat = chats.entry(cid.clone()).or_insert_with(|| Chat {
                id: cid,
                name: s(&meta["chat_name"]),
                kind,
                ..Default::default()
            });
            chat.sources.push(Source::new(id, asked, todo));
        }
        Pass {
            owner: util::sha256(self.me, 32),
            end: self.now,
            unresolved,
            resolve_next: false,
            resolve_failures: 0,
            remaining: chats.into_values().collect(),
            pending: vec![],
        }
    }

    pub(super) fn step(&self, mut fetch: impl FnMut(Vec<String>) -> Result<Value>) -> Result<()> {
        if !enabled(self.col) {
            return Ok(());
        }
        let file = path(self.root, self.col);
        let saved = util::read_typed::<Pass>(&file)?.filter(|p| p.owner == util::sha256(self.me, 32));
        if saved.as_ref().is_some_and(|p| p.remaining.is_empty() && p.unresolved.is_empty() && p.pending.is_empty()) {
            return Ok(());
        }
        let starting = saved.is_none();
        let todos = Todos::new(self.root).list(&self.col.domain, false)?;
        let mut pass = saved.unwrap_or_else(|| self.start(&todos));
        let reviewed = triage_ledger::reviewed_ids(self.root, &self.col.domain);
        let seen: HashSet<String> =
            arr(&util::read_json(&self.root.join("state/event_state.json"))["prescreened_msg_ids"])
                .iter()
                .map(s)
                .collect();
        let converted = crate::todos::converted_for_domain(self.root, &self.col.domain)?;
        let before = pass.pending.len();
        let mut result = Ok(());
        // One chat/page batch per sync. Rotate failures so an inaccessible chat
        // cannot block the rest. Persist the cursor and candidates atomically.
        let had_work = !pass.remaining.is_empty() || !pass.unresolved.is_empty();
        if !pass.unresolved.is_empty() && (pass.resolve_next || pass.remaining.is_empty()) {
            pass.resolve_next = false;
            result = self.resolve(&mut pass, &todos, &mut fetch);
            pass.resolve_failures += u32::from(result.is_err() && self.healthy);
            if result.is_ok() || pass.resolve_failures >= MAX_FAILURES {
                pass.unresolved.drain(..pass.unresolved.len().min(ID_BATCH));
                pass.resolve_failures = 0;
            }
        } else if let Some(mut chat) = pass.remaining.pop_front() {
            pass.resolve_next = true;
            chat.sources
                .retain(|src| todos.iter().any(|t| t.id == src.todo_id && eligible(t) && revision(t) == src.revision));
            if !chat.sources.is_empty()
                && (chat.kind != "p2p" || cfg_bool(&self.col.config, "collect_recent_messages", true))
            {
                match self.collect(&mut chat, pass.end, &mut fetch) {
                    Ok(true) => pass.pending.extend(chat.sources.into_iter().filter_map(|src| self.candidate(src))),
                    Ok(false) => pass.remaining.push_back(chat),
                    Err(e) => {
                        // The saved page may be what failed: list this chat from the start again.
                        chat.token.clear();
                        chat.failures += u32::from(self.healthy);
                        if chat.failures < MAX_FAILURES {
                            pass.remaining.push_back(chat);
                        }
                        result = Err(e);
                    }
                }
            }
        }
        pass.pending.retain(|c| {
            let id = s(&c.row["id"]);
            !reviewed.contains(&c.key)
                && !seen.contains(&c.key)
                && !converted.contains(&id)
                && !self.live.get(&id).is_some_and(|row| row["reply_to"] == c.row["reply_to"])
                && todos.iter().any(|t| c.matches(t))
        });
        if had_work || starting || before != pass.pending.len() {
            util::write_private_json(&file, &json!(pass))?;
        }
        result
    }

    /// The original daily file can have expired before an old question was
    /// answered. Resolve only the IDs still owned by open to-dos in this domain.
    fn resolve(
        &self,
        pass: &mut Pass,
        todos: &[Todo],
        fetch: &mut impl FnMut(Vec<String>) -> Result<Value>,
    ) -> Result<()> {
        let targets: HashMap<_, _> = pass
            .unresolved
            .iter()
            .take(ID_BATCH)
            .filter_map(|id| {
                let todo = todos.iter().find(|t| eligible(t) && t.source_ids.contains(id))?;
                Some((id.as_str(), todo))
            })
            .collect();
        if !targets.is_empty() {
            for host in fetch_by_id(targets.keys().copied().collect(), fetch)? {
                let id = s(&host["message_id"]);
                let Some(todo) = targets.get(id.as_str()) else { continue };
                let Some(asked) = time(&host["create_time"]).filter(|at| *at < pass.end) else { continue };
                let mut src = Source::new(id, asked, todo);
                let chat = s(&host["chat_id"]);
                let kind = s(&host["chat_type"]);
                if kind == "p2p" && !cfg_bool(&self.col.config, "collect_recent_messages", true) {
                    continue;
                }
                let root = normalize_message(&host, "todo_history", "", &kind, Some(self.me));
                for row in later_replies(&host["thread_replies"], &host, &root, Some(self.me)) {
                    src.consider(&row, pass.end - Duration::days(30), pass.end, false);
                }
                if chat.is_empty() {
                    if let Some(c) = self.candidate(src) {
                        pass.pending.push(c);
                    }
                } else {
                    pass.remaining.push_back(Chat {
                        id: chat,
                        name: s(&root["chat_name"]),
                        kind,
                        sources: vec![src],
                        ..Default::default()
                    });
                }
            }
        }
        Ok(())
    }

    fn collect(
        &self,
        chat: &mut Chat,
        end: Stamp,
        fetch: &mut impl FnMut(Vec<String>) -> Result<Value>,
    ) -> Result<bool> {
        let floor = end - Duration::days(30);
        let p2p = chat.kind == "p2p";
        let iso = |t: Stamp| t.to_rfc3339_opts(SecondsFormat::Secs, false);
        if chat.token.is_empty() {
            chat.start = iso(chat.sources.iter().map(|s| s.asked).min().unwrap().max(floor));
            for src in &mut chat.sources {
                (src.reached, src.adjacent) = (false, None);
            }
        }
        if chat.token.is_empty() && !p2p {
            // Reuse the expansion performed by normal sync. Older open groups
            // outside its follow-up limit need a targeted lookup too.
            let missing: Vec<_> = chat
                .sources
                .iter()
                .filter(|src| !self.threads.contains_key(&src.id))
                .map(|src| src.id.clone())
                .collect();
            let mut extra = LateReplies::default();
            if !missing.is_empty() {
                let info = Followup {
                    name: chat.name.clone(),
                    kind: chat.kind.clone(),
                    earliest: None,
                    open_sources: missing,
                };
                extra = late_replies(
                    &IndexMap::from([(chat.id.clone(), info)]),
                    &HashSet::new(),
                    &HashSet::new(),
                    Some(self.me),
                    &runtime::strings(&["--page-all", "--page-limit", "5", "--page-size", "50"]),
                    &mut *fetch,
                );
            }
            if let Some((_, e)) = extra.failed.first() {
                if !self.healthy || chat.failures + 1 < MAX_FAILURES {
                    return Err(e.clone());
                }
                // Last attempt: do without the unreadable threads rather than without the whole chat.
                chat.sources.retain(|src| extra.failed.iter().all(|(id, _)| *id != src.id));
                if chat.sources.is_empty() {
                    return Ok(true);
                }
            }
            for src in &mut chat.sources {
                if let Some(rows) = self.threads.get(&src.id).or_else(|| extra.rows.get(&src.id)) {
                    for row in rows {
                        src.consider(row, floor, end, false);
                    }
                }
            }
        }
        // Flat quoted replies are not included in a root's thread. In a direct
        // conversation we also need the intervening messages to prove adjacency.
        let mut args = runtime::strings(&[
            "im",
            if p2p { "+chat-messages-list" } else { "+messages-search" },
            "--chat-id",
            &chat.id,
            "--start",
            &chat.start,
            "--end",
            &iso(end),
            "--page-all",
            "--page-limit",
            "5",
            "--page-size",
            "50",
        ]);
        // Oldest first: the order of the listing tells what followed the question within the same minute.
        args.extend(runtime::strings(&if p2p { ["--order", "asc"] } else { ["--sender", self.me] }));
        if !chat.token.is_empty() {
            args.extend(runtime::strings(&["--page-token", &chat.token]));
        }
        let data = fetch(args)?;
        let mut rows = normalize(&data, &format!("todo_followup:{}", chat.id), &chat.name, &chat.kind, Some(self.me));
        rows.sort_by_key(|row| time(&row["create_time"]));
        for row in &rows {
            if row["chat_id"] != chat.id {
                continue;
            }
            for src in &mut chat.sources {
                src.consider(row, floor, end, p2p);
            }
        }
        if data["has_more"] != true {
            return Ok(true);
        }
        let token = s(&first_present(&[&data["page_token"], &data["next_page_token"]]));
        if token.is_empty() || token == chat.token {
            return Err("incomplete Feishu reply page".into());
        }
        chat.token = token;
        Ok(false)
    }

    fn candidate(&self, src: Source) -> Option<Candidate> {
        let mut row = src.latest.or(src.adjacent)?;
        let signals = Signals::default();
        if row["sender_id"] != self.me
            || !signals.actionable(&row, "feishu")
            || signals.is_noise_for_chat(&row, "feishu", true)
        {
            return None;
        }
        if util::present(&row["reply_to"]) && row["reply_to"] != src.id {
            return None;
        }
        row["reply_to"] = json!(src.id);
        row["source_tag"] = json!("todo_history");
        if let Some(later) = src.followup.filter(|r| r["id"] != row["id"] && time(&r["create_time"]) >= time(&row["create_time"])) {
            row["later_reply"] =
                json!({"at":later["create_time"], "direction":later["direction"], "content":later["content"]});
        }
        let key = crate::signals::feishu_reply_key(&row)?;
        Some(Candidate { todo_id: src.todo_id, revision: src.revision, key, row })
    }
}

impl Source {
    fn new(id: String, asked: Stamp, todo: &Todo) -> Self {
        Self {
            id,
            asked,
            todo_id: todo.id.clone(),
            revision: revision(todo),
            latest: None,
            followup: None,
            adjacent: None,
            reached: false,
        }
    }

    /// Rows come oldest first. Their times have minute precision, so within the minute of the question a row counts
    /// only when it is linked to the question or listed after it.
    fn consider(&mut self, row: &Value, floor: Stamp, end: Stamp, p2p: bool) {
        if row["id"] == self.id {
            self.reached = true;
            return;
        }
        let Some(at) = time(&row["create_time"]) else { return };
        let linked = row["reply_to"] == self.id;
        if at < self.asked || (at == self.asked && !linked && !self.reached) || at < floor || at > end {
            return;
        }
        let not_older = |prev: &Option<Value>| prev.as_ref().and_then(|r| time(&r["create_time"])).is_none_or(|t| at >= t);
        if (linked || p2p) && not_older(&self.followup) {
            self.followup = Some(row.clone());
        }
        if linked && row["direction"] == "out" {
            if not_older(&self.latest) {
                self.latest = Some(row.clone());
            }
        } else if p2p && self.asked >= floor && at - self.asked <= Duration::hours(24) && self.adjacent.is_none() {
            self.adjacent = Some(row.clone());
        }
    }
}
