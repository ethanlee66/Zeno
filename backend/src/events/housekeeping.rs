//! Daily deterministic housekeeping (`housekeeping` mode, no model call): archives old completed todos, proposes
//! recurring rule hints, runs the weekly memory checkup (at most once every 7 days, when `checkup.weekly`) and
//! refreshes the search index. Holds `router.lock` so it does not race a triage run; `--dry-run` writes nothing.
use super::*;
use crate::{todos::Todos, tz};

const CHECKUP_STATE_KEY: &str = "last_memory_checkup_at";
const CHECKUP_INTERVAL_DAYS: i64 = 7;

/// Whether the weekly checkup is due: never ran, or ran at least 7 calendar days ago (calendar days, so a run
/// that starts a few minutes earlier than last week's still counts).
fn checkup_due(state: &Value, now: DateTime<FixedOffset>) -> bool {
    parse_time(&state[CHECKUP_STATE_KEY]).is_none_or(|last| (now.date_naive() - last.date_naive()).num_days() >= CHECKUP_INTERVAL_DAYS)
}

pub fn run(root: &Path, cfg: &Value, options: &Options) -> Result<Value> {
    // A triage run holds the lock for at most the brain timeout.
    let router_wait = crate::brain::load(root, cfg).map(|(_, b)| b.timeout_seconds as f64).unwrap_or(0.0).max(60.0);
    run_with_wait(root, options, router_wait)
}

fn run_with_wait(root: &Path, options: &Options, router_wait: f64) -> Result<Value> {
    let Some(_lock) = util::Lock::wait(&root.join("state/locks/router.lock"), router_wait)? else {
        log(root, "Housekeeping skipped: router busy");
        return Ok(json!({"ok": false, "busy": true}));
    };
    let dry = options.dry_run;
    let now = Local::now().fixed_offset();
    let now_disp = now.with_timezone(&tz::display_offset(root, now.timestamp()));
    let mut out = json!({"ok": true, "dry_run": dry});

    if !dry {
        let store = Todos::new(root);
        let mut archived = 0usize;
        for d in &store.registry()?.domains {
            match store.archive_old_completed(&d.id, 3, now_disp) {
                Ok(n) => archived += n,
                Err(e) => log_error(root, &format!("Archiving completed todos failed ({}): {}", d.id, redact(&e, 160))),
            }
        }
        out["archived_completed_todos"] = json!(archived);
        match crate::feedback::propose_recurring_rule_hints(root) {
            Ok(c) => out["rule_hint_proposals_created"] = json!(c.len()),
            Err(e) => log_error(root, &format!("Rule hint proposals failed: {}", redact(&e, 160))),
        }
    }

    let state = util::read_json(&root.join("state/event_state.json"));
    if crate::memory::load_config(root).checkup.weekly && checkup_due(&state, now_disp) {
        match crate::evolution::run_memory_checkup(root, !dry) {
            Ok(report) => {
                out["memory_checkup"] = report.summary();
                if !dry { let _ = update_state(root, |st| st[CHECKUP_STATE_KEY] = json!(iso(now))); }
            }
            Err(e) => log_error(root, &format!("Memory checkup failed: {}", redact(&e, 160))),
        }
    }

    if !dry {
        match crate::search::sync_index_force_notes(root) {
            Ok(n) => out["search_index_updated"] = json!(n),
            Err(e) => log_error(root, &format!("Search index sync failed: {}", redact(&e, 160))),
        }
        let mut exported = 0usize;
        for res in crate::notes::sync_all_memory_views(root) {
            match res {
                Ok(s) => exported += s.files_written,
                Err(e) => log_error(root, &format!("Notes memory view export failed: {}", redact(&e, 160))),
            }
        }
        if exported > 0 { out["notes_memory_view_written"] = json!(exported); }
        update_state(root, |st| st["last_housekeeping_at"] = json!(iso(now)))?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(dry_run: bool) -> Options { Options { mode: "housekeeping".into(), dry_run, ..Default::default() } }

    #[test]
    fn housekeeping_archives_runs_checkup_weekly_and_dry_run_writes_nothing() {
        let root = util::test_root();
        let r = root.path();
        let todo = "# Personal\n\n## ✅ 近期已完成\n- [x] `P2` **旧的已完成事项** 2026-01-02\n";
        util::atomic_write(&r.join("todos/personal.md"), todo.as_bytes()).unwrap();
        // The built-in `personal` pool has no domain memory: its facts are global.
        util::atomic_write(&r.join("memory/MEMORY.md"), "# M\n\n## 事实\n\n- 机密的过期安排 `kind:fact` `by:owner` `seen:2026-01-02` `until:2026-01-31`\n".as_bytes()).unwrap();

        // Dry run: checkup report only, nothing on disk changes.
        let dry = run(r, &json!({}), &opts(true)).unwrap();
        assert_eq!((&dry["ok"], dry["memory_checkup"]["issues_by_scope"]["global"]["expired"].as_u64()), (&json!(true), Some(1)));
        assert!(!dry.to_string().contains("机密"), "{dry}");
        assert_eq!(util::read_text(&r.join("todos/personal.md")).unwrap(), todo);
        assert!(!r.join("state/event_state.json").exists() && !r.join("todos/archive").exists() && !r.join("state/memory/checkup.json").exists());

        // Live run: archives the old completed todo, runs the checkup and records both timestamps.
        let live = run(r, &json!({}), &opts(false)).unwrap();
        assert_eq!(live["archived_completed_todos"], 1, "{live}");
        assert!(!util::read_text(&r.join("todos/personal.md")).unwrap().contains("旧的已完成事项"));
        assert!(util::read_text(&r.join("todos/archive/personal-2026-01.md")).unwrap().contains("旧的已完成事项"));
        assert!(live["memory_checkup"].is_object() && r.join("state/memory/checkup.json").is_file());
        let state = util::read_json(&r.join("state/event_state.json"));
        assert!(state[CHECKUP_STATE_KEY].is_string() && state["last_housekeeping_at"].is_string());

        // Within 7 days the checkup does not run again; a week later it does.
        assert!(run(r, &json!({}), &opts(false)).unwrap().get("memory_checkup").is_none());
        let week_ago = iso(Local::now().fixed_offset() - chrono::Duration::days(7));
        update_state(r, |st| st[CHECKUP_STATE_KEY] = json!(week_ago)).unwrap();
        assert!(run(r, &json!({}), &opts(true)).unwrap()["memory_checkup"].is_object());

        // `checkup.weekly = false` turns it off.
        util::atomic_write(&r.join("config/memory.json"), br#"{"checkup": {"weekly": false}}"#).unwrap();
        assert!(run(r, &json!({}), &opts(true)).unwrap().get("memory_checkup").is_none());
    }

    #[test]
    fn housekeeping_reports_busy_router() {
        let root = util::test_root();
        let _held = util::Lock::wait(&root.path().join("state/locks/router.lock"), 0.0).unwrap().unwrap();
        assert_eq!(run_with_wait(root.path(), &opts(false), 0.0).unwrap(), json!({"ok": false, "busy": true}));
        assert!(!root.path().join("state/event_state.json").exists());
    }
}
