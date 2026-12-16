//! M4 task groups (`docs/design/task-sessions.md` §13, §14): Ask Zeno splits one goal into ≤ 5 task-session cards
//! (each of one domain; a group may span domains since §14) plus an optional independent review card, the owner approves or rejects the whole group at once,
//! the children run in parallel and, once every child reached a terminal state, ONE Fast Brain call joins their
//! results into a summary (deterministic concatenation when Fast Brain is off or fails). The summary goes to the
//! originating chat session, the main session, Feishu and the linked todo; then the review card (approved with the
//! group) starts with the children's archived deliverables as inputs, and its result is appended to the summary.
//!
//! Store: `state/task_groups/<domain>/<gid>.json` (groups whose cards span domains: `<domain>` = [`MULTI`]), guarded
//! by `state/locks/task-group-<domain>-<gid>.lock`; every card id maps to its own domain in `card_domains`. Lock
//! order is group → proposal (the group path calls `proposals::approve_session_with` / `reject_with` while holding the
//! group lock; nothing holding a proposal lock waits for a group lock: the join only ever *tries* the group lock).
use crate::{
    api::Http, brain::{fast, providers}, chat, events, i18n, prompts,
    proposals::{self, ActionProposal, CreateSessionProposalInput},
    task_session::{self, InputRef}, todos::Todos, untrusted,
    util::{self, Lock, Result, clip, iso_now, s},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::{Path, PathBuf}, sync::atomic::{AtomicU64, Ordering}};

/// Store domain of a group whose cards span several domains (design §14).
pub const MULTI: &str = "all";
/// Children per group (owner decision §13.1 #2).
pub const MAX_CHILDREN: usize = 5;
/// `system_event` kind of the summary in the chat sessions (`ref_id` = group id).
pub const EVENT_KIND: &str = "task_group_done";
const GOAL_MAX_CHARS: usize = 400;
const SUMMARY_MAX_CHARS: usize = 8_000;
const EXCERPT_CHARS: usize = 1_500;
const FALLBACK_EXCERPT_CHARS: usize = 300;
const EVENT_BODY_CHARS: usize = 3_000;
/// Harvested children without a verification record wait this long for the coding-loop backstop to queue one.
const BACKSTOP_WAIT_MINUTES: i64 = 35;
const MAX_LISTED: usize = 30;
static GROUP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Per-card outcome of the group approval.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ChildResult {
    pub id: String,
    pub ok: bool,
    /// Card status after the attempt (`executed`, `failed`, `pending_approval`, `rejected` …).
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Which deliveries of the summary already went out (retried by [`tick`] until done).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Delivered { pub session: bool, pub main: bool, pub feishu: bool, pub todo: bool }
impl Delivered { fn all(&self) -> bool { self.session && self.main && self.feishu && self.todo } }

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TaskGroup {
    pub id: String,
    pub domain: String,
    pub goal: String,
    /// Chat session the group was drafted in (the summary goes back there first).
    pub session_id: Option<String>,
    pub todo_id: Option<String>,
    pub children: Vec<String>,
    pub review_id: Option<String>,
    /// `pending` | `running` | `partial` (approved, some card did not start) | `summarizing` | `done` | `cancelled`
    pub status: String,
    pub summary: Option<String>,
    /// `fast_brain` | `fallback`
    pub summary_by: Option<String>,
    /// Review card: `approved_pending` (approved with the group, starts after the summary) | `not_approved` |
    /// `started` | `start_failed` | `finished` | `skipped`
    pub review_state: Option<String>,
    pub review_error: Option<String>,
    pub results: Vec<ChildResult>,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
    pub approved_at: Option<String>,
    pub finished_at: Option<String>,
    pub rejected_at: Option<String>,
    pub reject_reason: Option<String>,
    pub delivered: Delivered,
    /// Domain of every card (children and review card) by id; groups drafted before §14 leave it empty (= `domain`).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub card_domains: BTreeMap<String, String>,
    /// Domain of `todo_id` when it differs from `domain` (cross-domain groups).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub todo_domain: Option<String>,
    /// Some card's domain was inferred (all view without an explicit domain); the card carries the reason.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub inferred_domain: bool,
    /// `auto` when full-auto mode approved the group (design §15): its children start through the auto queue.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approved_by: Option<String>,
}

impl TaskGroup {
    /// Domain of card `id` of this group.
    pub fn card_domain(&self, id: &str) -> &str { self.card_domains.get(id).map(String::as_str).unwrap_or(&self.domain) }
    /// The group's one domain, `None` when its cards span several.
    pub fn single_domain(&self) -> Option<&str> { (self.domain != MULTI).then_some(self.domain.as_str()) }
    /// Domain of the linked todo.
    pub fn todo_domain(&self) -> &str { self.todo_domain.as_deref().unwrap_or(&self.domain) }
    fn holds_domain(&self, domain: &str) -> bool { self.card_domains.values().any(|d| d == domain) }
    fn read_card(&self, root: &Path, id: &str) -> Option<ActionProposal> { proposals::read_proposal(root, self.card_domain(id), id).ok().flatten() }
}

fn dom_dir(root: &Path, domain: &str) -> PathBuf { root.join("state/task_groups").join(domain) }
fn group_path(root: &Path, domain: &str, gid: &str) -> PathBuf { dom_dir(root, domain).join(format!("{gid}.json")) }
fn lock_name(domain: &str, gid: &str) -> String { format!("task-group-{domain}-{gid}.lock") }
pub fn valid_group_id(gid: &str) -> bool { gid.starts_with("g_") && gid.len() <= 64 && util::valid_store_id(gid) }

pub fn read(root: &Path, domain: &str, gid: &str) -> Option<TaskGroup> {
    if !valid_group_id(gid) || !util::valid_store_id(domain) { return None; }
    util::read_typed::<TaskGroup>(&group_path(root, domain, gid)).ok().flatten().filter(|g| g.domain == domain && g.id == gid)
}
fn save(root: &Path, g: &mut TaskGroup) -> Result<()> {
    g.updated_at = iso_now();
    util::write_typed(&group_path(root, &g.domain, &g.id), g)
}
fn list_domain(root: &Path, domain: &str) -> Vec<TaskGroup> { util::load_json_dir::<TaskGroup>(&dom_dir(root, domain)) }

/// Group `gid` as seen from a card of `card_domain`: stored under that domain, or a cross-domain group that holds a
/// card of that domain.
pub fn find(root: &Path, card_domain: &str, gid: &str) -> Option<TaskGroup> {
    read(root, card_domain, gid).or_else(|| read(root, MULTI, gid).filter(|g| card_domain != MULTI && g.holds_domain(card_domain)))
}

/// 0-based position and domain of child `pid` of group `gid` (never the review card), the group looked up from a
/// card of `card_domain` (the review card that takes the child's deliverables).
pub fn child_of(root: &Path, card_domain: &str, gid: &str, pid: &str) -> Option<(usize, String)> {
    let g = find(root, card_domain, gid)?;
    let i = g.children.iter().position(|c| c == pid)?;
    Some((i, g.card_domain(pid).to_string()))
}

/// Why a single-card approval of `doc` is refused (its group decides): children of a group still waiting for the
/// group approval and the review card (started by the group after the summary). `None` otherwise.
pub fn single_approval_block(root: &Path, doc: &ActionProposal) -> Option<&'static str> {
    let g = find(root, &doc.domain, doc.group_id.as_deref()?)?;
    if g.review_id.as_deref() == Some(doc.id.as_str()) { return Some("该卡片是任务组的审查卡，随整组批准，汇总完成后自动启动"); }
    (g.status == "pending").then_some("该卡片属于待批准的任务组，请在任务组卡片中整组批准")
}

// ---------------------------------------------------------------------------
// Create
// ---------------------------------------------------------------------------

/// `propose_task_group` arguments. `domain` is the group's explicit (or focused) domain and the default of every
/// child; empty in the all view, where each child without its own `domain` gets an inferred one (design §14).
#[derive(Clone, Debug, Default)]
pub struct CreateGroupInput {
    pub domain: String,
    pub goal: String,
    pub session_id: Option<String>,
    pub todo_id: Option<String>,
    pub created_by: String,
    /// Raw task objects `{title, prompt, acceptance[], repo?, context?, attachments?, domain?}`.
    pub tasks: Vec<Value>,
    /// Optional `{title, acceptance[], domain?}`.
    pub review: Option<Value>,
}

/// Domain of one card of a group: explicit, else the group default, else inferred. `(domain, inference reason)`.
fn card_domain_of(store: &Todos, raw: &str, default: Option<&str>, infer: impl FnOnce() -> Result<crate::domain_pick::Picked>) -> Result<(String, Option<String>)> {
    match explicit_domain(store, raw)?.or_else(|| default.map(str::to_string)) {
        Some(d) => Ok((d, None)),
        None => infer().map(|p| (p.domain, Some(p.reason))),
    }
}
/// A registered domain named by `raw`; `None` when empty or `all`, an error when unknown.
pub(crate) fn explicit_domain(store: &Todos, raw: &str) -> Result<Option<String>> {
    let raw = raw.trim();
    if raw.is_empty() || raw == MULTI { return Ok(None); }
    store.lookup(raw)?.ok_or_else(|| format!("未知域：{raw}")).map(Some)
}

/// Validates the whole request first (1–5 tasks, known domains, non-empty goal / titles / prompts), then creates the
/// cards and the group. Each card has one domain (explicit, the group's, or inferred); the group is stored under
/// that domain when all cards share it, else under [`MULTI`]. Never starts anything. A card that fails to be created
/// rolls the already created ones back (rejected, no lessons). Background triage never creates groups.
pub fn create(root: &Path, input: CreateGroupInput) -> Result<(TaskGroup, Vec<ActionProposal>)> {
    if input.created_by == proposals::CREATED_BY_AUTO_TRIAGE { return Err("后台分拣不能起草任务组".into()); }
    let store = Todos::new(root);
    let group_domain = explicit_domain(&store, &input.domain)?;
    let goal = util::clean(&providers::redact_secrets(input.goal.trim()));
    if goal.is_empty() { return Err("任务组目标不能为空".into()); }
    let goal = clip(&goal, GOAL_MAX_CHARS);
    if input.tasks.is_empty() { return Err("任务组至少需要 1 个子任务".into()); }
    if input.tasks.len() > MAX_CHILDREN { return Err(format!("任务组最多 {MAX_CHILDREN} 个子任务（收到 {} 个）", input.tasks.len())); }
    let todo_id = input.todo_id.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
    let todo_domain = match todo_id.as_deref() {
        None => None,
        Some(tid) => match group_domain.as_deref().filter(|d| store.get(d, tid).ok().flatten().is_some()) {
            Some(d) => Some(d.to_string()),
            None => Some(crate::domain_pick::todo_domain(root, tid)?.ok_or_else(|| format!("todo_id {tid} 不存在"))?),
        },
    };
    let mut plan: Vec<(String, Option<String>)> = vec![];
    for (i, t) in input.tasks.iter().enumerate() {
        if !t.is_object() { return Err(format!("第 {} 个子任务格式无效", i + 1)); }
        if s(&t["title"]).trim().is_empty() || s(&t["prompt"]).trim().is_empty() { return Err(format!("第 {} 个子任务缺少标题或任务说明", i + 1)); }
        let (title, prompt) = (s(&t["title"]), s(&t["prompt"]));
        let repo = util::first_str(t, &["repo", "repo_path", "repo_name"]).unwrap_or("").to_string();
        plan.push(card_domain_of(&store, &s(&t["domain"]), group_domain.as_deref(), || {
            crate::domain_pick::infer(root, todo_id.as_deref(), &repo, &[&[&title, &prompt], &[&goal]])
        }).map_err(|e| format!("第 {} 个子任务：{e}", i + 1))?);
    }
    let review = input.review.as_ref().filter(|r| r.is_object());
    let review_domain = match review {
        None => None,
        Some(r) => {
            let single = plan.iter().all(|(d, _)| *d == plan[0].0).then(|| plan[0].0.clone());
            Some(match explicit_domain(&store, &s(&r["domain"]))?.or(single).or_else(|| group_domain.clone()) {
                Some(d) => d,
                None => store.registry()?.default_domain().id.clone(),
            })
        }
    };
    let session_id = input.session_id.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let mut all_domains: Vec<&str> = plan.iter().map(|(d, _)| d.as_str()).chain(review_domain.as_deref()).collect();
    all_domains.sort_unstable();
    all_domains.dedup();
    let domain = match all_domains.as_slice() { [one] => one.to_string(), _ => MULTI.to_string() };
    let todo_for = |d: &str| todo_id.clone().filter(|_| todo_domain.as_deref() == Some(d));

    let now = iso_now();
    let gid = format!("g_{}", util::sha256(format!("{domain}|{now}|{}|{goal}", GROUP_SEQ.fetch_add(1, Ordering::Relaxed)), 12));
    let loc = crate::runtime::locale(root);
    let mut created: Vec<ActionProposal> = vec![];
    let rollback = |created: &[ActionProposal]| for p in created {
        let _ = proposals::reject_with(root, &json!({"domain": p.domain, "id": p.id}), false, false);
    };
    for (t, (card_dom, reason)) in input.tasks.iter().zip(&plan) {
        let wanted: Vec<String> = t["attachments"].as_array().into_iter().flatten().map(s).collect();
        let inputs = match session_id.as_deref().filter(|_| !wanted.is_empty()) {
            Some(sid) => task_session::chat_refs(root, sid, &wanted),
            None if !wanted.is_empty() => Err("只能带入本会话的附件".to_string()),
            None => Ok(vec![]),
        };
        let res = inputs.and_then(|inputs| proposals::create_session_proposal(root, CreateSessionProposalInput {
            domain: card_dom.clone(), todo_id: todo_for(card_dom), session_id: session_id.clone(), created_by: input.created_by.clone(),
            repo_hint: util::first_str(t, &["repo", "repo_path", "repo_name"]).unwrap_or("").into(),
            title: s(&t["title"]), prompt: s(&t["prompt"]), use_worktree: t["use_worktree"].as_bool(),
            base_ref: t["base_ref"].as_str().map(str::to_string), branch: t["branch"].as_str().map(str::to_string),
            reason: s(&t["reason"]), background: task_session::context_chunk(loc, &s(&t["context"])).into_iter().collect(),
            acceptance: task_session::clean_acceptance(&t["acceptance"]), inputs,
            workspace_kind: t["workspace_kind"].as_str().map(str::to_string), group_id: Some(gid.clone()),
            domain_reason: reason.clone(), ..Default::default()
        }));
        match res {
            Ok(p) => created.push(p),
            Err(e) => { rollback(&created); return Err(e); }
        }
    }
    let children: Vec<String> = created.iter().map(|p| p.id.clone()).collect();
    let mut review_id = None;
    if let (Some(r), Some(rdom)) = (review, review_domain.as_deref()) {
        let title = Some(util::clean(&s(&r["title"]))).filter(|t| !t.is_empty()).unwrap_or_else(|| prompts::text(loc, "group.review.default_title").into());
        let res = proposals::create_session_proposal(root, CreateSessionProposalInput {
            domain: rdom.to_string(), todo_id: todo_for(rdom), session_id: session_id.clone(), created_by: input.created_by.clone(),
            title: title.clone(), prompt: review_task(loc, &goal), acceptance: task_session::clean_acceptance(&r["acceptance"]),
            workspace_kind: Some(task_session::SESSION_DIR.into()), group_id: Some(gid.clone()),
            reason: prompts::text(loc, "group.review.reason").into(), ..Default::default()
        });
        match res {
            Ok(p) => { review_id = Some(p.id.clone()); created.push(p); }
            Err(e) => { rollback(&created); return Err(e); }
        }
    }
    let card_domains: BTreeMap<String, String> = created.iter().map(|p| (p.id.clone(), p.domain.clone())).collect();
    let todo_domain = todo_domain.filter(|d| *d != domain);
    let mut g = TaskGroup {
        id: gid, domain, goal, session_id, todo_id, children, review_id, status: "pending".into(),
        created_by: input.created_by, created_at: now.clone(), updated_at: now, card_domains, todo_domain,
        inferred_domain: plan.iter().any(|(_, r)| r.is_some()), ..Default::default()
    };
    if let Err(e) = save(root, &mut g) { rollback(&created); return Err(e); }
    events::log(root, &format!("Task group drafted (domain={}, group_id={}, children={}, review={})", g.domain, g.id, g.children.len(), g.review_id.is_some()));
    Ok((g, created))
}

/// Task text of the review card (the group goal is the model's own brief, like a card's task).
fn review_task(loc: i18n::Locale, goal: &str) -> String { prompts::tr(loc, "group.review.task", &[("goal", goal)]) }

// ---------------------------------------------------------------------------
// View / API
// ---------------------------------------------------------------------------

/// `{group, children: [cards], review: card | null}` (pruned cards are left out).
pub fn view(root: &Path, g: &TaskGroup) -> Value {
    let card = |id: &str| g.read_card(root, id);
    let children: Vec<ActionProposal> = g.children.iter().filter_map(|id| card(id)).collect();
    json!({"group": g, "children": children, "review": g.review_id.as_deref().and_then(card)})
}

/// The group of `gid` in any domain, cross-domain store included (chat hydration only knows the id).
pub fn view_any(root: &Path, gid: &str) -> Option<Value> { any_group(root, gid).map(|g| view(root, &g)) }
fn any_group(root: &Path, gid: &str) -> Option<TaskGroup> { store_domains(root).ok()?.iter().find_map(|d| read(root, d, gid)) }
/// Every group store domain: the registered domains, then [`MULTI`].
fn store_domains(root: &Path) -> Result<Vec<String>> {
    Ok(Todos::new(root).registry()?.domains.into_iter().map(|d| d.id).chain([MULTI.to_string()]).collect())
}

/// A domain query / body value: a registered domain, or `all` ([`MULTI`]: cross-domain groups, or every group).
fn resolve_domain(root: &Path, raw: &str) -> Result<std::result::Result<String, Http>> {
    let raw = raw.trim();
    if raw.is_empty() { return Ok(Err(crate::api::error(400, "缺少 domain"))); }
    if raw == MULTI { return Ok(Ok(MULTI.into())); }
    Ok(Todos::new(root).lookup(raw)?.ok_or_else(|| crate::api::error(400, format!("unknown domain: {raw}"))))
}
/// Store domain of group `gid` addressed with `domain` (its own store domain, `all`, or the domain of one of its
/// cards); `None` when there is no such group.
fn locate(root: &Path, domain: &str, gid: &str) -> Option<String> {
    if domain == MULTI { return any_group(root, gid).map(|g| g.domain); }
    find(root, domain, gid).map(|g| g.domain)
}
/// `{domain, gid}` of a group POST body: the group's store domain (resolved as in [`locate`]) and its id.
fn group_target(root: &Path, body: &Value) -> Result<std::result::Result<(String, String), Http>> {
    let domain = match resolve_domain(root, &s(&body["domain"]))? { Ok(d) => d, Err(r) => return Ok(Err(r)) };
    let gid = s(&body["gid"]).trim().to_string();
    if !valid_group_id(&gid) { return Ok(Err(crate::api::error(400, "gid 格式无效"))); }
    Ok(locate(root, &domain, &gid).map(|d| (d, gid)).ok_or_else(not_found))
}
fn not_found() -> Http { (404, json!({"ok": false, "code": "not_found", "error": "任务组不存在"})) }

/// `GET /api/task_groups?domain=&gid=`: one group with its cards; without `gid` the domain's latest groups
/// (`domain=all`: every group, cross-domain ones included).
pub fn get_api(root: &Path, domain: &str, gid: &str) -> Result<Http> {
    let domain = match resolve_domain(root, domain)? { Ok(d) => d, Err(r) => return Ok(r) };
    let gid = gid.trim();
    if gid.is_empty() {
        let mut all = if domain == MULTI {
            store_domains(root)?.iter().flat_map(|d| list_domain(root, d)).collect()
        } else {
            let mut own = list_domain(root, &domain);
            own.extend(list_domain(root, MULTI).into_iter().filter(|g| g.holds_domain(&domain)));
            own
        };
        all.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        let groups: Vec<Value> = all.iter().take(MAX_LISTED).map(|g| view(root, g)).collect();
        return Ok((200, json!({"ok": true, "groups": groups})));
    }
    match locate(root, &domain, gid).and_then(|d| read(root, &d, gid)) {
        Some(g) => { let mut v = view(root, &g); v["ok"] = json!(true); Ok((200, v)) }
        None => Ok(not_found()),
    }
}

/// `POST /api/task_groups/approve {domain, gid, confirm, expected_hashes: {card_id: hash}, payloads?: {card_id: edits}}`.
/// Under the group lock every child is approved in order through `approve_session` (its checks, content hash and
/// synchronous start); the review card is only validated and marked approved (it starts after the summary).
/// Every card needs its expected hash. Returns per-card results; any card that did not start ⇒ `partial`.
pub fn approve_api(root: &Path, body: &Value) -> Result<Http> {
    if body["confirm"] != true { return Ok(crate::api::error(400, "必须显式传入 confirm: true 才能批准任务组")); }
    let (domain, gid) = match group_target(root, body)? { Ok(t) => t, Err(r) => return Ok(r) };
    let lock = Lock::acquire(root, &lock_name(&domain, &gid))?;
    let Some(mut g) = read(root, &domain, &gid) else { return Ok(not_found()) };
    if g.status != "pending" {
        return Ok((409, json!({"ok": false, "code": "not_pending", "error": "该任务组已处理，请勿重复提交", "task_group": view(root, &g)})));
    }
    let hashes = &body["expected_hashes"];
    let edits = |id: &str| body["payloads"].get(id).filter(|v| v.is_object()).cloned().unwrap_or_else(|| json!({}));
    let mut results = vec![];
    for id in g.children.clone() {
        let cdom = g.card_domain(&id).to_string();
        let Some(card) = proposals::read_proposal(root, &cdom, &id)? else {
            results.push(ChildResult { id, status: "missing".into(), code: Some("not_found".into()), ..Default::default() });
            continue;
        };
        if card.status != "pending_approval" {
            results.push(ChildResult { id, status: card.status, code: Some("skipped".into()), ..Default::default() });
            continue;
        }
        let hash = s(&hashes[&id]).trim().to_string();
        if hash.is_empty() {
            results.push(ChildResult { id, status: card.status, code: Some("hash_missing".into()), error: Some("缺少该卡片的 expected_hash".into()), ..Default::default() });
            continue;
        }
        let req = json!({"confirm": true, "domain": cdom, "id": id, "expected_hash": hash, "payload": edits(&id)});
        let (code, out) = proposals::approve_session_with(root, &req, true)?;
        let status = s(&out["proposal"]["status"]);
        let status = if status.is_empty() { proposals::read_proposal(root, &cdom, &id)?.map(|p| p.status).unwrap_or_default() } else { status };
        let ok = code == 200 && status == "executed";
        results.push(ChildResult {
            id, ok, status,
            code: (!ok).then(|| Some(s(&out["code"])).filter(|c| !c.is_empty()).unwrap_or_else(|| "start_failed".into())),
            error: (!ok).then(|| s(&out["error"])).filter(|e| !e.is_empty()),
        });
    }
    let mut review_ok = true;
    if let Some(rid) = g.review_id.clone() {
        let rdom = g.card_domain(&rid).to_string();
        let card = proposals::read_proposal(root, &rdom, &rid)?;
        let (state, err) = match card {
            Some(c) if c.status == "pending_approval" => match proposals::stage_group_edits(root, &rdom, &rid, s(&hashes[&rid]).trim(), &edits(&rid))? {
                Ok(_) => ("approved_pending", None),
                Err((_, out)) => ("not_approved", Some(s(&out["error"]))),
            },
            Some(c) => ("skipped", Some(c.status)),
            None => ("skipped", Some("not_found".into())),
        };
        review_ok = state == "approved_pending";
        (g.review_state, g.review_error) = (Some(state.into()), err.filter(|e| !e.is_empty()));
    }
    // Cards the owner dropped before approving the group are a choice, not a failure to start.
    let dropped = |r: &ChildResult| r.code.as_deref() == Some("skipped") && matches!(r.status.as_str(), "rejected" | "expired");
    let all_ok = results.iter().all(|r| r.ok || dropped(r)) && review_ok;
    g.status = if all_ok { "running" } else { "partial" }.into();
    g.approved_at = Some(iso_now());
    g.results = results.clone();
    save(root, &mut g)?;
    drop(lock);
    events::log(root, &format!("Task group approved (domain={domain}, group_id={gid}, started={}/{}, status={})", results.iter().filter(|r| r.ok).count(), results.len(), g.status));
    // Nothing started (or every card already ended) ⇒ settle right away.
    join_group(root, &domain, &gid);
    let g = read(root, &domain, &gid).unwrap_or(g);
    Ok((200, json!({"ok": true, "results": results, "task_group": view(root, &g)})))
}

/// Full-auto approval of a pending group (design §15.2 step 2, called by `auto_mode` after its checks): the review
/// card is validated and staged exactly as with the owner's approval and the group turns `running`; the children are
/// started by the auto queue, one by one. `false` when the group is no longer pending.
pub(crate) fn auto_approve(root: &Path, domain: &str, gid: &str) -> bool {
    let Ok(_lock) = Lock::acquire(root, &lock_name(domain, gid)) else { return false };
    let Some(mut g) = read(root, domain, gid).filter(|g| g.status == "pending") else { return false };
    if let Some(rid) = g.review_id.clone() {
        let rdom = g.card_domain(&rid).to_string();
        let (state, err) = match proposals::read_proposal(root, &rdom, &rid).ok().flatten() {
            Some(c) if c.status == "pending_approval" => {
                let hash = proposals::compute_content_hash(&c.domain, &c.payload);
                match proposals::stage_group_edits(root, &rdom, &rid, &hash, &json!({})) {
                    Ok(Ok(_)) => ("approved_pending", None),
                    Ok(Err((_, out))) => ("not_approved", Some(s(&out["error"]))),
                    Err(e) => ("not_approved", Some(e)),
                }
            }
            Some(c) => ("skipped", Some(c.status)),
            None => ("skipped", Some("not_found".into())),
        };
        (g.review_state, g.review_error) = (Some(state.into()), err.filter(|e| !e.is_empty()));
    }
    (g.status, g.approved_at, g.approved_by) = ("running".into(), Some(iso_now()), Some(proposals::APPROVED_BY_AUTO.into()));
    if save(root, &mut g).is_err() { return false; }
    events::log(root, &format!("Task group approved by full-auto mode (domain={domain}, group_id={gid}, children={})", g.children.len()));
    true
}

/// Records the outcome of an auto-queue start of child `pid` in the group's `results` (best effort: a busy group
/// lock is skipped — the cards themselves carry the state); a child that did not start may complete the group.
pub(crate) fn record_auto_start(root: &Path, card_domain: &str, gid: &str, pid: &str, ok: bool, error: &str) {
    let Some(store_dom) = find(root, card_domain, gid).map(|g| g.domain) else { return };
    if let Some(_lock) = Lock::try_acquire(root, &lock_name(&store_dom, gid)) && let Some(mut g) = read(root, &store_dom, gid) {
        let status = proposals::read_proposal(root, card_domain, pid).ok().flatten().map(|p| p.status).unwrap_or_default();
        g.results.retain(|r| r.id != pid);
        g.results.push(ChildResult {
            id: pid.into(), ok, status, code: (!ok).then(|| "start_failed".into()),
            error: (!ok && !error.is_empty()).then(|| error.to_string()),
        });
        if !ok && g.status == "running" { g.status = "partial".into(); }
        let _ = save(root, &mut g);
    }
    if !ok { check_join(root, card_domain, pid); }
}

/// `POST /api/task_groups/reject {domain, gid, reason?}`: rejects every still-pending card of a pending group with
/// the same reason (lessons are drafted once, from the first card) and cancels the group.
pub fn reject_api(root: &Path, body: &Value) -> Result<Http> {
    let (domain, gid) = match group_target(root, body)? { Ok(t) => t, Err(r) => return Ok(r) };
    let reason = proposals::feedback_text(&body["reason"]);
    let lock = Lock::acquire(root, &lock_name(&domain, &gid))?;
    let Some(mut g) = read(root, &domain, &gid) else { return Ok(not_found()) };
    if g.status != "pending" {
        return Ok((409, json!({"ok": false, "code": "not_pending", "error": "该任务组已批准或已取消，无法整组驳回", "task_group": view(root, &g)})));
    }
    let mut lessons = !reason.is_empty();
    for id in g.children.iter().chain(g.review_id.iter()) {
        let cdom = g.card_domain(id);
        if proposals::read_proposal(root, cdom, id)?.is_some_and(|p| p.status == "pending_approval") {
            let _ = proposals::reject_with(root, &json!({"domain": cdom, "id": id, "reason": reason}), lessons, false)?;
            lessons = false;
        }
    }
    let now = iso_now();
    (g.status, g.rejected_at, g.finished_at) = ("cancelled".into(), Some(now.clone()), Some(now));
    if !reason.is_empty() { g.reject_reason = Some(reason); }
    if g.review_id.is_some() { g.review_state = Some("skipped".into()); }
    save(root, &mut g)?;
    drop(lock);
    events::log(root, &format!("Task group rejected (domain={domain}, group_id={gid})"));
    Ok((200, json!({"ok": true, "task_group": view(root, &g)})))
}

// ---------------------------------------------------------------------------
// Join
// ---------------------------------------------------------------------------

/// A card's state as the join sees it: `terminal` and a short status code for the summary.
#[derive(Debug, Clone, PartialEq)]
pub struct ChildState { pub terminal: bool, pub executed: bool, pub code: &'static str }

fn minutes_since(at: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(at).map(|t| (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_minutes()).unwrap_or(i64::MAX)
}

/// Terminal = delivered (harvested, and its verification — if one runs — ended), failed, rejected, expired, or never
/// started although the group was approved (`approved`). A design-first card waiting for the owner is not.
pub fn child_state(root: &Path, p: &ActionProposal, approved: bool) -> ChildState {
    let st = |terminal, executed, code| ChildState { terminal, executed, code };
    match p.status.as_str() {
        // Still waiting in the full-auto queue (design §15): not started yet, but it will be.
        "pending_approval" if crate::auto_mode::is_queued(p) => st(false, false, "queued"),
        "pending_approval" => st(approved, false, "not_started"),
        "executing" => st(false, false, "running"),
        "failed" => st(true, false, "start_failed"),
        "rejected" => st(true, false, "rejected"),
        "expired" => st(true, false, "expired"),
        "executed" => {
            let Some(r) = p.receipt.as_ref() else { return st(false, true, "running") };
            let Some(harvested) = r.harvested_at.as_deref() else { return st(false, true, "running") };
            if crate::verify::design::blocks_verification(p) { return st(false, true, "design"); }
            match crate::verify::read_record(root, &p.domain, &p.id) {
                Some(rec) if matches!(rec.state.as_str(), "ready" | "blocked" | "escalated" | "error" | "cancelled") => st(true, true, "reviewed"),
                Some(_) => st(false, true, "reviewing"),
                None => {
                    // A failed / cancelled session gets no QA: nothing to wait for.
                    let auto = !r.session_failed() && (crate::auto_mode::forces_review(p) || if r.delivery.is_some() { crate::verify::config::general_enabled_for(root, &p.domain) }
                        else { crate::verify::config::auto_enabled_for_repo(root, &p.domain, &r.repo_path) });
                    if auto && minutes_since(harvested) < BACKSTOP_WAIT_MINUTES { st(false, true, "reviewing") } else { st(true, true, "delivered") }
                }
            }
        }
        _ => st(true, false, "unknown"),
    }
}

/// Join hook for one card (harvest without a pending verification, end of a verification, reject / expire): when
/// the card belongs to a group, settle that group if it is ready. Never blocks: a busy group lock means another
/// process is settling it (the reminders tick retries anyway).
pub fn check_join(root: &Path, domain: &str, pid: &str) {
    let Ok(Some(p)) = proposals::read_proposal(root, domain, pid) else { return };
    if let Some(g) = p.group_id.as_deref().and_then(|gid| find(root, domain, gid)) { join_group(root, &g.domain, &g.id); }
}

/// Settles group `gid` (store domain `domain`) when ready; idempotent under the group lock (the second caller finds
/// `done` and returns).
pub fn join_group(root: &Path, domain: &str, gid: &str) {
    let Some(_lock) = Lock::try_acquire(root, &lock_name(domain, gid)) else { return };
    let Some(mut g) = read(root, domain, gid) else { return };
    let gc = g.clone();
    let card = |id: &str| gc.read_card(root, id);
    match g.status.as_str() {
        // Every card dropped before approval ⇒ nothing left to approve.
        "pending" => {
            let cards: Vec<ActionProposal> = g.children.iter().filter_map(|id| card(id)).collect();
            if !cards.is_empty() && cards.iter().all(|c| matches!(c.status.as_str(), "rejected" | "expired")) {
                cancel(root, &mut g);
            }
        }
        "running" | "partial" | "summarizing" => {
            let cards: Vec<ActionProposal> = g.children.iter().filter_map(|id| card(id)).collect();
            let states: Vec<ChildState> = cards.iter().map(|c| child_state(root, c, true)).collect();
            if states.iter().any(|s| !s.terminal) { return; }
            if !states.iter().any(|s| s.executed) { return cancel(root, &mut g); }
            g.status = "summarizing".into();
            let _ = save(root, &mut g);
            let (summary, by) = summarize(root, &g, &cards, &states);
            (g.summary, g.summary_by, g.status, g.finished_at) = (Some(summary), Some(by.into()), "done".into(), Some(iso_now()));
            let _ = save(root, &mut g);
            events::log(root, &format!("Task group summarized (domain={domain}, group_id={gid}, by={by})"));
            deliver(root, &mut g);
            start_review(root, &mut g, &cards);
            let _ = save(root, &mut g);
        }
        "done" => {
            if !g.delivered.all() { deliver(root, &mut g); }
            if g.review_state.as_deref() == Some("started") && let Some(rc) = g.review_id.as_deref().and_then(card) {
                let st = child_state(root, &rc, true);
                if st.terminal { append_review(root, &mut g, &rc, &st); }
            }
            let _ = save(root, &mut g);
        }
        _ => {}
    }
}

/// No child ever ran: the group is cancelled without a summary; a still-pending review card is rejected.
fn cancel(root: &Path, g: &mut TaskGroup) {
    if let Some(rid) = g.review_id.as_deref()
        && g.read_card(root, rid).is_some_and(|p| p.status == "pending_approval")
    {
        let _ = proposals::reject_with(root, &json!({"domain": g.card_domain(rid), "id": rid}), false, false);
    }
    if g.review_id.is_some() { g.review_state = Some("skipped".into()); }
    (g.status, g.finished_at) = ("cancelled".into(), Some(iso_now()));
    let _ = save(root, g);
    events::log(root, &format!("Task group cancelled: no card ran (domain={}, group_id={})", g.domain, g.id));
}

/// Reminders-tick backstop: settles groups whose join hook was missed (crash, busy lock, a card that expired) and
/// retries deliveries that could not go out (a chat turn held the originating session).
pub fn tick(root: &Path) -> Value {
    let Ok(doms) = store_domains(root) else { return json!({"checked": 0}) };
    let mut checked = 0;
    for d in &doms {
        for g in list_domain(root, d) {
            let open = matches!(g.status.as_str(), "pending" | "running" | "partial" | "summarizing");
            let retry = g.status == "done" && (g.review_state.as_deref() == Some("started")
                || (!g.delivered.all() && g.finished_at.as_deref().is_some_and(|f| minutes_since(f) < 24 * 60)));
            if open || retry { checked += 1; join_group(root, d, &g.id); }
        }
    }
    json!({"checked": checked})
}

// ---------------------------------------------------------------------------
// Summary
// ---------------------------------------------------------------------------

fn status_label(loc: i18n::Locale, p: &ActionProposal, st: &ChildState) -> String {
    let base = match st.code {
        "not_started" | "start_failed" | "rejected" | "expired" | "unknown" => prompts::text(loc, &format!("group.st.{}", st.code)).to_string(),
        _ => match p.receipt.as_ref().and_then(|r| r.session_status.as_deref()) {
            Some("failed") => prompts::text(loc, "group.st.failed").into(),
            Some("cancelled") => prompts::text(loc, "group.st.cancelled").into(),
            _ => prompts::text(loc, "group.st.completed").into(),
        },
    };
    match p.receipt.as_ref().and_then(|r| r.verification_verdict.as_deref().or(r.verification_state.as_deref())) {
        Some(v) if st.code == "reviewed" => prompts::tr(loc, "group.st.with_review", &[("status", &base), ("verdict", v)]),
        _ => base,
    }
}
/// A child counts as failed in the summary when it never ran or its session failed / was cancelled.
fn is_failure(p: &ActionProposal, st: &ChildState) -> bool {
    !st.executed || p.receipt.as_ref().and_then(|r| r.session_status.as_deref()).is_some_and(|s| matches!(s, "failed" | "cancelled"))
}
/// `DELIVERY.md` (session directory) or the session's final message, redacted.
fn result_text(p: &ActionProposal) -> Option<String> {
    let r = p.receipt.as_ref()?;
    r.session_dir.as_deref().and_then(|d| task_session::read_delivery_md(Path::new(d)))
        .or_else(|| r.result_summary.clone()).map(|t| providers::redact_secrets(&t)).filter(|t| !t.trim().is_empty())
}
fn why_not(p: &ActionProposal) -> Option<String> {
    p.reject_reason.clone().or_else(|| p.last_error.clone()).filter(|t| !t.trim().is_empty())
}

/// The untrusted lines of the summary call: goal, then per child its title, status, failure reason and an excerpt
/// of its delivery (every value through `untrusted::line`).
fn summary_lines(loc: i18n::Locale, g: &TaskGroup, cards: &[ActionProposal], states: &[ChildState]) -> Vec<String> {
    let l = |key: &str, v: &str, cap: usize| format!("{}{}", prompts::text(loc, key), untrusted::line(v, cap));
    let mut lines = vec![l("group.l.goal", &g.goal, GOAL_MAX_CHARS)];
    for (i, (p, st)) in cards.iter().zip(states).enumerate() {
        lines.push(prompts::tr(loc, "group.l.child", &[("n", &(i + 1).to_string()), ("title", &untrusted::line(&p.payload.title, 160))]));
        lines.push(l("group.l.status", &status_label(loc, p, st), 80));
        if let Some(why) = why_not(p).filter(|_| is_failure(p, st)) { lines.push(l("group.l.reason", &why, 300)); }
        if let Some(t) = result_text(p) { lines.push(l("group.l.result", &t, EXCERPT_CHARS)); }
    }
    lines
}

pub(crate) fn summary_user_prompt(loc: i18n::Locale, g: &TaskGroup, cards: &[ActionProposal], states: &[ChildState]) -> String {
    prompts::tr(loc, "group.user", &[("block", &untrusted::block(prompts::text(loc, "group.untrusted_notice"), &summary_lines(loc, g, cards, states)))])
}

/// One Fast Brain call (`task_group_summary`); the deterministic concatenation when it is off, fails or is empty.
fn summarize(root: &Path, g: &TaskGroup, cards: &[ActionProposal], states: &[ChildState]) -> (String, &'static str) {
    let loc = crate::runtime::locale(root);
    let cfg = crate::brain::load(root, &util::read_json(&root.join("config/events.json"))).ok().map(|(_, c)| c)
        .filter(|c| c.fast_brain.enabled && fast::has_api_key(root, &c.fast_brain));
    if let Some(cfg) = cfg {
        let system = prompts::render("task_group_summary", loc, &[]);
        match fast::complete_chat(root, &cfg.fast_brain, &system, &[fast::ChatTurnMessage::user(summary_user_prompt(loc, g, cards, states))], &[]) {
            Ok(resp) => {
                crate::usage::record(root, crate::usage::UsageRow {
                    kind: "task_group_summary", domain: &g.domain, session: None, event_id: None, engine: "fast_brain",
                    provider: &cfg.fast_brain.provider, model: &resp.model, ok: true, duration_seconds: None, usage: &resp.usage,
                });
                let text = clip(providers::redact_secrets(&resp.text).trim(), SUMMARY_MAX_CHARS);
                if !text.is_empty() { return (text, "fast_brain"); }
            }
            Err(e) => events::log(root, &format!("Task group summary: Fast Brain failed, using the fallback (group_id={}): {}", g.id, events::redact(&e, 160))),
        }
    }
    (fallback_summary(root, g, cards, states), "fallback")
}

/// Deterministic summary: note, per-child bullets with a short excerpt, failures, next step.
pub(crate) fn fallback_summary(root: &Path, g: &TaskGroup, cards: &[ActionProposal], states: &[ChildState]) -> String {
    let loc = crate::runtime::locale(root);
    let t = |k: &str, a: &[(&str, &str)]| i18n::t(root, k, a);
    let mut out = t("group.fb.head", &[("goal", &untrusted::line(&g.goal, GOAL_MAX_CHARS))]);
    out.push_str(&t("group.fb.children", &[]));
    for (i, (p, st)) in cards.iter().zip(states).enumerate() {
        let excerpt = result_text(p).map(|x| untrusted::line(&x, FALLBACK_EXCERPT_CHARS)).unwrap_or_else(|| t("group.fb.no_result", &[]));
        out.push_str(&format!("{}. **{}** · {}\n   {excerpt}\n", i + 1, untrusted::line(&p.payload.title, 120), status_label(loc, p, st)));
    }
    let failed: Vec<String> = cards.iter().zip(states).filter(|(p, st)| is_failure(p, st)).map(|(p, st)| {
        let why = why_not(p).map(|w| format!(" — {}", untrusted::line(&w, 200))).unwrap_or_default();
        format!("- {} · {}{why}\n", untrusted::line(&p.payload.title, 120), status_label(loc, p, st))
    }).collect();
    if !failed.is_empty() { out.push_str(&t("group.fb.failures", &[])); for f in failed { out.push_str(&f); } }
    out.push_str(&t("group.fb.next", &[]));
    providers::redact_secrets(&out)
}

// ---------------------------------------------------------------------------
// Delivery and review
// ---------------------------------------------------------------------------

fn done_title(root: &Path, g: &TaskGroup) -> String { i18n::t(root, "group.done.title", &[("goal", &clip(&util::clean(&g.goal), 60))]) }

/// Originating chat session first, then the main session (both `task_group_done`, `ref_id` = gid, deduplicated),
/// Feishu (`session_finished` push switch and the bot's domain gate), desktop notification and the linked todo.
fn deliver(root: &Path, g: &mut TaskGroup) {
    let Some(summary) = g.summary.clone() else { return };
    let title = done_title(root, g);
    let input = chat::MainEventInput {
        kind: EVENT_KIND.into(), domain: g.single_domain().map(str::to_string), ref_id: Some(g.id.clone()), title: title.clone(),
        body: clip(&summary, EVENT_BODY_CHARS), proposal_ids: vec![],
    };
    if !g.delivered.session {
        g.delivered.session = match g.session_id.as_deref().filter(|s| *s != chat::MAIN_SESSION_ID) {
            Some(sid) => chat::append_session_event(root, sid, input.clone()).unwrap_or(false),
            None => true,
        };
    }
    if !g.delivered.main { g.delivered.main = chat::append_main_event(root, input).is_ok(); }
    if !g.delivered.feishu {
        g.delivered.feishu = true;
        crate::bot::push_task_group_done(root, g, &summary);
        if !cfg!(test) { events::notify(root, &clip(&util::clean(&summary), 120), &title, g.single_domain().unwrap_or("")); }
    }
    if !g.delivered.todo {
        g.delivered.todo = match g.todo_id.as_deref() {
            Some(tid) => crate::artifacts::attach(root, g.todo_domain(), tid, "summary", &title, &summary, "task-group").is_ok()
                || Todos::new(root).get(g.todo_domain(), tid).ok().flatten().is_none(),
            None => true,
        };
    }
}

/// Starts the review card approved with the group: every stored deliverable of the executed children (in child
/// order, within the input caps) becomes a `group_deliverable` input, and the summary plus each child's delivery
/// note join the card's untrusted background.
fn start_review(root: &Path, g: &mut TaskGroup, cards: &[ActionProposal]) {
    if g.review_state.as_deref() != Some("approved_pending") { return; }
    let Some(rid) = g.review_id.clone() else { return };
    let Some(card) = g.read_card(root, &rid).filter(|c| c.status == "pending_approval") else {
        g.review_state = Some("skipped".into());
        return;
    };
    let loc = crate::runtime::locale(root);
    let cap = task_session::limits(root).input_bytes();
    let mut inputs: Vec<InputRef> = card.payload.inputs.clone();
    let mut total: u64 = inputs.iter().map(|i| i.size).sum();
    let mut skipped = 0usize;
    for c in cards.iter().filter(|c| c.status == "executed") {
        for f in c.receipt.as_ref().and_then(|r| r.delivery.as_ref()).map(|d| d.files.as_slice()).unwrap_or_default().iter().filter(|f| f.stored) {
            if inputs.len() >= task_session::MAX_INPUTS || total + f.size > cap { skipped += 1; continue; }
            total += f.size;
            inputs.push(InputRef::group_deliverable(&g.id, &c.id, f.index));
        }
    }
    let mut background = vec![prompts::tr(loc, "group.review.bg.summary", &[("text", g.summary.as_deref().unwrap_or(""))])];
    for (i, c) in cards.iter().enumerate() {
        if let Some(t) = result_text(c) {
            background.push(prompts::tr(loc, "group.review.bg.child", &[("n", &(i + 1).to_string()), ("title", &untrusted::line(&c.payload.title, 120)), ("text", &clip(&t, EXCERPT_CHARS))]));
        }
    }
    if skipped > 0 { background.push(prompts::tr(loc, "group.review.bg.skipped", &[("n", &skipped.to_string())])); }
    let prompt = task_session::session_body(loc, &review_task(loc, &g.goal), &background);
    let body = json!({"confirm": true, "domain": card.domain, "id": rid, "expected_hash": card.content_hash, "payload": {"inputs": inputs, "prompt": prompt}});
    let by = if g.approved_by.as_deref() == Some(proposals::APPROVED_BY_AUTO) { proposals::APPROVED_BY_AUTO } else { proposals::APPROVED_BY_OWNER };
    match proposals::approve_session_by(root, &body, true, by) {
        Ok((200, _)) => { g.review_state = Some("started".into()); g.review_error = None; }
        Ok((_, out)) => { g.review_state = Some("start_failed".into()); g.review_error = Some(events::redact(&s(&out["error"]), 300)); }
        Err(e) => { g.review_state = Some("start_failed".into()); g.review_error = Some(events::redact(&e, 300)); }
    }
    events::log(root, &format!("Task group review card {} (domain={}, group_id={}, inputs={})", g.review_state.as_deref().unwrap_or("-"), g.domain, g.id, inputs.len()));
}

/// The finished review card's status and delivery are appended to the group summary (and the todo artifact).
fn append_review(root: &Path, g: &mut TaskGroup, rc: &ActionProposal, st: &ChildState) {
    let loc = crate::runtime::locale(root);
    let text = result_text(rc).map(|t| clip(&t, EXCERPT_CHARS)).unwrap_or_else(|| i18n::t(root, "group.fb.no_result", &[]));
    let section = i18n::t(root, "group.review.section", &[("status", &status_label(loc, rc, st)), ("text", &untrusted::text(&text))]);
    let summary = format!("{}{section}", g.summary.clone().unwrap_or_default().trim_end());
    g.summary = Some(clip(&providers::redact_secrets(&summary), SUMMARY_MAX_CHARS + EXCERPT_CHARS + 200));
    g.review_state = Some("finished".into());
    if let (Some(tid), Some(s)) = (g.todo_id.as_deref(), g.summary.as_deref()) {
        let _ = crate::artifacts::attach(root, g.todo_domain(), tid, "summary", &done_title(root, g), s, "task-group");
    }
    events::log(root, &format!("Task group review appended (domain={}, group_id={})", g.domain, g.id));
}

#[cfg(test)]
mod tests;
