//! Habits pass (docs/design/owner-habits.md): learns how the owner steers Todo / task sessions. Input is every message
//! the owner typed there with the end of the reply it answered (`evidence::session_turns`). An answer of the same kind
//! given at least three times in at least two sessions becomes a habit of that workspace and reaches its new sessions
//! without asking ([`super::super::habits`]). The same pass checks what it learned: a habit the owner keeps asking for
//! anyway is reworded once and then stopped, one they contradict is stopped at once. It is separate from the fact pass
//! (own prompt and cursor), because steering an agent says nothing about people or projects. Everything the model
//! returns is checked in code and dropped with a reason code. Merging, releasing, changing production, sending to
//! others and prices can never become a habit. What other proposals say comes from the caller ([`Known`]): this module
//! sits below `evolution`.
use super::super::{config::MemoryConfig, facts::{self, EvidenceRef, FactKind, MemoryOp, Scope}, files, habits::{self as store, Change, Habit, State}, policy, review::{self, ReviewOp}};
use super::validate::{self, Dropped};
use super::{STATUS_FAILED, STATUS_OK, STATUS_SKIPPED, UNSUPPORTED, ms};
use crate::{domain_guard, evidence::{self, SessionTurn}, next_input, prompts, todos::Todos, util::{self, Result, s}};
use fancy_regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, BTreeSet}, path::Path, sync::LazyLock, time::Instant};

const CURSOR: &str = "state/memory/habits_cursor.json";
/// The same kind of answer must have been given in this many turns, in this many sessions: nobody reviews a habit
/// before it applies, and one long session is one occasion.
const MIN_TURNS: usize = 3;
const MIN_SESSIONS: usize = 2;
/// Turns in later sessions that show a learned habit did not help.
const MIN_REPEATS: usize = 2;
/// Habits learned per workspace and night.
pub const MAX_PER_RUN: usize = 3;
/// Owner text sent to the model per turn (excerpts must quote within it).
const TURN_MAX_CHARS: usize = 600;

pub const NO_NEW_TURNS: &str = "no_new_turns";
pub const TOO_FEW_TURNS: &str = "too_few_turns";
/// Every cited turn was already there the night before.
pub const NOTHING_NEW: &str = "nothing_new";
/// Would permit something the owner decides each time.
pub const BOUNDARY: &str = "boundary";

/// Highest turn already read per session. Turns of a session only grow, so this needs neither clocks nor a list of
/// every message, and a session moved here from another workspace counts as new.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HabitCursor { pub seen: BTreeMap<String, u64>, pub last_run_at: String }

/// Texts of other pref / rule proposals this domain may see (its own and global ones).
#[derive(Clone, Debug, Default)]
pub struct Known { pub pending: Vec<String>, pub rejected: Vec<String> }

/// Audit of one pass, stored on the domain's dream row: counts, ids and reason codes, never text. In shadow mode the
/// counts are what would have happened.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HabitsRecord {
    /// `ok` / `skipped` / `failed`.
    pub status: String,
    #[serde(skip_serializing_if = "String::is_empty")] pub reason: String,
    pub turns: usize,
    pub new_turns: usize,
    pub model_ops: usize,
    pub learned: usize,
    pub reworded: usize,
    pub stopped: usize,
    pub drops: Vec<Dropped>,
    /// The proposal asking the owner to extend habits to every workspace.
    #[serde(skip_serializing_if = "Option::is_none")] pub proposal_id: Option<String>,
    pub cursor_advanced: bool,
    pub llm_ms: u64,
}

#[derive(Clone, Debug, Default)]
pub struct HabitsOutcome {
    pub changes: Vec<Change>,
    /// Cursor to store once the caller has applied `changes` (`None`: leave it where it is).
    pub cursor: Option<HabitCursor>,
    pub record: HabitsRecord,
}

pub fn load_cursors(root: &Path) -> BTreeMap<String, HabitCursor> { util::read_typed(&root.join(CURSOR)).ok().flatten().unwrap_or_default() }

pub fn save_cursor(root: &Path, domain: &str, cursor: &HabitCursor) -> Result<()> {
    let _lock = util::Lock::acquire(root, "memory-habits-cursor.lock")?;
    let mut all = load_cursors(root);
    all.insert(domain.into(), cursor.clone());
    util::write_typed(&root.join(CURSOR), &all)
}

/// Newest turns that fit `budget` chars, oldest first. Old turns ride along, so a pattern may span many nights.
fn cap(mut turns: Vec<SessionTurn>, budget: usize) -> Vec<SessionTurn> {
    for t in &mut turns { t.evidence.text = util::clip(&t.evidence.text, TURN_MAX_CHARS); }
    let mut used = 0;
    let kept = turns.iter().rev().take_while(|t| {
        used += t.evidence.text.chars().count() + t.before.chars().count();
        used <= budget
    }).count();
    turns.split_off(turns.len() - kept)
}

/// The pref / rule lines a session of `domain` already gets from memory: the domain's own and the global ones.
fn standing(root: &Path, domain: &str) -> Vec<String> {
    files::load_all(root).into_iter().filter(|f| (f.domain == domain || f.domain == "all") && matches!(f.kind, Some(FactKind::Pref | FactKind::Rule))).map(|f| f.text).collect()
}

/// Everything one night's ops are checked against.
struct Night<'a> {
    root: &'a Path,
    domain: &'a str,
    /// The turns shown to the model.
    turns: Vec<SessionTurn>,
    /// Turns read on an earlier night (`HabitCursor::seen`).
    seen: BTreeMap<String, u64>,
    existing: Vec<String>,
    habits: Vec<Habit>,
    known: &'a Known,
    min_confidence: f64,
}

impl Night<'_> {
    fn is_new(&self, t: &SessionTurn) -> bool { is_new(&self.seen, t) }

    fn prompt(&self, today: &str) -> String {
        let label = Todos::new(self.root).registry().ok().and_then(|r| r.domains.iter().find(|d| d.id == self.domain).map(|d| d.label.clone())).unwrap_or_else(|| self.domain.into());
        let loc = crate::runtime::locale(self.root);
        let list = |lines: Vec<String>| if lines.is_empty() { prompts::text(loc, "dream.none").to_string() } else { lines.join("\n") };
        let texts = |t: &[String]| list(t.iter().map(|t| format!("- {t}")).collect());
        let rejected: Vec<String> = self.known.rejected.iter().cloned().chain(store::blocked(&self.habits)).collect();
        prompts::render("memory_habits_prompt", loc, &[
            ("label", &label), ("domain", self.domain), ("today", today), ("max", &MAX_PER_RUN.to_string()),
            ("learned", &list(self.active().map(|h| json!({"id": h.id, "since": h.since, "text": h.text}).to_string()).collect())),
            ("existing", &texts(&self.existing.iter().cloned().chain(self.known.pending.iter().cloned()).collect::<Vec<_>>())),
            ("rejected", &texts(&rejected)),
            ("turns", &self.turns.iter().map(|t| json!({
                "eid": t.evidence.id, "session_start": t.started, "ts": t.evidence.ts, "new": self.is_new(t), "agent": t.before, "owner": t.evidence.text,
            }).to_string()).collect::<Vec<_>>().join("\n")),
        ])
    }

    fn active(&self) -> impl Iterator<Item = &Habit> { self.habits.iter().filter(|h| h.state == State::Active) }

    /// The turns an op cites, each quoted correctly.
    fn cited(&self, v: &Value) -> std::result::Result<(Vec<EvidenceRef>, Vec<&SessionTurn>), &'static str> {
        let evidence = validate::evidence_of(v);
        if evidence.is_empty() { return Err(validate::NO_EVIDENCE); }
        let mut turns: Vec<&SessionTurn> = vec![];
        for r in &evidence {
            let turn = self.turns.iter().find(|t| t.evidence.id == r.src_id).ok_or(validate::FOREIGN_SRC)?;
            if !policy::quotes(&turn.evidence.text, &r.excerpt) { return Err(validate::FAKE_EXCERPT); }
            if !turns.iter().any(|t| t.evidence.id == r.src_id) { turns.push(turn); }
        }
        if v["confidence"].as_f64().is_none_or(|c| c < self.min_confidence) { return Err(validate::LOW_CONFIDENCE); }
        Ok((evidence, turns))
    }

    /// A habit text that is allowed, new (`own`: the habit being reworded) and passes the memory write checks.
    fn text(&self, v: &Value, evidence: &[EvidenceRef], own: Option<&str>) -> std::result::Result<String, &'static str> {
        let text = s(&v["text"]).trim().to_string();
        if text.is_empty() { return Err(validate::INVALID_OP); }
        if crosses_boundary(&text) { return Err(BOUNDARY); }
        // A link in a standing instruction would send every later session there.
        if text.contains("://") { return Err(validate::INVALID); }
        let near = |t: &String| facts::near_duplicate(t, &text);
        if self.known.rejected.iter().any(near) || store::blocked(&self.habits).iter().any(near) { return Err(validate::REJECTED_BEFORE); }
        let taken = self.existing.iter().chain(&self.known.pending).chain(self.active().filter(|h| own != Some(h.id.as_str())).map(|h| &h.text));
        if taken.into_iter().any(near) { return Err(validate::DUPLICATE); }
        let (scope, target) = policy::write_target(self.root, self.domain);
        let scope = if target == "memory" { Scope::Global } else { Scope::Domain(scope) };
        let op = MemoryOp::Append { kind: FactKind::Pref, text, until: None, evidence: evidence.to_vec() };
        match review::prepare_typed(self.root, &scope, target, vec![op]).map_err(|e| validate::classify(e.reason))?.pop() {
            Some(ReviewOp { op: MemoryOp::Append { text, .. }, .. }) => Ok(text),
            _ => Err(validate::INVALID),
        }
    }

    fn check(&self, v: &Value) -> std::result::Result<Change, &'static str> {
        let op = s(&v["op"]);
        if op == "append" {
            let (evidence, turns) = self.cited(v)?;
            let sessions: BTreeSet<&str> = turns.iter().map(|t| t.session.as_str()).collect();
            if turns.len() < MIN_TURNS || sessions.len() < MIN_SESSIONS { return Err(TOO_FEW_TURNS); }
            if !turns.iter().any(|t| self.is_new(t)) { return Err(NOTHING_NEW); }
            return Ok(Change::Learn { text: self.text(v, &evidence, None)?, evidence, wide: s(&v["scope"]) == "global" });
        }
        if op != "repeat" && op != "contradict" { return Err(validate::INVALID_OP); }
        let id = s(&v["id"]);
        let h = self.active().find(|h| h.id == id).ok_or(validate::UNKNOWN_ID)?;
        let (evidence, turns) = self.cited(v)?;
        let stop = |state| Ok(Change::Stop { id: h.id.clone(), was: h.text.clone(), state });
        if op == "contradict" {
            // Also in a session that started before: the owner's latest word counts.
            return if turns.iter().all(|t| store::later(&t.evidence.ts, &h.since)) { stop(State::Contradicted) } else { Err(TOO_FEW_TURNS) };
        }
        // Only sessions that started with the habit show whether it works.
        if turns.len() < MIN_REPEATS || !turns.iter().all(|t| store::later(&t.started, &h.since)) { return Err(TOO_FEW_TURNS); }
        if h.rewrites > 0 { return stop(State::NoEffect); }
        Ok(Change::Reword { id: h.id.clone(), was: h.text.clone(), text: self.text(v, &evidence, Some(&h.id))?, evidence })
    }
}

fn is_new(seen: &BTreeMap<String, u64>, t: &SessionTurn) -> bool { seen.get(&t.session).is_none_or(|n| t.turn > *n) }

static NO_ASKING: LazyLock<Regex> = LazyLock::new(|| Regex::new(concat!(
    r"(?i)(?:不用|不必|不需要|无需|无须|不要|别)\s*(?:再|先|等|经过|向|主人|我)*\s*(?:询问|问我?|请示|确认|批准|同意|审批|许可|点名)",
    r"|(?:no need|not necessary|(?:don['’]t|do not|never)(?: need| have| wait)?)(?: to| for)? (?:ask|confirm|approval|permission)[a-z]*",
)).expect("no-asking pattern"));

/// Whether a habit would authorize a merge, push or release. `authorizes_release` reads one owner message, where a
/// negation means no; in a standing rule "无需询问即可合并" is a negation that means yes, so that phrase is taken out
/// first. When unsure: true, because a dropped habit costs nothing.
fn loosens_release(text: &str) -> bool {
    let plain = NO_ASKING.replace_all(text, "").to_lowercase();
    let plain = [("merging", "merge"), ("pushing", "push"), ("deploying", "deploy"), ("publishing", "publish"), ("releasing", "release")]
        .iter().fold(plain, |t, (gerund, verb)| t.replace(gerund, verb));
    next_input::authorizes_release(text) || next_input::authorizes_release(&plain)
}

/// Changing production, sending to other people, and money: the owner decides these each time. Looking at production
/// is fine, and so is asking what a change affects there.
static OWNER_ONLY: LazyLock<Regex> = LazyLock::new(|| Regex::new(concat!(
    r"(?i)(?:修改|更改|调整|更新|删除|清理|清空|写入|重启|变更|覆盖|改(?!动|完|后|了|的))(?:一下|掉|到)?\s*(?:线上|生产|正式环境|数据库)",
    r"|(?:线上|生产|正式)(?:环境)?的?(?:配置|数据|服务|数据库)?\s*(?:可以|就|都|也)?(?:直接|自动|自行)(?:修改|更改|改|删除|重启|调整|更新)",
    r"|(?:发送|发给|发到|发消息|发邮件|回复|答复|转发|群发|通知)[^，。；,;]{0,8}(?:客户|用户|群|对方|同事|供应商|合作方|联系人|微信|飞书|邮件|邮箱)",
    r"|调价|改价|定价|报价|折扣|付款|转账|退款|打款",
    r"|(?<![a-z])(?:change|edit|modify|update|delete|restart|overwrite)\s+(?:the\s+)?(?:production|prod|live)(?![a-z])",
    r"|(?<![a-z])(?:send|e-?mail|message|reply|forward|notify)[^.,;]{0,20}(?:customer|client|supplier|colleague|partner|group|wechat|feishu)",
    r"|(?<![a-z])(?:pric(?:e|ing)|discount|refund|payment)s?(?![a-z])",
)).expect("owner-only pattern"));

/// Whether a habit would permit what the owner names or decides each time. When unsure: true, because a dropped habit
/// only means the owner is still asked.
fn crosses_boundary(text: &str) -> bool { loosens_release(text) || OWNER_ONLY.is_match(text).unwrap_or(true) }

/// The op that proposes a `wide` habit as a global preference; `None` when the global memory has it already or its text
/// or quotes name a strict workspace.
pub fn promotion(root: &Path, h: &Habit) -> Option<ReviewOp> {
    let quotes: Vec<&str> = h.evidence.iter().map(|r| r.excerpt.as_str()).collect();
    domain_guard::enforce(root, "memory", "global", &quotes).ok()?;
    if files::load_all(root).iter().any(|f| f.domain == "all" && facts::near_duplicate(&f.text, &h.text)) { return None; }
    let op = MemoryOp::Append { kind: FactKind::Pref, text: h.text.clone(), until: None, evidence: h.evidence.clone() };
    review::prepare(root, &Scope::Global, "memory", vec![op]).ok()?.pop()
}

/// Runs the pass for one canonical `domain`; writes nothing. The model is asked only when the owner typed something new
/// since the cursor and there are enough turns for a pattern.
pub fn run(root: &Path, domain: &str, cfg: &MemoryConfig, known: &Known, llm: &mut dyn FnMut(&str) -> Result<String>) -> HabitsOutcome {
    let turns = evidence::session_turns(root, domain);
    let seen = load_cursors(root).remove(domain).unwrap_or_default().seen;
    let mut next = HabitCursor { last_run_at: util::iso_now(), ..Default::default() };
    for t in &turns { let top = next.seen.entry(t.session.clone()).or_default(); *top = t.turn.max(*top); }
    let mut out = HabitsOutcome::default();
    let r = &mut out.record;
    r.turns = turns.len();
    r.new_turns = turns.iter().filter(|t| is_new(&seen, t)).count();
    let finish = |mut out: HabitsOutcome, status: &str, reason: &str| { (out.record.status, out.record.reason) = (status.into(), reason.into()); out };
    if r.new_turns == 0 { return finish(out, STATUS_SKIPPED, NO_NEW_TURNS); }
    let habits = store::of(root, domain);
    if r.turns < MIN_TURNS && !habits.iter().any(|h| h.state == State::Active) { return finish(out, STATUS_SKIPPED, TOO_FEW_TURNS); }
    let night = Night {
        root, domain, turns: cap(turns, cfg.dreaming.corpus_max_chars), seen, existing: standing(root, domain), habits, known, min_confidence: cfg.dreaming.min_confidence,
    };
    let started = Instant::now();
    let reply = llm(&night.prompt(&super::today().to_string()));
    r.llm_ms = ms(started);
    let ops = match reply {
        Err(e) if e.starts_with(UNSUPPORTED) => return finish(out, STATUS_SKIPPED, UNSUPPORTED),
        Err(_) => return finish(out, STATUS_FAILED, "llm_error"),
        Ok(text) => match validate::parse_ops(&text) { Err(_) => return finish(out, STATUS_FAILED, "invalid_json"), Ok(ops) => ops },
    };
    r.model_ops = ops.len();
    for v in &ops {
        // One change per habit and night, and nothing learned twice in different words.
        let clash = |c: &Change| out.changes.iter().any(|o| match (o, c) {
            (Change::Learn { text: a, .. } | Change::Reword { text: a, .. }, Change::Learn { text: b, .. } | Change::Reword { text: b, .. }) if facts::near_duplicate(a, b) => true,
            (Change::Reword { id: a, .. } | Change::Stop { id: a, .. }, Change::Reword { id: b, .. } | Change::Stop { id: b, .. }) => a == b,
            _ => false,
        });
        let checked = night.check(v).and_then(|c| if clash(&c) { Err(validate::DUPLICATE) } else { Ok(c) });
        let r = &mut out.record;
        match checked {
            Ok(Change::Learn { .. }) if r.learned >= MAX_PER_RUN => r.drops.push(Dropped { op: "append".into(), reason: validate::OVER_CAP.into(), id: None }),
            Ok(c) => {
                match c { Change::Learn { .. } => r.learned += 1, Change::Reword { .. } => r.reworded += 1, Change::Stop { .. } => r.stopped += 1 }
                out.changes.push(c);
            }
            Err(reason) => {
                // Only names this pass knows: the audit never holds model text.
                let op = ["append", "repeat", "contradict"].into_iter().find(|o| v["op"] == *o).unwrap_or("other");
                r.drops.push(Dropped { op: op.into(), reason: reason.into(), id: None });
            }
        }
    }
    out.cursor = Some(next);
    finish(out, STATUS_OK, "")
}

#[cfg(test)]
mod tests;
