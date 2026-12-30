//! What `zeno-event-router` runs: deterministic event guards, realtime streams, housekeeping and desktop reminders.
//! Webhooks are sent only by explicit router modes.
pub mod dream;
pub mod guards;
pub mod housekeeping;
pub mod reminders;
pub mod stream;
pub mod tick;
pub mod wecom_stream;

use crate::{
    base::{
        config::Domains,
        events::{LOCK_WAIT_SECS, array, date, event_id, in_active_hours, integer, iso, log, log_error, log_warn, message_domain, notify, object, parse_time, redact, schedules, update_state},
        runtime, util::{self, Result, s},
    },
    engines::health,
    work::dispatch::harvest_and_pump,
};
use chrono::{DateTime, FixedOffset, Local, TimeZone};
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path, time::Duration};

pub fn dispatch(root: &Path, cfg: &Value, domain: &str, source: &str, summary: &Value, id: Option<&str>, dry: bool) -> bool {
    crate::intake::triage::dispatch(root, cfg, domain, source, summary, id, dry)
}

pub fn webhook(root: &Path, cfg: &Value, domain: &str, source: &str, summary: &Value, id: Option<&str>, dry: bool) -> bool {
    dispatch(root, cfg, domain, source, summary, id, dry)
}

#[derive(Clone, Default)]
pub struct Options {
    pub mode: String, pub session: Option<String>, pub dry_run: bool, pub seed: bool, pub force: bool, pub skip_sync: bool,
    /// `tick`: the supervisor watches every `wechat_watch_files` path and the queue directory / one of them changed.
    pub wechat_watched: bool, pub wechat_changed: bool,
}

pub fn run(root: &Path, options: &Options) -> Result<Value> {
    let cfg = util::read_json_opt(&root.join("config/events.json"))?.unwrap_or_default();
    match options.mode.as_str() {
        "health" => return health::update(root, &cfg, None, None, None, false),
        "feishu-stream" => return stream::run(root),
        "wecom-stream" => return wecom_stream::run(root),
        "tick" => return tick::run(root, &cfg, options),
        "feishu-bot" => return crate::server::feishu_bot::run_daemon(root, options.dry_run),
        "housekeeping" => return housekeeping::run(root, &cfg, options),
        "memory-dream" => return dream::run(root, &cfg, options),
        "runner-worker" => {
            let sid = options.session.as_deref().unwrap_or("").trim();
            return crate::tools::turn_host::run_worker(root, sid);
        }
        "reminders" => {
            let mut res = reminders::check(root, Local::now().fixed_offset(), options.dry_run)?;
            if let Some(h) = harvest_and_pump(root, options.dry_run) { res["sessions_harvested"] = h["harvested"].clone(); }
            // Source-message attachments: copy / download for open todos, then cache + retention cleanup.
            res["attachments"] = crate::channels::attachments::tick(root, options.dry_run);
            health::update(root, &cfg, None, None, None, false)?;
            if !options.dry_run && let Err(e) = crate::data::merge_watch::scan(root, false) {
                log_error(root, &format!("Merge watch failed: {}", redact(&e, 160)));
            }
            return Ok(res);
        }
        _ => {}
    }
    if !matches!(options.mode.as_str(), "catchup" | "prescreen") { return Err("unknown router mode".into()); }
    let lock = util::Lock::wait(&root.join("state/locks/router.lock"), LOCK_WAIT_SECS)?;
    let mut guard = guards::Guard::new(root, &cfg, options);
    let result = if lock.is_none() {
        Ok(json!({"ok": true, "busy": true}))
    } else {
        if options.mode == "prescreen" {
            let _ = harvest_and_pump(root, options.dry_run);
        }
        if options.mode == "catchup" { guard.catchup() } else { guard.prescreen() }
    };
    if options.mode == "prescreen" {
        if let Err(e) = reminders::check(root, Local::now().fixed_offset(), options.dry_run) { log_error(root, &format!("Due reminders failed: {}", redact(&e, 160))); }
    }
    if let Err(e) = health::update(root, &cfg, None, None, guard.sync_summary().as_ref(), !options.dry_run) {
        log_error(root, &format!("Health update failed: {}", redact(&e, 160)));
    }
    result
}
