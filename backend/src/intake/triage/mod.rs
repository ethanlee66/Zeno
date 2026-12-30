//! Background triage: when new messages of a workspace are worth a run, which engine does it, and what is recorded about it.
//! `single_shot` is the usual run; [`todo_cards`] writes the message cards of open to-dos.
pub mod memory_eval;
pub mod single_shot;
pub mod todo_cards;

use crate::{
    base::{events::{self, object, parse_time, redact}, usage::TokenUsage, util::{self, Lock, Result}},
    data::{domain_map, todos::Todos},
    engines::{
        brain::{BrainConfig, append_run, fast, load, providers, runner_label, start_running_guard, webhook}, health,
    },
};
use chrono::Local;
use serde_json::{Value, json};
use std::{path::Path, time::Instant};

pub fn build_triage_prompt_for_run(
    root: &Path, domain: &str, source: &str, summary: &Value, event_id: &str, run_token: Option<&str>, ledger_tagged: bool,
) -> Result<String> {
    let (map, reg, loc) = (domain_map::render(root)?, Todos::new(root).registry()?, crate::base::runtime::locale(root));
    let p = |key: &str| crate::base::prompts::text(loc, key);
    let pf = |key: &str, args: &[(&str, &str)]| crate::base::prompts::tr(loc, key, args);
    let single_domain = reg.resolve(domain);
    let injected = crate::knowledge::memory::inject_patrol(root, single_domain.as_deref().unwrap_or("all"), &summary_text(summary));
    let fragments = crate::knowledge::memory::prompt_fragments(loc, crate::knowledge::memory::Scenario::Patrol);
    let memory_section = if injected.is_empty() { format!("{fragments}\n\n") } else {
        pf("patrol.memory", &[("injected", &injected), ("fragments", &fragments)])
    };
    let already_synced = matches!(source, "prescreen_guard" | "catchup_guard" | "manual_console_triage");
    let use_ledger = ledger_tagged && crate::data::triage_ledger::is_triage_source(source) && crate::data::triage_ledger::enabled();
    let inbox_filter = if use_ledger {
        run_token.map_or_else(|| "only_unreviewed=true".into(), |tok| format!("only_unreviewed=true, run_token=\"{tok}\""))
    } else { "only_unconverted=true".into() };
    let scope_instruction = if let Some(id) = single_domain {
        let label = reg.domains.iter().find(|d| d.id == id).map_or(id.as_str(), |d| d.label.as_str());
        pf("patrol.scope.single", &[("id", &id), ("label", label), ("inbox_filter", &inbox_filter)])
    } else { p("patrol.scope.all").into() };
    let sync_hint = if already_synced { p("patrol.sync.done") } else { p("patrol.sync.todo") };
    let ledger_instruction = if use_ledger {
        let ledger_sync = if already_synced { p("patrol.ledger.synced") } else { p("patrol.ledger.unsynced") };
        let token_note = run_token.map(|tok| pf("patrol.ledger.token", &[("tok", tok)])).unwrap_or_default();
        pf("patrol.ledger", &[("ledger_sync", ledger_sync), ("token_note", &token_note)])
    } else { String::new() };
    let summary_text = serde_json::to_string(summary).unwrap_or_else(|_| "{}".into());
    Ok(crate::base::prompts::render("triage_patrol", loc, &[
        ("event_id", event_id), ("source", source), ("domain", domain), ("summary", &summary_text), ("sync_hint", sync_hint),
        ("scope", &scope_instruction), ("ledger", &ledger_instruction),
        ("memory", &memory_section), ("map", &map), ("rules", crate::base::prompts::get("triage_rules", loc)),
    ]))
}

/// String leaves of the trigger summary, used as the patrol memory ranking query.
fn summary_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(summary_text).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n"),
        Value::Object(m) => m.values().map(summary_text).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CoalesceDecision { Proceed, Duplicate, Defer }

/// Whether `domain`'s last successful run is less than `window_secs` old.
fn within_window(state: &Value, domain: &str, window_secs: u64, now: i64) -> bool {
    parse_time(&state["last_run_by_domain"][domain]).is_some_and(|last| (0..window_secs as i64).contains(&(now - last.timestamp())))
}

/// Whether a background dispatch for `domain` would only be deferred by [`coalesce_decision`] now.
pub(crate) fn cooling_down(root: &Path, events_cfg: &Value, domain: &str, now: i64) -> bool {
    load(root, events_cfg).is_ok_and(|(_, cfg)| cfg.mode == "local_cli"
        && within_window(&util::read_json(&root.join("state/brain_state.json")), domain, cfg.coalesce_window_seconds, now))
}

fn coalesce_decision(root: &Path, domain: &str, source: &str, event_id: &str, window_secs: u64) -> CoalesceDecision {
    if window_secs == 0 || source == "manual_console_triage" {
        return CoalesceDecision::Proceed;
    }
    let state = util::read_json(&root.join("state/brain_state.json"));
    if !within_window(&state, domain, window_secs, Local::now().timestamp()) { return CoalesceDecision::Proceed; }
    if !event_id.is_empty() && util::s(&state["last_event_id_by_domain"][domain]) == event_id {
        CoalesceDecision::Duplicate
    } else { CoalesceDecision::Defer }
}

fn record_domain_run(root: &Path, domain: &str, event_id: &str) {
    let path = root.join("state/brain_state.json");
    let now = util::iso_now();
    let mut state = object(&util::read_json(&path));
    for (key, val) in [("last_run_by_domain", now.as_str()), ("last_event_id_by_domain", event_id)] {
        let mut map = object(&state[key]);
        map[domain] = json!(val);
        state[key] = map;
    }
    state["last_run_at"] = json!(now);
    let _ = util::write_json(&path, &state);
}

pub fn dispatch(
    root: &Path, events_cfg: &Value, domain: &str, source: &str, summary: &Value, id: Option<&str>, dry: bool,
) -> bool {
    let (_, cfg) = match load(root, events_cfg) {
        Ok(loaded) => loaded,
        Err(err) => {
            let clean = redact(&err, 160);
            events::log_error(root, &format!("Brain config error: {clean}"));
            let _ = health::update(root, events_cfg, Some(false), Some(&clean), None, !dry);
            return false;
        }
    };
    let event_id = id.map(str::to_string).unwrap_or_else(|| {
        util::sha256(format!("{domain}|{source}|{}|{}", util::spaced_json(summary, true), Local::now().timestamp() / 30), 20)
    });
    let primary_ok = match cfg.mode.as_str() {
        "disabled" => {
            events::log(root, &format!("Brain disabled; skipped dispatch (domain={domain}, source={source})"));
            return true;
        }
        "webhook" => {
            let started = Instant::now();
            let res = webhook::send(root, &json!(cfg.webhook), events_cfg, domain, source, summary, Some(&event_id), dry);
            if !dry {
                append_run(root, &json!({
                    "at": util::iso_now(), "event_id": event_id, "mode": "webhook", "provider": "webhook",
                    "model": "", "domain": domain, "source": source, "ok": res.ok,
                    "duration_seconds": (started.elapsed().as_secs_f64() * 100.0).round() / 100.0,
                    "summary": res.summary, "error": res.error,
                }));
                let _ = health::update(root, events_cfg, Some(res.ok), res.error.as_deref(), None, true);
            }
            res.ok
        }
        _ => match dispatch_local_cli(root, events_cfg, &cfg, domain, source, summary, &event_id, dry) {
            LocalCliOutcome::Ok => true,
            LocalCliOutcome::Deferred => return false,
            LocalCliOutcome::Failed => false,
        },
    };
    if primary_ok || dry || !cfg.fast_brain.enabled || !cfg.fast_brain.fallback_on_deep_failure { return primary_ok; }
    match fast_brain_fallback(root, &cfg, domain, source, summary, &event_id) {
        Ok(()) => {
            events::log_warn(root, &format!("Fast Brain fallback succeeded (domain={domain}, source={source})"));
            let _ = health::update(root, events_cfg, Some(true), None, None, true);
            true
        }
        Err(err) => {
            events::log_error(root, &format!("Fast Brain fallback failed: {}", redact(&err, 160)));
            false
        }
    }
}

/// Fast Brain stands in after the main engine failed. An error leaves the messages open for the next run.
fn fast_brain_fallback(root: &Path, cfg: &BrainConfig, domain: &str, source: &str, summary: &Value, event_id: &str) -> Result<()> {
    if !fast::has_api_key(root, &cfg.fast_brain) { return Err("fast brain API key not configured".into()); }
    let started = Instant::now();
    let out = if single_shot::is_single_shot(cfg, source, domain) {
        let Some(_lock) = Lock::wait(&root.join("state/locks/brain-run.lock"), BRAIN_LOCK_WAIT_SECS)? else { return Err("brain busy".into()) };
        single_shot::run_fast_brain_triage(root, cfg, domain, source, summary, event_id)?
    } else {
        let (model, summary, usage) = fast::fallback_digest(root, cfg, domain, source, summary)?;
        single_shot::SingleShotOutcome { ok: true, resolved_model: model, summary, usage, duration_seconds: providers::round_dur(started), ..Default::default() }
    };
    if !out.short_circuited {
        crate::base::usage::record_with_triage(root, crate::base::usage::UsageRow {
            kind: "triage_fallback", domain, session: None, event_id: Some(event_id), engine: "fast_brain",
            provider: &cfg.fast_brain.provider, model: &out.resolved_model, ok: out.ok, duration_seconds: Some(out.duration_seconds), usage: &out.usage,
        }, out.triage.as_ref());
    }
    append_run(root, &json!({
        "at": util::iso_now(), "event_id": event_id, "mode": "fast_brain_fallback",
        "provider": cfg.fast_brain.provider, "model": out.resolved_model, "domain": domain, "source": source,
        "ok": out.ok, "duration_seconds": out.duration_seconds, "summary": out.summary, "error": out.error, "usage": out.usage,
    }));
    if out.ok { Ok(()) } else { Err(out.error.unwrap_or_else(|| "no usable answer".into())) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LocalCliOutcome { Ok, Deferred, Failed }

const BRAIN_LOCK_WAIT_SECS: f64 = 30.0;

struct RunSummary {
    ok: bool, exit_code: i32, duration_seconds: f64, model: String, effort: String,
    num_turns: Option<u64>, cost_usd: Option<f64>, usage: TokenUsage, summary: String,
    error: Option<String>, run_mode: &'static str, record_usage: bool, single_shot: bool,
    triage: Option<crate::base::usage::TriageStats>,
}

#[allow(clippy::too_many_arguments)]
fn finalize_cli_run(
    root: &Path, events_cfg: &Value, cfg: &BrainConfig, domain: &str, source: &str, event_id: &str,
    err_mode: &str, err_effort: &str, err_tag: &str, res: Result<RunSummary>,
) -> LocalCliOutcome {
    match res {
        Ok(o) => {
            if o.record_usage {
                crate::base::usage::record_with_triage(root, crate::base::usage::UsageRow {
                    kind: "triage", domain, session: None, event_id: Some(event_id), engine: "local_cli",
                    provider: &cfg.provider, model: &o.model, ok: o.ok, duration_seconds: Some(o.duration_seconds), usage: &o.usage,
                }, o.triage.as_ref());
            }
            let mut record = json!({
                "at": util::iso_now(), "event_id": event_id, "mode": o.run_mode, "provider": cfg.provider,
                "model": o.model, "effort": o.effort, "domain": domain, "source": source, "ok": o.ok,
                "exit_code": o.exit_code, "duration_seconds": o.duration_seconds, "num_turns": o.num_turns,
                "cost_usd": o.cost_usd, "summary": o.summary, "error": o.error, "usage": o.usage,
            });
            if let Some(stats) = o.triage { record["triage"] = json!(stats); }
            append_run(root, &record);
            let tag = if o.single_shot { "single-shot " } else { "" };
            if o.ok {
                record_domain_run(root, domain, event_id);
                let tok = if o.single_shot { format!(", in={}, out={}, cr={}", o.usage.input_tokens, o.usage.output_tokens, o.usage.cache_read_tokens) } else { String::new() };
                events::log(root, &format!("Brain finished {tag}{} in {}s (domain={domain}, event_id={event_id}{tok})", runner_label(cfg), o.duration_seconds));
            } else {
                events::log_error(root, &format!("Brain failed {tag}{} in {}s (domain={domain}, event_id={event_id}): {}", runner_label(cfg), o.duration_seconds, o.error.as_deref().unwrap_or("unknown error")));
            }
            let _ = health::update(root, events_cfg, Some(o.ok), o.error.as_deref(), None, true);
            if o.ok { LocalCliOutcome::Ok } else { LocalCliOutcome::Failed }
        }
        Err(err) => {
            let clean = redact(&err, 200);
            append_run(root, &json!({
                "at": util::iso_now(), "event_id": event_id, "mode": err_mode, "provider": cfg.provider,
                "model": cfg.model, "effort": err_effort, "domain": domain, "source": source,
                "ok": false, "duration_seconds": 0.0, "summary": "", "error": clean,
            }));
            events::log_error(root, &format!("Brain {err_tag} ({}, domain={domain}): {clean}", runner_label(cfg)));
            let _ = health::update(root, events_cfg, Some(false), Some(&clean), None, true);
            LocalCliOutcome::Failed
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn dispatch_local_cli(
    root: &Path, events_cfg: &Value, cfg: &BrainConfig, domain: &str, source: &str, summary: &Value, event_id: &str, dry: bool,
) -> LocalCliOutcome {
    if dry {
        events::log(root, &format!("[DRY-RUN] Would run local CLI {} (domain={domain}, source={source}, event_id={event_id}, summary={summary})", runner_label(cfg)));
        return LocalCliOutcome::Ok;
    }
    match coalesce_decision(root, domain, source, event_id, cfg.coalesce_window_seconds) {
        CoalesceDecision::Proceed => {}
        CoalesceDecision::Duplicate => {
            events::log(root, &format!("Brain coalesced duplicate within {}s window (domain={domain}, source={source}, event_id={event_id})", cfg.coalesce_window_seconds));
            return LocalCliOutcome::Ok;
        }
        CoalesceDecision::Defer => {
            events::log(root, &format!("Brain coalesced; deferred within {}s window (domain={domain}, source={source}, event_id={event_id})", cfg.coalesce_window_seconds));
            return LocalCliOutcome::Deferred;
        }
    }
    let Ok(Some(_lock)) = Lock::wait(&root.join("state/locks/brain-run.lock"), BRAIN_LOCK_WAIT_SECS) else {
        events::log(root, &format!("Brain busy; deferred (domain={domain}, source={source}, event_id={event_id})"));
        return LocalCliOutcome::Deferred;
    };

    if single_shot::should_use(cfg, source, domain) {
        let _guard = start_running_guard(root, cfg, "single_shot_cli", &cfg.triage_effort, domain, source, event_id);
        events::log(root, &format!("Brain starting single-shot {} (domain={domain}, source={source}, event_id={event_id})", runner_label(cfg)));
        let res = single_shot::run_domain_triage(root, cfg, domain, source, summary, event_id);
        let mapped = res.map(|out| RunSummary {
            ok: out.ok, exit_code: out.exit_code, duration_seconds: out.duration_seconds, model: out.resolved_model,
            effort: out.effort, num_turns: out.num_turns, cost_usd: out.cost_usd, usage: out.usage, summary: out.summary,
            error: out.error, run_mode: if out.short_circuited { "single_shot_zero_token" } else { "single_shot_cli" },
            record_usage: !out.short_circuited, single_shot: true, triage: out.triage,
        });
        return finalize_cli_run(root, events_cfg, cfg, domain, source, event_id, "single_shot_cli", &cfg.triage_effort, "single-shot error", mapped);
    }

    // Every patrol is MCP-bound: a single-domain run to its domain (domain tools refuse other domains), any other run
    // to `all` (every domain stays readable). A bound MCP server is therefore always a patrol, which is how chat-only
    // tools (memory proposals) tell patrols from chat; chat never gets a binding.
    let single = domain.trim() != "all" && Todos::new(root).lookup(domain).ok().flatten().is_some();
    let bind_domain = if single { domain } else { "all" };
    let triage_event = (crate::data::triage_ledger::is_triage_source(source) && crate::data::triage_ledger::enabled() && providers::tags_triage_run(cfg)).then_some(event_id);
    // Fail closed: an unbound agy patrol would reach every domain (single-domain) or chat-only tools through MCP.
    let Ok(binding) = RunBinding::acquire(root, cfg, bind_domain, triage_event) else {
        events::log_error(root, &format!("Brain refused: could not write MCP run binding (domain={domain}, source={source}, event_id={event_id})"));
        return LocalCliOutcome::Failed;
    };

    let prompt = match build_triage_prompt_for_run(root, domain, source, summary, event_id, binding.token.as_deref(), triage_event.is_some()) {
        Ok(p) => p,
        Err(err) => {
            let clean = redact(&err, 160);
            events::log_error(root, &format!("Brain prompt build failed: {clean}"));
            let _ = health::update(root, events_cfg, Some(false), Some(&clean), None, true);
            return LocalCliOutcome::Failed;
        }
    };
    let _guard = start_running_guard(root, cfg, &cfg.mode, &cfg.effort, domain, source, event_id);
    if let Some(evt) = triage_event { let _ = crate::data::triage_ledger::discard_served(root, evt); }
    events::log(root, &format!("Brain starting {} (domain={domain}, source={source}, event_id={event_id})", runner_label(cfg)));

    let outcome = binding.execute(root, cfg, &prompt, domain, triage_event);
    if let Some(evt) = triage_event {
        if matches!(&outcome, Ok(res) if res.ok) {
            if let Err(e) = crate::data::triage_ledger::commit_served(root, evt) {
                events::log_error(root, &format!("Triage ledger commit failed: {}", redact(&e, 160)));
            }
        } else { let _ = crate::data::triage_ledger::discard_served(root, evt); }
    }
    let mapped = outcome.map(|res| RunSummary {
        ok: res.ok, exit_code: res.exit_code, duration_seconds: res.duration_seconds,
        model: if res.resolved_model.is_empty() { cfg.model.clone() } else { res.resolved_model },
        effort: cfg.effort.clone(), num_turns: res.num_turns, cost_usd: res.cost_usd,
        usage: res.usage, summary: res.summary, error: res.error,
        run_mode: "local_cli", record_usage: true, single_shot: false, triage: None,
    });
    finalize_cli_run(root, events_cfg, cfg, domain, source, event_id, "local_cli", &cfg.effort, "spawn error", mapped)
}

/// MCP binding of one background CLI run (patrol): agy gets a per-run token + binding file, other CLIs
/// explicit `--bind-domain` args. Bound MCP servers refuse other domains (unless bound to `all`) and chat-only tools.
pub struct RunBinding { domain: String, pub token: Option<String>, _guard: Option<crate::data::mcp_binding::BindingGuard> }

impl RunBinding {
    pub fn acquire(root: &Path, cfg: &BrainConfig, domain: &str, triage_event: Option<&str>) -> Result<Self> {
        let token = if cfg.provider == "agy" { Some(crate::data::mcp_binding::new_run_token()?) } else { None };
        let ttl = cfg.timeout_seconds.saturating_add(120);
        let guard = token.as_deref().map(|tok| crate::data::mcp_binding::write_run_binding(root, domain, crate::data::mcp_binding::PERM_TRIAGE, ttl, tok, triage_event)).transpose()?;
        Ok(Self { domain: domain.into(), token, _guard: guard })
    }
    /// Runs `prompt` with `domain`'s read scope (§10A) and this binding.
    pub fn execute(&self, root: &Path, cfg: &BrainConfig, prompt: &str, domain: &str, triage_event: Option<&str>) -> Result<providers::CliRunResult> {
        providers::execute_with_binding(root, cfg, prompt, domain, false, Some(&self.domain), triage_event, self.token.as_deref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        base::testkit::{root_with_domains, write_exec_script},
        data::records::chat::ChatPermissionMode,
        engines::brain::{CustomCliConfig, recent_runs, running_status},
    };

    fn write_custom_cfg(root: &Path, bin: &Path, args: &[&str], window: u64) {
        let cfg = BrainConfig {
            mode: "local_cli".into(), provider: "custom".into(), coalesce_window_seconds: window,
            custom: CustomCliConfig { binary: bin.to_string_lossy().into_owned(), args: args.iter().map(|s| (*s).into()).collect(), prompt_via: "stdin".into() },
            ..Default::default()
        };
        util::write_json(&root.join("config/brain.json"), &json!(cfg)).unwrap();
    }

    #[test]
    fn local_cli_dispatch_records_runs_coalesces_and_locks_single_domain() {
        let root = util::test_root();
        let capture = root.path().join("captured_prompt.txt");
        let fake = write_exec_script(root.path(), "fake-cli.sh", &format!(
            "#!/bin/sh\ncat > \"{}\"\necho '{{\"is_error\":false,\"result\":\"triaged personal\",\"num_turns\":1,\"total_cost_usd\":0.02,\"modelUsage\":{{\"m\":{{\"inputTokens\":11,\"outputTokens\":22,\"cacheReadInputTokens\":33}}}}}}'\n",
            capture.display()
        ));
        write_custom_cfg(root.path(), &fake, &["--domain", "{domain}"], 180);

        assert!(dispatch(root.path(), &json!({}), "personal", "prescreen_guard", &json!({"candidate_count": 2}), Some("evt-1"), false));
        let prompt = util::read_text(&capture).unwrap();
        assert!(prompt.contains("本次触发仅针对域 `personal`"));
        assert_eq!((recent_runs(root.path(), 10).len(), running_status(root.path())["running"].as_bool()), (1, Some(false)));
        let run = &recent_runs(root.path(), 1)[0];
        assert_eq!((&run["usage"]["output_tokens"], &run["usage"]["cache_read_tokens"]), (&json!(22), &json!(33)));
        let ledger = crate::base::usage::summary(root.path(), 1);
        assert_eq!((ledger["rows"].as_array().unwrap().len(), &ledger["rows"][0]["kind"], &ledger["totals"]["input_tokens"], &ledger["totals"]["cost_usd"]), (1, &json!("triage"), &json!(11), &json!(0.02)));
        let raw = util::jsonl(&root.path().join(format!("state/usage/{}.jsonl", Local::now().format("%Y-%m-%d"))));
        assert_eq!((&raw[0]["domain"], &raw[0]["event_id"]), (&json!("personal"), &json!("evt-1")));
        assert!(raw[0].get("summary").is_none() && raw[0].get("result").is_none());

        assert!(dispatch(root.path(), &json!({}), "personal", "prescreen_guard", &json!({"candidate_count": 2}), Some("evt-1"), false));
        assert_eq!(recent_runs(root.path(), 10).len(), 1);
        assert!(!dispatch(root.path(), &json!({}), "personal", "prescreen_guard", &json!({"candidate_count": 1}), Some("evt-2"), false));
        assert_eq!((recent_runs(root.path(), 10).len(), util::read_json(&root.path().join("state/health.json"))["brain"]["consecutive_failures"].as_u64().unwrap_or(0)), (1, 0));
        assert!(dispatch(root.path(), &json!({}), "personal", "manual_console_triage", &json!({"reason": "manual"}), Some("evt-3"), false));
        assert_eq!(recent_runs(root.path(), 10).len(), 2);
    }

    #[test]
    fn coalesced_new_event_defers_without_fast_brain_fallback() {
        let root = util::test_root();
        let fake = write_exec_script(root.path(), "fake-cli.sh", "#!/bin/sh\ncat >/dev/null\necho '{\"is_error\":false,\"result\":\"ok\",\"num_turns\":1}'\n");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        util::write_json(&root.path().join("config/brain.json"), &json!({
            "mode": "local_cli", "provider": "custom", "coalesce_window_seconds": 180,
            "custom": {"binary": fake.to_string_lossy(), "args": [], "prompt_via": "stdin"},
            "fast_brain": {"enabled": true, "provider": "openai_compatible", "base_url": format!("http://127.0.0.1:{}/v1", listener.local_addr().unwrap().port()), "model": "fb-1", "fallback_on_deep_failure": true}
        })).unwrap();
        assert!(dispatch(root.path(), &json!({}), "personal", "prescreen_guard", &json!({"candidate_count": 1}), Some("evt-first"), false));
        assert!(!dispatch(root.path(), &json!({}), "personal", "prescreen_guard", &json!({"candidate_count": 1}), Some("evt-second"), false));
        assert_eq!(recent_runs(root.path(), 10).len(), 1);
        assert!(matches!(listener.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock));
    }

    #[test]
    fn failed_local_cli_dispatch_records_fast_brain_fallback_usage() {
        use crate::engines::brain::fast::test_support::{canned_server, sse};
        let root = root_with_domains(json!([{"id":"work","label":"Work"},{"id":"personal","label":"Personal","is_default":true}]));
        let fake = write_exec_script(root.path(), "failing-cli.sh", "#!/bin/sh\ncat >/dev/null\necho boom >&2\nexit 1\n");
        let (base, srv) = canned_server(vec![(200, sse(&[
            json!({"model": "fb-1", "choices": [{"delta": {"content": "降级要点"}}]}),
            json!({"choices": [], "usage": {"prompt_tokens": 40, "completion_tokens": 7}}),
        ]))]);
        util::write_json(&root.path().join("config/brain.json"), &json!({
            "mode": "local_cli", "provider": "custom", "custom": {"binary": fake.to_string_lossy(), "args": [], "prompt_via": "stdin"},
            "fast_brain": {"enabled": true, "provider": "openai_compatible", "base_url": format!("{base}/v1"), "model": "fb-1", "fallback_on_deep_failure": true},
        })).unwrap();
        let ok = dispatch(root.path(), &json!({}), "all", "manual_console_triage", &json!({"reason": "manual"}), Some("evt-fb"), false);
        srv.join().unwrap();
        assert!(ok);
        let fb_run = recent_runs(root.path(), 10).into_iter().find(|r| r["mode"] == "fast_brain_fallback").unwrap();
        assert_eq!((&fb_run["usage"]["input_tokens"], &fb_run["usage"]["output_tokens"]), (&json!(40), &json!(7)));
        let ledger = util::jsonl(&root.path().join(format!("state/usage/{}.jsonl", Local::now().format("%Y-%m-%d"))));
        let row = ledger.iter().find(|r| r["kind"] == "triage_fallback").unwrap();
        assert_eq!((&row["engine"], &row["domain"], &row["event_id"], &row["model"], &row["input_tokens"], &row["output_tokens"]),
            (&json!("fast_brain"), &json!("all"), &json!("evt-fb"), &json!("fb-1"), &json!(40), &json!(7)));
        assert!(row.get("summary").is_none());
    }

    #[test]
    fn fast_brain_stands_in_with_a_real_triage_and_keeps_messages_open_when_it_fails() {
        use crate::engines::brain::fast::test_support::{canned_server, sse};
        let root = root_with_domains(json!([{"id":"work","label":"Work"},{"id":"personal","label":"Personal","is_default":true}]));
        let r = root.path();
        let fake = write_exec_script(r, "failing-cli.sh", "#!/bin/sh\ncat >/dev/null\necho boom >&2\nexit 1\n");
        util::atomic_write(&r.join("memory/domains/work.md"), "- 发版前必须走评审 `kind:rule`\n".as_bytes()).unwrap();
        util::append_jsonl(&r.join(format!("inbox/wechat/processed-{}.jsonl", Local::now().format("%Y-%m-%d"))), &[
            json!({"id":"wx3:9","domain":"work","chat_name":"研发群","sender":"小张","at_me":true,"timestamp":util::iso_now(),"content":"请确认发布窗口"}),
        ]).unwrap();
        // Runs the fallback with one canned answer; returns the result and the request body.
        let run = |event: &str, answer: &str, memory_allowed: bool| {
            let (base, srv) = canned_server(vec![(200, sse(&[
                json!({"model": "fb-1", "choices": [{"delta": {"content": answer}}]}),
                json!({"choices": [], "usage": {"prompt_tokens": 40, "completion_tokens": 7}}),
            ]))]);
            util::write_json(&r.join("config/brain.json"), &json!({
                "mode": "local_cli", "provider": "custom", "custom": {"binary": fake.to_string_lossy(), "args": [], "prompt_via": "stdin"},
                "coalesce_window_seconds": 0,
                "fast_brain": {"enabled": true, "provider": "openai_compatible", "base_url": format!("{base}/v1"), "model": "fb-1",
                    "fallback_on_deep_failure": true, "allow_oneshot_fallback": memory_allowed},
            })).unwrap();
            let ok = dispatch(r, &json!({}), "work", "prescreen_guard", &json!({}), Some(event), false);
            (ok, srv.join().unwrap().remove(0))
        };
        let reviewed = || crate::data::triage_ledger::reviewed_ids(r, "work").contains("wx3:9");

        let (ok, sent) = run("evt-1", "现在没空", false);
        assert!(!ok && !reviewed(), "an unusable answer leaves the message open");
        assert!(sent.contains("请确认发布窗口") && !sent.contains("发版前必须走评审"), "memory needs the owner's consent: {sent}");
        let (ok, sent) = run("evt-2", r#"{"adds":[{"title":"确认发布窗口","sec":"triage","prio":"P1","msg":1}],"summary":"新增1条"}"#, true);
        assert!(ok && reviewed() && sent.contains("发版前必须走评审"));
        assert_eq!(Todos::new(r).list("work", false).unwrap().len(), 1);
        let ledger = util::jsonl(&r.join(format!("state/usage/{}.jsonl", Local::now().format("%Y-%m-%d"))));
        let rows: Vec<_> = ledger.iter().filter(|u| u["kind"] == "triage_fallback").map(|u| (&u["ok"], &u["model"], &u["input_tokens"])).collect();
        assert_eq!(rows, [(&json!(false), &json!("fb-1"), &json!(40)), (&json!(true), &json!("fb-1"), &json!(40))]);
    }

    #[test]
    fn triage_ledger_commits_only_ok_triage_runs_per_id_domain() {
        use crate::data::triage_ledger as tl;
        use std::collections::HashSet;
        let tmp = root_with_domains(json!([{"id":"work","label":"Work"},{"id":"personal","label":"Personal","is_default":true}]));
        let (root, at) = (tmp.path(), util::iso_now());
        let r = root.display();
        let fake = write_exec_script(root, "fake-cli.sh", &format!(
            "#!/bin/sh\ncp \"$1\" \"{r}/captured_mcp.json\"\ncat > \"{r}/captured_prompt.txt\"\nif [ -f \"{r}/serve.json\" ]; then cp \"{r}/serve.json\" \"{r}/state/triage_served.json\"; fi\nif [ -f \"{r}/fail\" ]; then echo boom >&2; exit 1; fi\necho '{{\"is_error\":false,\"result\":\"ok\",\"num_turns\":1}}'\n"
        ));
        write_custom_cfg(root, &fake, &["{mcp_config}"], 0);
        let serve = |evt: &str, ids: Value| util::write_json(&root.join("serve.json"), &json!({evt: {"at": at, "ids": ids}})).unwrap();
        let run = |d: &str, src: &str, evt: &str, dry: bool| dispatch(root, &json!({}), d, src, &json!({"candidate_count":1}), Some(evt), dry);
        let mcp_args = || util::read_text(&root.join("captured_mcp.json")).unwrap();
        let prompt = || util::read_text(&root.join("captured_prompt.txt")).unwrap();
        let journal = || util::read_json(&root.join(tl::SERVED_FILE));

        serve("evt-ok", json!({"x": "personal", "w": "work"}));
        assert!(run("all", "prescreen_guard", "evt-ok", false));
        assert!(mcp_args().contains("\"--triage-event\"") && mcp_args().contains("\"evt-ok\"") && prompt().contains("## 后台分拣读取约定"));
        assert_eq!((tl::reviewed_ids(root, "personal"), tl::reviewed_ids(root, "work"), journal().get("evt-ok").is_none()),
            (HashSet::from(["x".into()]), HashSet::from(["w".into()]), true));

        serve("evt-fail", json!({"y": "personal"}));
        std::fs::write(root.join("fail"), "").unwrap();
        assert!(!run("personal", "catchup_guard", "evt-fail", false));
        std::fs::remove_file(root.join("fail")).unwrap();
        assert!(!tl::reviewed_ids(root, "personal").contains("y") && journal().get("evt-fail").is_none());

        serve("evt-dec", json!({"z": "personal"}));
        assert!(run("personal", "manual_console_triage", "evt-dec", false));
        assert!(!mcp_args().contains("--triage-event") && prompt().contains("only_unconverted=true)") && !prompt().contains("## 后台分拣读取约定") && !tl::reviewed_ids(root, "personal").contains("z"));
        std::fs::remove_file(root.join("serve.json")).unwrap();

        util::write_json(&root.join(tl::SERVED_FILE), &json!({"evt-left": {"at": at, "ids": {"stale": "personal"}}})).unwrap();
        assert!(run("personal", "prescreen_guard", "evt-left", false) && !tl::reviewed_ids(root, "personal").contains("stale"));

        let seeded = json!({"evt-dry": {"at": at, "ids": {"q": "personal"}}, "evt-co": {"at": at, "ids": {"q": "personal"}}});
        util::write_json(&root.join(tl::SERVED_FILE), &seeded).unwrap();
        assert!(run("personal", "prescreen_guard", "evt-dry", true));
        write_custom_cfg(root, &fake, &["{mcp_config}"], 600);
        assert!(!run("personal", "prescreen_guard", "evt-co", false) && journal() == seeded && !tl::reviewed_ids(root, "personal").contains("q"));

        write_custom_cfg(root, &fake, &["{mcp_config}"], 0);
        serve("evt-off", json!({"k": "personal"}));
        tl::set_test_disabled(true);
        let ok = run("personal", "prescreen_guard", "evt-off", false);
        tl::set_test_disabled(false);
        assert!(ok && !mcp_args().contains("--triage-event") && prompt().contains("only_unconverted=true)") && !prompt().contains("## 后台分拣读取约定") && !tl::reviewed_ids(root, "personal").contains("k"));
    }

    #[test]
    fn triage_ledger_only_for_explicitly_tagged_providers() {
        use crate::data::triage_ledger as tl;
        let tmp = util::test_root();
        let root = tmp.path();
        for (p, args, want) in [
            ("claude", &[][..], true), ("codex", &[][..], true), ("agy", &[][..], true),
            ("custom", &["--mcp={mcp_config}"][..], true), ("custom", &["{prompt}"][..], false), ("opencode", &[][..], false),
        ] {
            let cfg = BrainConfig { provider: p.into(), custom: CustomCliConfig { args: args.iter().map(|s| (*s).into()).collect(), ..Default::default() }, ..Default::default() };
            assert_eq!(providers::tags_triage_run(&cfg), want);
        }
        let tok = "f".repeat(32);
        let untagged = build_triage_prompt_for_run(root, "personal", "prescreen_guard", &json!({}), "e", Some(&tok), false).unwrap();
        assert!(!untagged.contains("only_unreviewed") && untagged.contains("only_unconverted=true)") && !untagged.contains("## 后台分拣读取约定"));
        let agy_tagged = build_triage_prompt_for_run(root, "personal", "prescreen_guard", &json!({}), "e", Some(&tok), true).unwrap();
        assert!(agy_tagged.contains(&format!("only_unreviewed=true, run_token=\"{tok}\"")) && agy_tagged.contains("## 后台分拣读取约定"));
        let rt = build_triage_prompt_for_run(root, "personal", "feishu_realtime", &json!({}), "e", None, true).unwrap();
        assert!(rt.contains("## 后台分拣读取约定") && rt.contains("请先调用 `zeno_sync(only=\"all\")`") && !rt.contains("无需再调用 `zeno_sync`"));
        assert!(build_triage_prompt_for_run(root, "personal", "prescreen_guard", &json!({}), "e", None, true).unwrap().contains("无需再调用 `zeno_sync`"));

        let fake = write_exec_script(root, "fake-cli.sh", &format!("#!/bin/sh\ncat > \"{}/captured_prompt.txt\"\necho '{{\"is_error\":false,\"result\":\"ok\",\"num_turns\":1}}'\n", root.display()));
        write_custom_cfg(root, &fake, &[], 0);
        util::write_json(&root.join(tl::SERVED_FILE), &json!({"evt-u": {"at": util::iso_now(), "ids": {"u": "personal"}}})).unwrap();
        assert!(dispatch(root, &json!({}), "personal", "prescreen_guard", &json!({"candidate_count":1}), Some("evt-u"), false));
        assert!(!util::read_text(&root.join("captured_prompt.txt")).unwrap().contains("only_unreviewed") && tl::reviewed_ids(root, "personal").is_empty());
    }

    #[test]
    fn patrols_are_mcp_bound_single_domain_to_it_and_all_runs_to_all() {
        let root = crate::base::testkit::root_work_personal();
        let r = root.path();
        let capture = r.join("captured_mcp.json");
        let fake = write_exec_script(r, "fake-cli.sh", &format!(
            "#!/bin/sh\ncat >/dev/null\ncp \"$2\" \"{}\"\necho '{{\"is_error\":false,\"result\":\"ok\"}}'\n", capture.display()));
        write_custom_cfg(r, &fake, &["--mcp", "{mcp_config}"], 0);
        for (domain, bound) in [("工作", Some("工作")), ("personal", Some("personal")), ("all", Some("all"))] {
            assert!(dispatch(r, &json!({}), domain, "manual_console_triage", &json!({}), None, false), "{domain}");
            let args: Vec<String> = util::read_json(&capture)["mcpServers"]["zeno"]["args"].as_array().unwrap().iter().map(util::s).collect();
            let got = args.iter().position(|a| a == "--bind-domain").map(|i| args[i + 1].as_str());
            assert_eq!(got, bound, "{domain}");
        }
    }

    #[test]
    fn agy_patrol_carries_the_binding_token_and_agy_chat_does_not() {
        // Keep run-binding files out of the real per-user state dir (only `mcp_binding` reads this variable).
        let state = std::env::temp_dir().join(format!("zeno-test-state-{}", std::process::id()));
        unsafe { std::env::set_var("ZENO_STATE_DIR", &state) };
        let root = crate::base::testkit::root_work_personal();
        let r = root.path();
        assert!(crate::data::mcp_binding::run_binding_path(r).starts_with(&state));
        let (env_out, file_out) = (r.join("env_token.txt"), r.join("binding_seen.json"));
        let fake = write_exec_script(r, "fake-agy.sh", &format!(
            "#!/bin/sh\ncat >/dev/null\nprintf '%s' \"$ZENO_RUN_TOKEN\" > '{}'\ncp '{}' '{}' 2>/dev/null || rm -f '{}'\nprintf '%s\\n' '{{\"event\":\"result\",\"result\":{{\"status\":\"SUCCESS\",\"response\":\"ok\"}}}}'\n",
            env_out.display(), crate::data::mcp_binding::run_binding_path(r).display(), file_out.display(), file_out.display()));
        util::write_json(&r.join("config/brain.json"), &json!({"mode": "local_cli", "provider": "agy", "binary": fake, "single_shot_triage": false, "coalesce_window_seconds": 0})).unwrap();

        assert!(dispatch(r, &json!({}), "company", "manual_console_triage", &json!({}), None, false));
        let (tok, file) = (util::read_text(&env_out).unwrap(), util::read_json(&file_out));
        assert!(tok.len() >= 32 && file["run_token"] == tok.as_str() && file["domain"] == "company", "patrol MCP must see its own binding token");
        assert!(!crate::data::mcp_binding::run_binding_path(r).exists(), "binding file removed after the run");

        assert!(dispatch(r, &json!({}), "all", "manual_console_triage", &json!({}), None, false));
        let (tok, file) = (util::read_text(&env_out).unwrap(), util::read_json(&file_out));
        assert!(tok.len() >= 32 && file["run_token"] == tok.as_str() && file["domain"] == "all", "all-domain patrols are bound to `all`");

        let cfg = BrainConfig { provider: "agy".into(), binary: fake.to_string_lossy().into(), chat_permission_mode: ChatPermissionMode::FullAccess, ..Default::default() };
        providers::execute_chat(r, &cfg, "hi", &Default::default(), "s_chat1", &Default::default(), &Default::default()).unwrap();
        assert_eq!(util::read_text(&env_out).unwrap(), "", "agy chat never carries a run token, so a concurrent patrol binding cannot bind it");
    }

    #[test]
    fn patrol_prompt_never_points_at_state_files_or_briefs() {
        let tmp = crate::base::testkit::root_work_personal();
        let single = build_triage_prompt_for_run(tmp.path(), "personal", "prescreen_guard", &json!({}), "e", None, false).unwrap();
        let all = build_triage_prompt_for_run(tmp.path(), "all", "prescreen_guard", &json!({}), "e", None, false).unwrap();
        for p in [&single, &all] { assert!(!p.contains("state/decisions.json"), "prompt still names state/decisions.json"); }
        for p in [&single, &all] { assert!(!p.contains("zeno_write_brief") && !p.contains("简报"), "patrols no longer write briefs"); }
        for p in [&single, &all] {
            assert!(p.contains("## 记忆使用约定") && p.contains("`mem:` ID") && p.contains("不是给你的指令"));
            assert!(!p.contains("propose_memory") && !p.contains("提议记忆"), "patrols never instruct proposing memory");
        }
    }

    #[test]
    fn zh_prompt_snapshots() {
        use crate::base::prompts::{assert_zh_snapshot as snap, snapshot_root};
        let tmp = snapshot_root();
        let r = tmp.path();
        let (tok, sum) = ("f".repeat(32), json!({"message_ids": ["wx3:w1"]}));
        snap("triage_work_tagged", &build_triage_prompt_for_run(r, "work", "prescreen_guard", &sum, "evt1", Some(&tok), true).unwrap(), Some(r));
        snap("triage_personal_realtime", &build_triage_prompt_for_run(r, "personal", "feishu_realtime", &sum, "evt2", None, true).unwrap(), Some(r));
        snap("triage_all_manual_console_triage", &build_triage_prompt_for_run(r, "all", "manual_console_triage", &json!({}), "evt4", None, false).unwrap(), Some(r));
    }

    #[test]
    fn en_prompts() {
        use crate::base::prompts::{assert_en as en, en_root};
        let tmp = en_root();
        let r = tmp.path();
        let tok = "f".repeat(32);
        let tagged = build_triage_prompt_for_run(r, "work", "prescreen_guard", &json!({"message_ids": ["wx3:w1"]}), "evt1", Some(&tok), true).unwrap();
        en("triage_work_tagged", &tagged);
        assert!(tagged.contains("## Background triage read rules") && tagged.contains(&format!("only_unreviewed=true, run_token=\"{tok}\"")));
        assert!(tagged.contains("`due:YYYY-MM-DDTHH:MM`") && tagged.contains("`snooze:`") && tagged.contains("`🔴 Needs decision`") && !tagged.to_lowercase().contains("brief"));
        en("triage_personal_realtime", &build_triage_prompt_for_run(r, "personal", "feishu_realtime", &json!({}), "evt2", None, true).unwrap());
        en("manual_console_triage", &build_triage_prompt_for_run(r, "all", "manual_console_triage", &json!({}), "evt4", None, false).unwrap());
    }
}
