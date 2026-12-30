//! File-backed message engine and per-domain query index.

pub mod actions;
pub mod api;
pub mod api_context;
pub mod artifacts;
pub mod attachment_store;
pub mod attachments;
pub mod attention;
pub(crate) mod background;
pub mod bindings_migration;
pub mod bot;
pub mod brain;
pub mod brain_api;
pub mod calendar;
pub mod card_store;
pub mod chat;
pub mod chat_attachments;
pub mod chat_pattern;
pub mod chat_permissions;
pub mod chat_queue;
pub mod chat_rows;
pub mod chat_runlog;
pub mod chat_runs;
pub mod chat_followup;
pub mod chat_log;
pub mod chat_turns;
pub mod config;
pub mod config_api;
pub mod context;
pub mod credentials;
pub mod demo;
pub(crate) mod doc_extract;
pub mod dispatch;
pub mod dispatch_migration;
pub(crate) mod dispatch_records;
pub mod domain_merge;
pub mod domain_map;
pub mod domain_pick;
pub mod draft_compose;
pub mod events;
pub mod evidence;
pub mod evolution;
pub mod external_live;
pub mod external_refs;
pub mod feedback;
pub mod feishu_bot;
pub mod feishu_ids;
pub mod file_preview;
pub mod files;
pub mod git_tools;
pub mod health;
pub mod hooks;
pub mod hooks_config;
pub mod html_views;
pub mod http;
pub mod i18n;
pub mod inbox_rows;
pub mod legacy;
pub mod local_path;
pub mod locale;
pub mod logs;
pub mod mcp;
pub mod mcp_binding;
pub mod memory;
pub mod merge_watch;
pub mod next_input;
pub mod note_vaults;
pub mod notes;
pub mod open_in;
pub mod outbox;
pub mod overview;
pub mod perf_cache;
pub mod personas;
pub mod platform;
pub mod plugin_package;
pub mod prompts;
pub mod projects;
pub mod proposals;
pub mod reclaim;
pub mod records;
pub mod remote;
pub mod remote_config;
pub mod repo_learning;
pub mod reply_voice;
pub mod root_init;
pub mod router;
pub mod rules;
pub mod runners;
pub mod runtime;
pub mod runtime_config;
pub mod search;
pub(crate) mod session_queue;
pub mod session_store;
pub mod sessions;
pub mod settings;
pub mod settings_migration;
pub mod setup_tools;
pub mod signals;
pub mod skills;
pub mod sources;
pub mod sources_api;
pub mod sources_migration;
pub mod store;
pub mod store_error;
pub mod sync;
pub mod t3_runner;
pub mod task_models;
pub mod task_session;
pub mod task_settings;
#[cfg(test)]
pub(crate) mod testkit;
pub mod timestamps;
pub mod tls;
pub mod todo_card;
pub mod todo_ids_migration;
pub(crate) mod todo_refs;
pub mod todos;
pub(crate) mod tool_args;
pub mod triage;
pub mod triage_ledger;
pub mod turn_host;
pub mod tz;
pub mod untrusted;
pub mod usage;
pub mod util;
pub mod verify;
pub mod voice;
pub mod worktrees;
pub mod websocket;
pub mod wechat_api;
pub mod wechat_policy;
pub mod wechat_suggest;

use std::collections::{HashMap, HashSet};

#[derive(Debug)]
pub struct Message {
    pub id: String,
    pub domain: String,
    pub channel: String,
    pub chat: String,
    pub time_us: i64,
}

#[derive(Debug, PartialEq)]
pub struct Response {
    pub status: &'static str,
    pub index: Option<usize>,
    pub indices: Vec<usize>,
}

impl Response {
    fn new(status: &'static str, index: Option<usize>, indices: Vec<usize>) -> Self {
        Self {
            status,
            index,
            indices,
        }
    }
}

#[derive(Default)]
pub struct Index {
    rows: Vec<Message>,
    by_id: HashMap<String, Vec<usize>>,
    by_chat: HashMap<(String, String, String), Vec<usize>>,
}

impl Index {
    pub fn new(rows: Vec<Message>) -> Self {
        let mut index = Self {
            rows,
            ..Self::default()
        };
        for (i, row) in index.rows.iter().enumerate() {
            index.by_id.entry(row.id.clone()).or_default().push(i);
            index
                .by_chat
                .entry((row.domain.clone(), row.channel.clone(), row.chat.clone()))
                .or_default()
                .push(i);
        }
        for group in index.by_chat.values_mut() {
            // Preserve the first occurrence of each ID, matching the Python contract.
            let mut seen = HashSet::new();
            group.retain(|i| seen.insert(index.rows[*i].id.clone()));
            group.sort_by(|a, b| {
                let a = &index.rows[*a];
                let b = &index.rows[*b];
                (a.time_us, &a.id).cmp(&(b.time_us, &b.id))
            });
        }
        index
    }

    pub fn lookup(&self, domain: &str, id: &str) -> Response {
        let Some(hits) = self.by_id.get(id) else {
            return Response::new("not_found", None, vec![]);
        };
        let Some(&i) = hits.iter().find(|&&i| self.rows[i].domain == domain) else {
            return Response::new("domain_mismatch", None, vec![]);
        };
        let target = &self.rows[i];
        let group = &self.by_chat[&(
            target.domain.clone(),
            target.channel.clone(),
            target.chat.clone(),
        )];
        let key = (target.time_us, &target.id);
        let split = group.partition_point(|&j| {
            let row = &self.rows[j];
            (row.time_us, &row.id) < key
        });
        let mut context = group[split.saturating_sub(8)..split].to_vec();
        context.extend(
            group[split..]
                .iter()
                .copied()
                .filter(|&j| {
                    let row = &self.rows[j];
                    row.id != id && (row.time_us, &row.id) > key
                })
                .take(4),
        );
        Response::new("ok", Some(i), context)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, domain: &str, channel: &str, time_us: i64) -> Message {
        Message {
            id: id.into(),
            domain: domain.into(),
            channel: channel.into(),
            chat: "same".into(),
            time_us,
        }
    }

    #[test]
    fn duplicate_ids_and_chats_do_not_cross_domains_or_channels() {
        let index = Index::new(vec![
            row("target", "a", "wechat", 2),
            row("target", "b", "wechat", 2),
            row("before", "b", "wechat", 1),
            row("secret", "a", "wechat", 1),
            row("other-channel", "b", "feishu", 1),
            row("after", "b", "wechat", 3),
        ]);
        assert_eq!(
            index.lookup("b", "target"),
            Response::new("ok", Some(1), vec![2, 5])
        );
        assert_eq!(
            index.lookup("c", "target"),
            Response::new("domain_mismatch", None, vec![])
        );
        assert_eq!(
            index.lookup("a", "missing"),
            Response::new("not_found", None, vec![])
        );
    }

    #[test]
    fn bounded_context_is_chronological_and_deduplicated() {
        let mut rows: Vec<_> = (0..30)
            .rev()
            .map(|n| row(&format!("m{n:02}"), "a", "wechat", n))
            .collect();
        rows.push(row("m14", "a", "wechat", 14));
        let index = Index::new(rows);
        let result = index.lookup("a", "m15");
        let ids: Vec<_> = result
            .indices
            .iter()
            .map(|&i| index.rows[i].id.as_str())
            .collect();
        assert_eq!(
            ids,
            [
                "m07", "m08", "m09", "m10", "m11", "m12", "m13", "m14", "m16", "m17", "m18", "m19"
            ]
        );
    }
}
