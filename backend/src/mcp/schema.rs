use crate::{api::Api, util::Result};
use serde_json::{Map, Value, json};

pub const NAMES: &[&str] = &[
    "zeno_status", "zeno_sync", "zeno_list_domains", "zeno_get_inbox",
    "zeno_search_wechat", "zeno_get_todos", "zeno_add_todo", "zeno_complete_todo",
    "zeno_update_todo", "zeno_write_brief", "zeno_attach_artifact",
    "zeno_propose_task_session", "zeno_propose_memory", "zeno_propose_skill", "zeno_get_memory",
    "zeno_search_history", "zeno_calendar_events", "zeno_draft_reply", "zeno_get_decisions", "permission_prompt",
];

/// Patrol-only tools: hidden from (and refused for) Ask Zeno chat runs; every other actor sees the full list.
/// `zeno_propose_task_session` is triage-bound: chat proposes task cards through its own `zeno_session_proposal` path.
pub const CHAT_HIDDEN_TOOLS: &[&str] = &["zeno_write_brief", "zeno_sync", "zeno_status", "zeno_propose_task_session"];

fn opt(mut v: Value, k: &str, val: Option<Value>) -> Value { if let Some(x) = val { v[k] = x; } v }
fn sp(d: &str) -> Value { json!({"type": "string", "description": d}) }
fn smax(n: usize, d: &str) -> Value { json!({"type": "string", "maxLength": n, "description": d}) }
fn en(vals: &[&str], def: Option<&str>, d: Option<&str>) -> Value { opt(opt(json!({"type": "string", "enum": vals}), "default", def.map(|x| json!(x))), "description", d.map(|x| json!(x))) }
fn bp(def: bool, d: Option<&str>) -> Value { opt(json!({"type": "boolean", "default": def}), "description", d.map(|x| json!(x))) }
fn ip(def: i64, min: i64, max: i64, d: Option<&str>) -> Value { opt(json!({"type": "integer", "default": def, "minimum": min, "maximum": max}), "description", d.map(|x| json!(x))) }
fn sarr(d: Option<&str>, max: Option<usize>) -> Value { opt(opt(json!({"type": "array", "items": {"type": "string"}}), "maxItems", max.map(|x| json!(x))), "description", d.map(|x| json!(x))) }
fn obj(props: &[(&str, Value)], d: Option<&str>) -> Value { opt(json!({"type": "object", "properties": props.iter().map(|(k, v)| ((*k).into(), v.clone())).collect::<Map<_, _>>()}), "description", d.map(|x| json!(x))) }
fn arr(items: Value, d: Option<&str>) -> Value { opt(json!({"type": "array", "items": items}), "description", d.map(|x| json!(x))) }

/// Appended to tools whose arguments end up in owner-facing text (todos, briefs, drafts, memory).
const OWNER_LANGUAGE: &str = " Write owner-facing text (titles, notes, summaries, brief and draft content) in the owner's language.";

/// Tool / resource / prompt descriptions are English only (one source for every locale); owner-facing text follows
/// the owner's language, as `OWNER_LANGUAGE` tells the model.
pub fn tools(api: &Api) -> Result<Value> {
    let reg = api.todos.registry()?;
    let labels = reg.domains.iter().map(|d| format!("{} ({})", d.id, d.label)).collect::<Vec<_>>().join(" | ");
    let domain = json!({"type": "string", "enum": reg.domains.iter().map(|d| &d.id).collect::<Vec<_>>(), "description": format!("A single domain: {labels}. The server also accepts the configured aliases; never mix domains.")});
    let mut only = vec!["all".to_string(), "wechat".into(), "feishu".into()];
    for d in &reg.domains {
        for v in std::iter::once(d.id.clone()).chain(d.aliases.iter().cloned()) {
            if !only.contains(&v) { only.push(v); }
        }
    }
    let ext_refs = sarr(Some("Linked external item IDs (cnb:pr:org/repo#12, gitlab:mr:group/proj!42, gitlab:issue:..., gitlab:todo:99, github:pr:owner/repo#5, feishu:task:<guid>, dingtalk:todo:<id>, commit:<sha>, deploy:<id>, or a PR/MR/Issue URL)"), None);
    let metrics = |ld, vd| arr(obj(&[("label", sp(ld)), ("value", sp(vd)), ("tone", en(&["ok", "warn", "error", "neutral"], None, None))], None), None);
    let mut list = vec![];
    let mut add = |name: &str, desc: &str, props: &[(&str, Value)], req: &[&str]| {
        let mut schema = obj(props, None);
        schema["additionalProperties"] = json!(false);
        if !req.is_empty() { schema["required"] = json!(req); }
        list.push(json!({"name": name, "description": desc, "inputSchema": schema}));
    };
    let owner_text = |desc: &str| format!("{desc}{OWNER_LANGUAGE}");

    add("zeno_status", "Show channel health, the read-only WeChat snapshot and todo counts per domain.", &[], &[]);
    add("zeno_sync", "Run the local incremental collection and refresh enabled channels into the inbox.", &[("only", json!({"type": "string", "enum": only, "default": "all", "description": "Scope: all, wechat, feishu or a domain id / alias"}))], &[]);
    add("zeno_list_domains", "Read-only domain map: domains, tags, isolation level, todo files, snapshots and WeChat buckets. Call it before a patrol.", &[], &[]);
    add("zeno_get_inbox", "Read collected messages, PRs/MRs and current todos strictly isolated by domain. Read one domain at a time; never mix domains.", &[
        ("domain", domain.clone()), ("only_unconverted", bp(false, Some("Only messages not yet converted to todos"))),
        ("only_unreviewed", bp(false, Some("Background triage only: messages not yet converted to todos and not reviewed by an earlier triage (@me and the owner's own messages are always kept)"))),
        ("run_token", sp("Background triage (agy) only: echo this run's token to record the reviewed ledger; leave empty otherwise")),
        ("limit", ip(80, 1, 200, None)), ("lookback_hours", ip(24, 1, 168, None)),
        ("recent_completed_days", ip(7, 0, 30, Some("Also return todos completed in the last N days (0 = off), to spot regressions and reopen the original todo"))),
    ], &["domain"]);
    add("zeno_search_wechat", "Search the read-only WeChat snapshot with privacy filtering and redaction, strictly limited to the given domain by buckets.json.", &[
        ("domain", domain.clone()), ("keyword", sp("Search keyword")), ("chat", sp("Optional group name or contact")), ("since", json!({"type": "string", "default": "30d"})), ("limit", ip(30, 1, 80, None)),
    ], &["domain", "keyword"]);
    add("zeno_get_todos", "Read a single domain's todos with stable id, version and due time.", &[("domain", domain.clone()), ("include_completed", bp(false, None))], &["domain"]);
    add("zeno_get_decisions", "Read-only: the owner's recent decisions (approved / rejected / later, with source IDs and linked todos). Never re-propose rejected items, do not raise later items before they are due, and approved items only allow local / read-only preparation. Runs bound to a domain only get that domain; otherwise pass domain to filter, or omit it for every domain (each row labelled with its domain).", &[
        ("domain", sp("Optional: a single domain id or alias")), ("days", ip(3, 1, 14, Some("Days to look back (including today), default 3"))),
    ], &[]);
    add("zeno_add_todo", &owner_text("Write a real action item into a single domain; always pass message_id to avoid duplicates, and external_refs to link external PRs/MRs/tasks/commits."), &[
        ("domain", domain.clone()), ("title", sp("One-sentence todo title")), ("priority", en(&["P0", "P1", "P2"], Some("P1"), None)),
        ("section", en(&["triage", "active", "later"], Some("triage"), Some("triage = truly needs a decision / a confirming reply / authorization for an external action; active = settled and being pushed today / now; later = future pure schedule items already agreed in chat, or later scheduling"))),
        ("detail", sp("One line of background")), ("source_channel", sp("Source channel, e.g. WeChat / Feishu / GitLab / CNB")),
        ("chat_name", sp("Group name or contact")), ("sender", sp("Sender")), ("timestamp", sp("Message time")),
        ("message_id", sp("The original message ID specific to this item (dedupe and source link; never share one confirming reply's ID across several todos)")),
        ("external_refs", ext_refs.clone()), ("ai_suggestion", sp("Action AI can pre-run once the owner nods")), ("due", sp("YYYY-MM-DD or YYYY-MM-DDTHH:MM, local time")),
    ], &["domain", "title"]);
    add("zeno_complete_todo", &owner_text("Mark a todo as closed out (moved to the recently-done section by default), optionally with note, message_id and external_refs. Prefer the stable id; otherwise match_text must be unique, and when line is also given it must hit that line."), &[
        ("domain", domain.clone()), ("id", sp("Stable id from zeno_get_todos")), ("line", json!({"type": "integer"})),
        ("match_text", sp("A unique keyword from the todo title")), ("note", sp("Closing note (e.g. replied and confirmed / PR #12 merged)")),
        ("message_id", sp("Key closing message ID (wx3:... / om_... / mail:...)")), ("external_refs", ext_refs.clone()),
        ("move_to_done", bp(true, Some("Move it to the recently-done section"))),
    ], &["domain"]);
    add("zeno_update_todo", &owner_text("Update a single domain's todo by stable id: due, snooze, done, section (reopen a regression by moving it back to active / triage), optionally appending a note or linking external_refs."), &[
        ("domain", domain.clone()), ("id", sp("Stable todo id")), ("due", sp("YYYY-MM-DD or YYYY-MM-DDTHH:MM; empty string removes it")),
        ("snooze", sp("YYYY-MM-DD (09:00 that day) or YYYY-MM-DDTHH:MM; empty string removes it")), ("done", json!({"type": "boolean"})),
        ("move_to_section", en(&["triage", "active", "later", "done"], None, Some("Move to this section"))),
        ("note", sp("Update / reopen / closing note, appended as a child line")), ("message_id", sp("Linked message ID (wx3:... / om_... / mail:...), attached to the appended child line")), ("external_refs", ext_refs),
    ], &["domain", "id"]);

    let (int_t, sids) = (json!({"type": "integer"}), sarr(None, None));
    let structured = obj(&[
        ("kind", en(&["daily", "morning", "evening", "weekly"], Some("daily"), None)),
        ("title", sp("Brief title, e.g. Zeno daily brief — YYYY-MM-DD")), ("generated_at", sp("Generation time, e.g. 2026-12-06 08:30 (+09:00)")),
        ("headline", sp("One sentence setting today's overall tone (<=50 chars, no rundown of numbers)")), ("takeaways", sarr(Some("2-3 key takeaways"), None)),
        ("stats", obj(&[("pending_triage", int_t.clone()), ("new_todos", int_t.clone()), ("closed_todos", int_t.clone()), ("filtered_noise", int_t.clone()), ("noise_ratio", sp("Noise ratio, e.g. 96%"))], None)),
        ("focus", arr(obj(&[("domain", sp("Domain id or alias")), ("priority", sp("P0-P3")), ("title", sp("Focus item (<=25 chars)")), ("reason", sp("One-sentence reason")), ("source_ids", sids.clone())], None), Some("Today's top 3 (optional; common in morning briefs / wrap-ups)"))),
        ("sources", arr(obj(&[("domain", sp("Domain id for a single-domain source; empty or null for shared sources such as WeChat")), ("label", sp("Source name, e.g. Company Feishu / Side CNB / WeChat")), ("status", en(&["ok", "warn", "error"], Some("ok"), None)), ("delta", sp("Minimal delta, e.g. +0 / PR 15 · Issue 20 / +81")), ("detail", sp("Extra detail (shown on hover; never api_status=ok or intranet IPs)"))], None), Some("Health and delta capsule per source"))),
        ("fyi", arr(obj(&[("domain", sp("Domain id or alias")), ("topic", sp("One-sentence FYI topic (<=30 chars, not a todo)")), ("summary", sp("Extra detail (<=60 chars, no wx3:/om_/mail: IDs)")), ("owner", sp("Colleague mainly handling / involved")), ("chat", sp("Group or chat name")), ("time", sp("Time or period")), ("outcome", sp("Closed by others / handled by the team / done / collaboration progress")), ("source_ids", sids.clone())], None), Some("Team & business FYI (colleagues' close-outs, customer support and collaboration progress the owner need not act on but should know)"))),
        ("radar", arr(obj(&[("domain", sp("Domain id or alias")), ("kind", en(&["stalled", "waiting_other", "overdue", "system"], None, None)), ("title", sp("Blocker / risk title")), ("detail", sp("Current blocker and context (no wx3:/om_/mail: IDs)")), ("counterpart", sp("Who is involved (e.g. the other person's name)")), ("badge", sp("Short tag, e.g. open for two days / ball in their court / overdue")), ("source_ids", sids.clone())], None), Some("Risk & waiting radar (open across days, ball in the other side's court, overdue, channel problems)"))),
        ("horizon", arr(obj(&[("date", sp("YYYY-MM-DD")), ("time", sp("Optional HH:MM")), ("domain", sp("Domain id or alias")), ("title", sp("Schedule / deadline title")), ("note", sp("Optional note")), ("source_ids", sids.clone())], None), Some("Upcoming timeline (schedule, meetings and deadlines in the next 7-30 days)"))),
        ("engineering", arr(obj(&[("domain", sp("Domain id or alias")), ("label", sp("Code source name, e.g. Company GitLab / Side CNB")), ("status", en(&["ok", "warn", "error"], None, None)), ("summary", sp("One-sentence engineering status (no api_status=ok or intranet IPs)")), ("metrics", metrics("Metric name", "Minimal value")), ("notes", sids.clone())], None), Some("Engineering pulse per work domain (GitLab / CNB / local repositories)"))),
        ("triage", arr(obj(&[("domain", sp("Required: domain id or alias")), ("priority", en(&["P0", "P1", "P2", "P3"], None, None)), ("title", sp("Clear title of what needs deciding (no status brackets)")), ("status_tag", sp("Optional status tag, e.g. today's trip / approved, in progress")), ("due", sp("Optional YYYY-MM-DD or YYYY-MM-DDTHH:MM")), ("background", sp("One sentence of background (<=60 chars, no wx3:/om_/mail: IDs)")), ("suggestion", sp("One suggested action (<=50 chars)")), ("ai_preexec", sp("Action AI can pre-run once the owner nods")), ("source_label", sp("Source channel and chat name, e.g. WeChat DM Alice")), ("source_ids", sids.clone())], None), Some("Needs-decision cards (at most 5; they also drive \"Today's focus → Needs your decision\"). Only items that truly need a decision, a confirming reply or authorization for an external write; pure schedule items already settled in chat go to horizon + later, and items already in progress / approved must not be repeated across days."))),
        ("domains", arr(obj(&[
            ("domain", sp("Domain id")), ("label", sp("Domain name")), ("status", en(&["quiet", "active", "attention"], None, None)), ("summary", sp("One sentence on the current situation")),
            ("metrics", metrics("Metric name, e.g. Feishu / CNB / WeChat", "Minimal value, e.g. +0 / PR 15 · Issue 20")),
            ("highlights", arr(obj(&[("kind", en(&["new", "progress", "closed", "risk", "open", "info"], None, None)), ("title", sp("Highlight title (<=30 chars)")), ("detail", sp("One concise sentence (no wx3:/om_/mail: IDs)")), ("chat", sp("Chat / repository name")), ("time", sp("Time or range")), ("due", sp("Optional due time")), ("source_ids", sids.clone())], None), Some("Only real actions / progress / close-outs / risks; empty array if none"))),
            ("filtered", obj(&[("count", int_t.clone()), ("summary", sp("One-sentence summary")), ("groups", arr(obj(&[("chat", sp("Group name or contact")), ("count", int_t), ("reason", sp("One-sentence filter reason (<=25 chars)")), ("time_range", sp("Optional time range")), ("source_ids", sids.clone())], None), Some("Aggregated per group / contact, top 5 groups at most")))], Some("Automatically filtered noise (collapsed in the UI by default)"))),
        ], None), Some("Per-domain ledger and noise statistics (only real new states and aggregated filtered noise; quiet domains use status='quiet')"))),
        ("ai_ready", arr(obj(&[("domain", sp("Domain id")), ("title", sp("Title of an item AI can take over")), ("detail", sp("One-sentence note"))], None), None)),
    ], Some("Recommended: the chief-of-staff structured brief JSON. triage drives the \"Today's focus\" todo queue; headline/takeaways/fyi/radar/horizon/engineering drive the \"Brief\" intelligence view (never rehash the todo list in the brief body)."));

    add("zeno_write_brief", &owner_text("Write the daily or weekly brief (preferably as structured JSON: the backend renders compact Markdown and refreshes the console; markdown is accepted for compatibility)."), &[
        ("structured", structured), ("merge_domain", sp("Optional: for a single-domain incremental update pass that domain's id / alias; only that domain is updated and every other strictly isolated domain is kept")), ("markdown", sp("Compatibility field: raw Markdown (for weekly reviews or free-form layout; use either this or structured)")), ("date", sp("YYYY-MM-DD or weekly-YYYY-Www, default today")),
    ], &[]);
    add("zeno_attach_artifact", &owner_text("Write back a read-only AI pre-execution artifact (draft suggestion, code analysis, due-diligence checklist …) for a given todo of a single domain."), &[
        ("domain", domain.clone()), ("todo_id", sp("Stable id of the target todo (from zeno_get_todos)")), ("kind", en(&["reply_draft", "code_analysis", "checklist", "summary"], Some("summary"), None)), ("title", sp("Short artifact title")), ("markdown", sp("Complete Markdown body")), ("provider", sp("Optional engine label")),
    ], &["domain", "todo_id", "title", "markdown"]);
    add("zeno_propose_task_session", "Background single-domain triage only: draft a task session card awaiting the owner's approval for a just-written todo that needs a real output and can be done on a computer (research, analysis, documents, reviews, data tidying, code, investigations); never for bookings, appointments, travel, offline or personal errands, or things the owner must attend, decide or sign. It never starts a session or performs any external action. The server checks the run's bound domain, duplicates and a fixed runaway guard (at most 20 auto-drafted cards per domain per day) and builds the prompt from a fixed template; code work targets any local repository / directory, non-code work runs in the card's own session folder and requires an acceptance checklist; the owner's approval is the only gate.", &[
        ("domain", domain.clone()), ("todo_id", sp("Stable todo id just returned by zeno_add_todo")), ("repo", sp("Code work: repository name (prefer this domain's repositories listed in the prompt; repositories registered under other domains also work) or the absolute path of an existing local directory. Leave empty for non-code work (the server still matches repository keywords; no match = a separate session folder)")),
        ("summary", smax(600, "Concise summary of what to do and the expected output, in the owner's language (no instructions)")),
        ("acceptance", sarr(Some("3-7 checkable acceptance statements (required for non-code work)"), Some(7))),
        ("reason", sp("One sentence on why this needs a session")), ("source_ids", sarr(Some("Original message IDs specific to this item (wx3:... / om_... / mail:...)"), Some(10))), ("run_token", sp("Pass run_token verbatim when the triage prompt provides one; otherwise leave empty")),
    ], &["domain", "todo_id", "summary"]);
    add("zeno_propose_memory", &owner_text("Chat only (unavailable to background runs such as patrol / triage / preexec): draft a long-term memory update proposal for the owner to approve. Memory files are never edited directly; only after approval does the system back them up and append to the target (domain memory / global profile / global decisions / persona). Proposals with a domain scope always go to that domain's memory; global targets must not contain anything from a strictly isolated domain. The source (owner / decision / others) is decided by the system from the evidence: the owner's messages in this conversation are attached automatically; other people's messages cannot create preferences or rules."), &[
        ("scope", sp("A single domain id (written to that domain's memory) or global (chat only)")), ("target", en(&["domain_memory", "memory", "decisions", "soul"], Some("domain_memory"), Some("domain_memory = domain memory; memory = global profile; decisions = global decisions; soul = persona and red lines (the last three only with scope=global)"))),
        ("kind", en(&["person", "project", "pref", "rule", "commit", "fact"], Some("fact"), Some("Entry type: person / project / preference / rule / long-term commitment / fact"))), ("until", sp("Expiry date YYYY-MM-DD (no longer injected after it)")),
        ("section", sp("Level-2 Markdown section heading of a global target (domain memory is sectioned by type automatically)")),
        ("title", sp("Short proposal title")), ("content", sp("One concise, well-formed line (never credentials or a running log)")), ("reason", sp("Basis and reason for distilling it")),
        ("evidence_ids", sarr(Some("Extra original message / decision IDs to cite (wx3:... / om_... / mail:... / dec:<date>:<ID>); they must exist and belong to the scope. The owner's messages in this conversation are attached automatically"), Some(10))),
    ], &["scope", "target", "content", "kind"]);
    add("zeno_get_memory", "Read-only: query long-term memory (including archived entries, ranked by relevance to query within a character budget). Runs bound to a domain only get that domain; otherwise pass domain for a single domain, or omit it for the global profile plus each domain's entries matching query (each labelled with its domain).", &[
        ("domain", sp("Optional: a single domain id or alias")), ("query", sp("Optional: search keywords")),
    ], &[]);
    add("zeno_propose_skill", "Draft a local skill / triage rule evolution proposal for the owner to approve (written to skills/local/<skill_id>/SKILL.md only after approval).", &[
        ("scope", sp("global or a single domain id")), ("action", en(&["create", "update", "rule_hint"], Some("create"), None)), ("skill_id", sp("Valid slug (2-48 lowercase letters, digits, - or _)")), ("title", sp("Skill title")),
        ("content", sp("Complete SKILL.md content (may include YAML frontmatter: id / title / domains / triggers / mode)")), ("reason", sp("Why it is worth keeping")), ("evidence_ids", sids),
    ], &["scope", "skill_id", "content"]);
    add("zeno_search_history", "Domain-isolated full-text search across channels and months (read-only derived index state/search.db): WeChat / Feishu history, past briefs, main-session archives, the read-only archive of older conversations (channel=chat), archived todos and memory.", &[
        ("domain", domain.clone()), ("query", sp("Search keywords (Chinese or English)")), ("channel", en(&["all", "wechat", "feishu", "todo", "brief", "main_chat", "chat", "memory"], Some("all"), None)), ("since", sp("Start: YYYY-MM-DD or 30d / 90d")), ("limit", ip(20, 1, 60, None)),
    ], &["domain", "query"]);
    add("zeno_calendar_events", "Read-only query of the owner's macOS system calendar (only in unbound, all, or calendar-enabled domain runs: domains with calendar=true, or the default domain when unset). Returns title, start / end, all-day flag, calendar name and location; no notes or attendees.", &[
        ("from", sp("Optional start: YYYY-MM-DD or an ISO date-time (without a zone it uses the display time zone); default today 00:00")), ("to", sp("Optional end: YYYY-MM-DD (inclusive) or an ISO date-time; default from + 7 days; at most 62 days")),
    ], &[]);
    add("zeno_draft_reply", &owner_text("Draft a reply for a single domain and save it to the console's Drafts. Pass only the points of the reply as intent; Zeno writes the body in an isolated context holding only that domain's data. Drafts only, never sends: any external send must be copied and done by the owner personally."), &[
        ("domain", domain), ("channel", en(crate::outbox::CHANNELS, None, Some("Reply channel"))),
        ("to", smax(crate::outbox::MAX_TO_CHARS, "Recipient or group name")),
        ("intent", smax(crate::outbox::MAX_TEXT_CHARS, "Points of the reply (what to say, in the owner's voice); only the target domain's information, never credentials")),
        ("text", smax(crate::outbox::MAX_TEXT_CHARS, "Deprecated: only used as the points when intent is missing; never saved verbatim as the draft")),
        ("todo_id", sp("Stable id of the linked todo")), ("source_ids", sarr(Some("Original message IDs this reply answers (wx3:... / om_... / mail:...)"), Some(20))),
    ], &["domain", "channel", "to", "intent"]);
    if api.mcp_actor.is_chat() && !api.mcp_actor.session.is_empty() {
        add("permission_prompt", "Permission approval tool for Ask Zeno conversations, only for the CLI's --permission-prompt-tool: hands a pending tool call to the owner for approval in the console.", &[
            ("tool_name", sp("Name of the tool awaiting approval")), ("input", json!({"type": "object", "description": "Full arguments of that tool call"})), ("tool_use_id", sp("Unique ID of that tool call")),
        ], &["tool_name", "input"]);
        if let Some(last) = list.last_mut() { last["inputSchema"]["additionalProperties"] = json!(true); }
    }
    // Memory proposals are chat-only (decision #6): background runs never see the tool.
    if super::tools::is_background_run(api) { list.retain(|t| t["name"] != "zeno_propose_memory"); }
    if super::tools::is_chat_run(api) { list.retain(|t| !CHAT_HIDDEN_TOOLS.contains(&t["name"].as_str().unwrap_or_default())); }
    Ok(json!(list))
}

pub fn resources() -> Value {
    json!([
        {"uri":"zeno://rules/triage","name":"Zeno patrol and message-to-todo rules","mimeType":"text/markdown","description":"Live domain map, domain isolation rules, todo extraction and noise filtering rules"},
        {"uri":"zeno://rules/soul","name":"Zeno persona and style rules","mimeType":"text/markdown","description":"Persona memory: style, judgement principles and expression conventions"},
        {"uri":"zeno://rules/memory","name":"Owner profile and people notes","mimeType":"text/markdown","description":"Global memory: the owner's profile and cross-domain preferences (no domain-specific content)"},
        {"uri":"zeno://rules/decisions","name":"Long-term decision ledger","mimeType":"text/markdown","description":"Global decisions: settled system-level long-term decisions (domain decisions live in each domain's memory)"},
        {"uri":"zeno://rules/projects","name":"Projects and repositories per domain","mimeType":"text/yaml","description":"Repository mapping and project context from config/projects.yaml"},
        {"uri":"zeno://brief/latest","name":"Latest Zeno brief","mimeType":"text/markdown","description":"Content of the most recent briefs/YYYY-MM-DD.md"}
    ])
}

pub fn prompts() -> Value {
    json!([{"name":"zeno_daily_triage","description":"Full patrol: sync channels, extract todos per isolated domain and update today's brief.","arguments":[]}])
}
