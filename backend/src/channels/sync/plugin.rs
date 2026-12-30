//! WeChat collector plugin host (`zeno-collector-v1`, docs/design/collector-plugins.md). The plugin only hands over
//! messages and a cursor; de-duplication, privacy policy, redaction and routing all happen here, before anything is
//! written. The program comes from a package the owner installed and runs like a runner plugin (stripped env, no shell),
//! without `ZENO_ROOT`.
//!
//! `plugin_package` verifies the uploaded zip, `install` installs, tests and removes it, `host` runs the program, `intake`
//! decides what of a page is kept, `fetch` asks for one attachment, `search` looks through the source, this file is the
//! sync loop.
mod fetch;
mod host;
mod install;
mod intake;
mod search;

pub(crate) use fetch::{Fetched, can_fetch, fetch, may_fetch};
pub use host::valid_options;
pub use install::{inspect_api, install_api, is_installed, status_api, test_api, uninstall_api};
pub use crate::base::plugin_package::MAX_ZIP_BYTES;
pub use intake::{CHATS_FILE, KnownChats, WATCH_FILE, chat_ignored, chats, watch_files};
pub use search::search;

use super::{cfg_i64, retained_set, wechat::load_seen};
use crate::base::{config::{Domains, Rules}, i18n, util::{self, Result, s}, wechat_policy::Policy};
use chrono::Local;
use host::{Failure, Host, diagnostic, plugin_warnings};
use intake::{Intake, MAX_CHATS, Row, merge_chats, recent, watch_list};
use indexmap::IndexMap;
use serde_json::{Value, json};
use std::{path::Path, time::{Duration, Instant}};

/// `seen_ids.json` key of the plugin's collected message ids.
const SEEN_KEY: &str = "wechat:plugin";
const PULL_SECS: f64 = 120.0;
/// Pages are started only this long into a sync. Each one still gets its full [`PULL_SECS`], so a long backlog ends in
/// `backlog`, never in a plugin killed halfway and reported as failing.
const PAGING_SECS: f64 = 60.0;
/// Upper bound for the plugin's share of one sync (manifest and every page).
pub const SYNC_BUDGET_SECS: f64 = PAGING_SECS + PULL_SECS;
const PAGE_LIMIT: usize = 200;
/// Near `max_messages_per_sync` pages do not shrink below this: most rows may be ones the policy drops.
const MIN_PAGE_LIMIT: usize = 50;
const MAX_PAGES: usize = 100;
const MAX_CURSOR_BYTES: usize = 64 * 1024;
pub const LOOKBACK_HOURS: (i64, i64) = (1, 720);
pub const MAX_MESSAGES: (i64, i64) = (1, 2000);

/// Whether sources.json `wechat` has the collector plugin switched on.
pub fn enabled(wechat: &Value) -> bool { wechat["plugin"]["enabled"] == true }

/// What the plugin contributed to one WeChat sync. Its messages are already written when this is returned.
pub struct PluginPull {
    pub new_count: usize, pub state: String, pub message: String, pub backlog: bool,
    /// `cursors.wechat_plugin` after the last written page; `None` = keep the stored one.
    pub cursor: Option<Value>,
    /// Recent chats as reported (official / file-transfer chats already filtered); `None` = none reported.
    pub chats: Option<Vec<Value>>,
    /// The plugin reported more chats than are kept.
    pub chats_cut: bool,
    /// Files whose change means new messages; `None` = the sync did not reach the last page, keep the stored list.
    pub watch: Option<Vec<String>>,
    pub errors: Vec<String>, pub warnings: Vec<String>,
}
impl Default for PluginPull {
    fn default() -> Self {
        Self { new_count: 0, state: "disabled".into(), message: String::new(), backlog: false, cursor: None, chats: None, chats_cut: false, watch: None, errors: vec![], warnings: vec![] }
    }
}

/// Ids the last two days' files already hold: a sync killed after writing a page has not saved its seen ids.
fn written_ids(root: &Path) -> Vec<String> {
    [1, 0].iter().flat_map(|back| util::jsonl(&root.join(format!("inbox/wechat/processed-{}.jsonl", (Local::now() - chrono::Duration::days(*back)).format("%Y-%m-%d")))))
        .filter(|r| r["source"] == "plugin").map(|r| s(&r["id"])).collect()
}

/// Pulls pages until `max_messages_per_sync` messages were stored (rows the policy drops do not count, so a busy denied
/// chat cannot use the batch up), the plugin has no more, or [`PAGING_SECS`] are over. A page is never cut: the batch may
/// end slightly above the maximum.
/// `write` stores one page; it runs before the next page is requested, because asking with a newer cursor lets the
/// plugin discard what came before it. `stored` is `cursors.wechat_plugin`.
#[allow(clippy::too_many_arguments)]
pub fn pull(root: &Path, section: &Value, policy_path: &Path, reg: &Domains, rules: &Rules, seen: &mut Value, stored: &Value, write: &mut dyn FnMut(&[Value]) -> Result<()>) -> PluginPull {
    let mut out = PluginPull { state: "ready".into(), ..PluginPull::default() };
    if let Err(f) = pull_pages(root, section, policy_path, (reg, rules), seen, stored, write, &mut out) {
        out.message = f.text();
        out.errors.push(format!("plugin: {}", out.message));
        out.state = f.state;
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn pull_pages(root: &Path, section: &Value, policy_path: &Path, (reg, rules): (&Domains, &Rules), seen: &mut Value, stored: &Value, write: &mut dyn FnMut(&[Value]) -> Result<()>, out: &mut PluginPull) -> std::result::Result<(), Failure> {
    let paging_ends = Instant::now() + Duration::from_secs_f64(PAGING_SECS);
    let policy = Policy::load(policy_path).map_err(Failure::new)?;
    let host = Host::installed(root, &section["options"])?;
    let id = s(&host.manifest()?["id"]);
    let intake = Intake::new(root, &policy, reg, rules, host.id_prefix);
    let warn = |out: &mut PluginPull, w: String| if !out.warnings.contains(&w) { out.warnings.push(w); };
    if intake.chats.invalid() { warn(out, i18n::t(root, "plugin.bad_policy", &[])); }
    let bounded = |key: &str, default: i64, (min, max): (i64, i64)| cfg_i64(section, key, default).clamp(min, max);
    let since = Local::now().timestamp() - bounded("lookback_hours_initial", 24, LOOKBACK_HOURS) * 3600;
    let max = bounded("max_messages_per_sync", 200, MAX_MESSAGES) as usize;
    // Another plugin's cursor means nothing to this one: start from `since`.
    let mut cursor = if stored["command_id"] == id.as_str() && stored["cursor"].is_object() { stored["cursor"].clone() } else { Value::Null };
    let mut known = load_seen(seen, SEEN_KEY);
    known.extend(written_ids(root));
    let (mut bad, mut unjudged, mut chats) = (0usize, 0usize, IndexMap::new());
    let mut result = Ok(());
    for _ in 0..MAX_PAGES {
        if out.new_count >= max || Instant::now() >= paging_ends { break; }
        let limit = (max - out.new_count).clamp(MIN_PAGE_LIMIT.min(max), PAGE_LIMIT);
        let input = json!({"cursor": cursor, "since": since, "limit": limit}).to_string();
        let page = match host.call("pull", PULL_SECS, Some(&input)) { Ok(p) => p, Err(f) => { result = Err(f); break; } };
        let (Some(rows), next) = (page["messages"].as_array(), &page["cursor"]) else { result = Err(host.tr("plugin.bad_page", &[])); break; };
        if !next.is_object() || next.to_string().len() > MAX_CURSOR_BYTES { result = Err(host.tr("plugin.bad_cursor", &[])); break; }
        let (mut items, mut fresh): (Vec<Value>, _) = (vec![], known.clone());
        let classified = rows.iter().try_for_each(|m| {
            match intake.row(m, &fresh)? {
                Row::Bad => bad += 1,
                Row::Dropped => {}
                Row::Unjudged => unjudged += 1,
                Row::Kept(item) => { fresh.insert(s(&item["id"])); items.push(item); }
            }
            Ok::<_, String>(())
        });
        if let Err(e) = classified.and_then(|()| if items.is_empty() { Ok(()) } else { write(&items) }) {
            result = Err(host.tr("plugin.write_failed", &[("error", &diagnostic(&e, 200))]));
            break;
        }
        // Written: only now may the page count as seen and the cursor move past it.
        known = fresh;
        seen[SEEN_KEY] = retained_set(&known, 15000);
        out.new_count += items.len();
        out.cursor = Some(json!({"command_id": id, "cursor": next}));
        merge_chats(&mut chats, &page);
        for w in plugin_warnings(&page["warnings"]) { warn(out, w); }
        out.backlog = page["has_more"] == true;
        if !out.backlog { out.watch = Some(watch_list(&page)); break; }
        if rows.is_empty() && *next == cursor { result = Err(host.tr("plugin.no_progress", &[])); break; }
        cursor = next.clone();
    }
    if bad > 0 { warn(out, i18n::t(root, "plugin.skipped_rows", &[("n", &bad.to_string())])); }
    if unjudged > 0 { warn(out, i18n::t(root, "plugin.mentions_unknown", &[("n", &unjudged.to_string())])); }
    out.chats_cut = chats.len() >= MAX_CHATS;
    if !chats.is_empty() { out.chats = Some(recent(&policy.raw, chats.values())); }
    result
}

#[cfg(test)]
mod tests;
