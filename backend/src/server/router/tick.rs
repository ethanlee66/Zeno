//! `--mode tick`: the supervisor starts one every 30 s and when a WeChat file changes. A tick syncs only the sources
//! that are due, then calls the AI for a workspace only when its held messages are due, so most ticks cost almost
//! nothing. Everything a tick knows is in `state/event_state.json`: held messages are simply not marked as seen.
use super::{guards::{Dispatch, Guard, Held, deliver_catchup, idle_note, mark_seen, read_state, scan, send_batch, sent_note, set}, *};
use crate::{base::{chat_rows, sources}, data::todos::Todos, channels::wechat_api, intake::triage};
use indexmap::IndexMap;
use std::collections::HashSet;

/// Seconds between two syncs of a connection that delivers messages (Feishu, mail, WeCom, [`chat_rows::KINDS`]), and of
/// WeChat through a collector plugin that names no files to watch.
const SYNC_SECS: i64 = 120;
/// WeChat without working file watchers / with them (then a poll only catches what a watcher missed).
const WECHAT_POLL_SECS: i64 = 60;
const WECHAT_WATCHED_SECS: i64 = 300;
/// A sync this close to its time runs now, else it would always slip to the next 30 s tick.
const SYNC_SLACK_SECS: i64 = 10;
/// Longest pause after failed syncs; a rejected login goes straight to it, so the account is not locked.
const SYNC_BACKOFF_MAX_SECS: i64 = 1800;
/// Pauses after the first, second and every later failed AI run of a workspace.
const AI_BACKOFF_SECS: [i64; 3] = [180, 600, 1800];
/// A conversation that asks the owner something is triaged once it has been quiet this long ...
const QUIET_SECS: i64 = 120;
/// ... and at the latest this long after its first such message.
const FAST_CAP_SECS: i64 = 300;
/// An idle tick refreshes `last_prescreen_at` only this often.
const IDLE_WRITE_SECS: i64 = 300;
/// A stream marks its connection for a sync at most this often.
pub(super) const DIRTY_MARK_SECS: i64 = 3;

/// The outside world of a tick, replaced in tests.
struct Io<'a> { sync: &'a mut dyn FnMut(&str) -> Value, send: &'a mut Dispatch<'a>, clock: &'a dyn Fn() -> i64 }

pub fn run(root: &Path, cfg: &Value, options: &Options) -> Result<Value> {
    // Before the lock: a running tick must see it, and a busy one must not lose it.
    if options.wechat_changed && !options.dry_run { mark_wechat_changed(root)?; }
    let Some(_lock) = util::Lock::wait(&root.join("state/locks/router.lock"), 0.0)? else { return Ok(json!({"ok": true, "busy": true})) };
    let mut guard = Guard::new(root, cfg, options);
    let result = tick(root, cfg, options, &mut Io {
        sync: &mut |only| guard.run_sync(only), send: &mut |d, src, v, id| webhook(root, cfg, d, src, v, id, false), clock: &|| Local::now().timestamp(),
    });
    if let Some(sync) = guard.sync_summary() && let Err(e) = health::update(root, cfg, None, None, Some(&sync), true) {
        log_error(root, &format!("Health update failed: {}", redact(&e, 160)));
    }
    result
}

/// `wechat_dirty_seq` tells a change during a sync from the one that started it.
fn mark_wechat_changed(root: &Path) -> Result<()> {
    update_state(root, |st| {
        st["wechat_dirty"] = json!(true);
        st["wechat_dirty_seq"] = json!(integer(&st["wechat_dirty_seq"], 0) + 1);
        remove(st, "wechat_watch_deaf");
    })
}

/// Asks the next tick to sync `connection` (a realtime event arrived on it).
pub(super) fn mark_sync_dirty(root: &Path, connection: &str) -> Result<()> {
    update_state(root, |st| set_in(st, "sync_dirty", connection, json!(Local::now().timestamp())))
}

fn remove(st: &mut Value, key: &str) { if let Some(o) = st.as_object_mut() { o.remove(key); } }
fn set_in(st: &mut Value, map: &str, key: &str, value: Value) {
    st[map] = object(&st[map]);
    st[map][key] = value;
}
fn remove_in(st: &mut Value, map: &str, key: &str) { if let Some(o) = st[map].as_object_mut() { o.remove(key); } }

fn tick(root: &Path, cfg: &Value, options: &Options, io: &mut Io<'_>) -> Result<Value> {
    let dry = options.dry_run;
    if cfg["triage_prescreen"]["enabled"] == false || (!dry && !in_active_hours(cfg, (io.clock)())) { return Ok(json!({"ok": true, "skipped": true})); }
    let reg = Todos::new(root).registry()?;
    let (doc, collectors) = sources::load(root, &reg)?;
    let synced = if dry || options.skip_sync { vec![] } else { sync_due(root, &doc["wechat"], &collectors, options.wechat_watched, io)? };

    let state = read_state(root)?;
    let mut seen = set(&state["prescreened_msg_ids"]);
    let found = scan(root, &reg, &collectors, &seen, (io.clock)());
    let slow_wait = integer(&cfg["triage_prescreen"]["interval_minutes"], 30).max(5) * 60;
    let mut pending: HashSet<String> = found.held.values().flatten().map(|h| h.id.clone()).collect();
    let mut catchups = object(&state["catchup_pending"]);
    let (mut ok, mut held, mut due_times, mut dispatched) = (true, json!({}), json!({}), json!({}));
    let (mut sent_count, mut failed_count, mut left_count) = (0usize, 0usize, 0usize);
    for domain in reg.domains.iter().map(|d| d.id.as_str()) {
        let items = found.held.get(domain).map_or(&[][..], Vec::as_slice);
        let (due, now) = (due_at(items, slow_wait), (io.clock)());
        if !items.is_empty() {
            held[domain] = json!(items.len());
            due_times[domain] = json!(iso_at(due));
        }
        let waits = catchups.get(domain).is_some();
        if dry || !(waits || (!items.is_empty() && now >= due)) || backing_off(&state, domain, now) || triage::cooling_down(root, cfg, domain, now) { continue; }
        let mut progress = true;
        let delivered = if let Some(sent) = deliver_catchup(&mut catchups, domain, io.send) {
            dispatched[domain] = json!("catchup_guard");
            sent
        } else {
            dispatched[domain] = json!("prescreen_guard");
            let (sent, left) = send_batch(root, domain, items, false, io.send);
            // A run that got to none of its messages would be repeated after every cool-down: pause like after a failure.
            progress = left.len() < items.len();
            sent_count += items.len();
            if sent { left_count += left.len(); } else { failed_count += left.len(); }
            held[domain] = json!(left.len());
            for h in items { if !left.contains(&h.id) { pending.remove(&h.id); } }
            sent
        };
        ok &= delivered;
        // Written after every workspace: the next one may take minutes.
        let done_at = (io.clock)();
        update_state(root, |st| {
            settle(st, domain, delivered && progress, done_at);
            mark_seen(st, &found.all, &pending);
            if waits && delivered {
                remove_in(st, "catchup_pending", domain);
                if st["catchup_pending"].as_object().is_some_and(serde_json::Map::is_empty) { st["last_catchup_result"] = json!("triggered_ai"); }
            }
        })?;
        seen.extend(found.all.iter().filter(|i| !pending.contains(*i)).cloned());
    }
    if !dry {
        let note = if sent_count > 0 { sent_note(sent_count, failed_count, left_count) }
            else if !pending.is_empty() { format!("holding ({} msgs)", pending.len()) } else { idle_note(found.noise) };
        let now = (io.clock)();
        let stale = parse_time(&state["last_prescreen_at"]).is_none_or(|t| !(0..IDLE_WRITE_SECS).contains(&(now - t.timestamp())));
        let news = sent_count > 0 || (!pending.is_empty() && state["last_prescreen_result"] != note.as_str())
            || found.all.iter().any(|i| !seen.contains(i) && !pending.contains(i));
        const RETIRED: [&str; 2] = ["last_watch_trigger_at", "watch_pending_wechat"];
        if news || stale || RETIRED.iter().any(|k| state.get(*k).is_some()) {
            update_state(root, |st| {
                for k in RETIRED { remove(st, k); }
                mark_seen(st, &found.all, &pending);
                st["last_prescreen_at"] = json!(iso_at(now));
                st["last_prescreen_result"] = json!(note);
            })?;
        }
    }
    let mut out = json!({"ok": ok, "synced": synced, "held": held, "due_at": due_times, "dispatched": dispatched});
    if dry { out["dry_run"] = json!(true); }
    Ok(out)
}

fn iso_at(t: i64) -> String { Local.timestamp_opt(t, 0).single().map(|t| iso(t.fixed_offset())).unwrap_or_default() }

/// When a workspace's held messages go to the AI: its oldest one waits at most `slow_wait`. Once someone asks the owner
/// something, that conversation only has to be quiet for [`QUIET_SECS`], [`FAST_CAP_SECS`] after the first such message at the latest.
fn due_at(held: &[Held], slow_wait: i64) -> i64 {
    let slow = held.iter().map(|h| h.at).min().unwrap_or(0) + slow_wait;
    let Some(first_fast) = held.iter().filter(|h| h.fast).map(|h| h.at).min() else { return slow };
    let chats: HashSet<&str> = held.iter().filter(|h| h.fast).map(|h| h.chat_key.as_str()).collect();
    let latest = held.iter().filter(|h| chats.contains(h.chat_key.as_str())).map(|h| h.at).max().unwrap_or(0);
    slow.min(latest + QUIET_SECS).min(first_fast + FAST_CAP_SECS)
}

/// A pause longer than any we set means the clock was turned back.
fn paused_until(until: i64, now: i64) -> bool { (1..=SYNC_BACKOFF_MAX_SECS).contains(&(until - now)) }

fn backing_off(state: &Value, domain: &str, now: i64) -> bool { paused_until(integer(&state["triage_backoff"][domain]["until"], 0), now) }

/// Books the result of one AI run in `triage_backoff`.
pub(super) fn settle(st: &mut Value, domain: &str, ok: bool, now: i64) {
    if ok { return remove_in(st, "triage_backoff", domain); }
    let failures = integer(&st["triage_backoff"][domain]["failures"], 0) + 1;
    let pause = AI_BACKOFF_SECS[(failures as usize - 1).min(AI_BACKOFF_SECS.len() - 1)];
    set_in(st, "triage_backoff", domain, json!({"failures": failures, "until": now + pause}));
}

#[derive(Clone, Copy, PartialEq)]
enum SyncEnd { Ok, Failed, Auth }

/// How a finished `zeno-sync` went for the sources it was asked for; a partial result is a success.
fn sync_end(doc: &Value, source_keys: &[&str]) -> SyncEnd {
    let infos: Vec<_> = source_keys.iter().map(|k| &doc["sources"][*k]).collect();
    if infos.iter().any(|i| health::source_kind(i) == "auth") { SyncEnd::Auth }
    else if doc["ok"] == false || infos.iter().any(|i| i["status"] == "error") { SyncEnd::Failed }
    else { SyncEnd::Ok }
}

/// `rec` = `tick_sync.<key>`. The pause after a failure also holds for a source marked dirty.
fn sync_is_due(rec: &Value, dirty: bool, interval: i64, now: i64) -> bool {
    if integer(&rec["failures"], 0) > 0 { return !paused_until(integer(&rec["next_at"], 0), now); }
    let age = now - integer(&rec["at"], 0);
    dirty || age < 0 || age + SYNC_SLACK_SECS >= interval
}

fn record_sync(st: &mut Value, key: &str, end: SyncEnd, interval: i64, now: i64) {
    let failures = if end == SyncEnd::Ok { 0 } else { integer(&st["tick_sync"][key]["failures"], 0) + 1 };
    let pause = match end {
        SyncEnd::Ok => interval,
        SyncEnd::Failed => (120 << failures.min(4)).min(SYNC_BACKOFF_MAX_SECS),
        SyncEnd::Auth => SYNC_BACKOFF_MAX_SECS,
    };
    set_in(st, "tick_sync", key, json!({"at": now, "failures": failures, "next_at": now + pause}));
}

/// Syncs what is due, WeChat first, then the connections side by side. Returns what ran. A busy `zeno-sync` was not an
/// attempt; the rest would only wait for the same lock, so it stays due for the next tick.
fn sync_due(root: &Path, wechat: &Value, collectors: &[sources::Collector], watched: bool, io: &mut Io<'_>) -> Result<Vec<String>> {
    let mut ran = vec![];
    if wechat["enabled"] == true {
        let state = read_state(root)?;
        let plugin = crate::channels::sync::plugin::enabled(wechat);
        let watched = watched && state["wechat_watch_deaf"] != true && (!plugin || !array(&state["wechat_watch_files"]).is_empty());
        let interval = if watched { WECHAT_WATCHED_SECS } else if plugin { SYNC_SECS } else { WECHAT_POLL_SECS };
        let dirty = state["wechat_dirty"] == true;
        if sync_is_due(&state["tick_sync"]["wechat"], dirty, interval, (io.clock)()) {
            let doc = (io.sync)("wechat");
            if doc["busy"] == true { return Ok(ran); }
            ran.push("wechat".into());
            let (end, info, files, now) = (sync_end(&doc, &["wechat"]), &doc["sources"]["wechat"], wechat_api::watch_files(root, wechat), (io.clock)());
            update_state(root, |st| {
                record_sync(st, "wechat", end, interval, now);
                st["wechat_watch_files"] = json!(files);
                if end != SyncEnd::Ok { return; }
                let changed_meanwhile = st["wechat_dirty_seq"] != state["wechat_dirty_seq"];
                // A plugin that names no files keeps its even pace.
                let backlog = info["plugin_backlog"] == true && !files.is_empty();
                if backlog { st["wechat_dirty"] = json!(true); } else if !changed_meanwhile { remove(st, "wechat_dirty"); }
                // A plain poll found messages no watcher reported: poll often until a watcher proves it works.
                let found = integer(&info["plugin_new_count"], 0);
                if watched && plugin && !dirty && !changed_meanwhile && found > 0 { st["wechat_watch_deaf"] = json!(true); }
            })?;
        }
    }
    let state = read_state(root)?;
    if wechat["enabled"] != true || state.get("wechat_watch_files").is_none() {
        let files = json!(wechat_api::watch_files(root, wechat));
        if state.get("wechat_watch_files") != Some(&files) { update_state(root, |st| st["wechat_watch_files"] = files)?; }
    }

    let mut connections: IndexMap<&str, Vec<&str>> = IndexMap::new();
    for c in collectors.iter().filter(|c| c.enabled() && (matches!(c.kind.as_str(), "feishu" | "mail" | "wecom") || chat_rows::of_kind(&c.kind).is_some())) {
        connections.entry(&c.connection).or_default().push(&c.source_key);
    }
    let (state, started) = (read_state(root)?, (io.clock)());
    let due: Vec<_> = connections.iter().filter(|(id, _)| sync_is_due(&state["tick_sync"][**id], !state["sync_dirty"][**id].is_null(), SYNC_SECS, started)).collect();
    // Side by side: triage waits for the slowest connection, not for all of them in turn.
    let together = if due.len() > 1 { (io.sync)(&due.iter().map(|(id, _)| **id).collect::<Vec<_>>().join(",")) } else { Value::Null };
    if together["busy"] == true { return Ok(ran); }
    for (id, source_keys) in due {
        // When the whole run failed (say one connection hung until the time was up), each shows on its own how it is.
        let alone = if together["ok"] == true { None } else { Some((io.sync)(id)) };
        let doc = alone.as_ref().unwrap_or(&together);
        if doc["busy"] == true { return Ok(ran); }
        ran.push(id.to_string());
        let mark = &state["sync_dirty"][*id];
        let (end, now) = (sync_end(doc, source_keys), (io.clock)());
        update_state(root, |st| {
            record_sync(st, id, end, SYNC_SECS, now);
            if let Some(o) = st["tick_sync"].as_object_mut() { o.retain(|k, _| k == "wechat" || connections.contains_key(k.as_str())); }
            // Events within DIRTY_MARK_SECS of a mark are not marked again, so only a sync started after that covers them.
            if end == SyncEnd::Ok && st["sync_dirty"][*id] == *mark && integer(mark, 0) + DIRTY_MARK_SECS < started { remove_in(st, "sync_dirty", id); }
        })?;
    }
    Ok(ran)
}

#[cfg(test)]
mod tests;
