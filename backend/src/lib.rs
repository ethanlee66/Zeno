//! File-backed message engine and domain-isolated query index.

pub mod actions;
pub mod api;
pub mod artifacts;
pub mod attachments;
pub mod auto_mode;
pub mod bindings_migration;
pub mod bot;
pub mod brain;
pub mod calendar;
pub mod chat;
pub mod chat_attachments;
pub mod chat_permissions;
pub mod chat_queue;
pub mod chat_runlog;
pub mod chat_followup;
pub mod chat_spawns;
pub mod config;
pub mod config_api;
pub mod context;
pub mod demo;
pub(crate) mod doc_extract;
pub mod domain_guard;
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
pub mod file_preview;
pub mod files;
pub mod hooks;
pub mod html_views;
pub mod i18n;
pub mod legacy;
pub mod logs;
pub mod mcp;
pub mod memory;
pub mod merge_watch;
pub mod next_input;
pub mod notes;
pub mod outbox;
pub mod overview;
pub mod personas;
pub mod platform;
pub mod plugin_package;
pub mod prompts;
pub mod projects;
pub mod proposals;
pub mod reclaim;
pub mod remote;
pub mod reply_voice;
pub mod root_init;
pub mod rules;
pub mod runners;
pub mod runtime;
pub mod search;
pub mod sessions;
pub mod settings_migration;
pub mod setup_tools;
pub mod signals;
pub mod skills;
pub mod sources;
pub mod sources_api;
pub mod sources_migration;
pub mod store;
pub mod sync;
pub mod task_groups;
pub mod task_lessons;
pub mod task_models;
pub mod task_session;
#[cfg(test)]
pub(crate) mod testkit;
pub mod timestamps;
pub mod todo_ids_migration;
pub mod todos;
pub(crate) mod tool_args;
pub mod triage_ledger;
pub mod tz;
pub mod untrusted;
pub mod usage;
pub mod util;
#[cfg(feature = "wechat-vault")]
pub mod vault;
pub mod verify;
pub mod worktrees;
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

#[derive(Debug)]
pub enum Query {
    Domain { domain: String },
    Lookup { domain: String, id: String },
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
    by_domain: HashMap<String, Vec<usize>>,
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
                .by_domain
                .entry(row.domain.clone())
                .or_default()
                .push(i);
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

    pub fn query(&self, query: Query) -> Response {
        match query {
            Query::Domain { domain } => Response::new(
                "ok",
                None,
                self.by_domain.get(&domain).cloned().unwrap_or_default(),
            ),
            Query::Lookup { domain, id } => {
                let Some(hits) = self.by_id.get(&id) else {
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
            index.query(Query::Lookup {
                domain: "b".into(),
                id: "target".into()
            }),
            Response::new("ok", Some(1), vec![2, 5])
        );
        assert_eq!(
            index.query(Query::Lookup {
                domain: "c".into(),
                id: "target".into()
            }),
            Response::new("domain_mismatch", None, vec![])
        );
        assert_eq!(
            index.query(Query::Lookup {
                domain: "a".into(),
                id: "missing".into()
            }),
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
        let result = index.query(Query::Lookup {
            domain: "a".into(),
            id: "m15".into(),
        });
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
