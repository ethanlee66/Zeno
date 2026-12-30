//! Offline replay evaluation of memory (§9, M6). Pure building blocks; the caller resolves raw inputs and runs the
//! model (this module never imports brain / evolution):
//! - `outcomes` + `build_fixture`: past single-domain triage batches with a clear owner outcome (decisions approved /
//!   rejected / later; todos created / completed / `status:rejected`), reconstructed as per-domain time windows around
//!   the outcome messages. Message text is redacted and clipped; a sample never mixes domains. Fixtures are frozen in
//!   `state/memory/eval/fixtures-<date>.json` (local only, decision #17).
//! - `memory_sandbox`: a scratch copy of the memory files with pending dream / checkup ops applied (`review::apply`),
//!   for the `dreamed` variant; the real files are never written.
//! - `score` / `build_report`: per-sample and per-variant metrics (re-proposed rejected items, recall of approved items,
//!   triage-section adds, invalid JSON, memory block size) with deltas against the `none` variant.
//! - `online_metrics`: weekly no-LLM metrics from proposals (given), the dream audit, decisions and todos.
//!
//! Reports and online metrics hold ids, counts and rates only — never message or fact text.
use super::{config, dream, files, retrieve, review::{self, Outcome, ReviewOp}};
use crate::{
    base::{config::Domains, util::{self, Result}},
    data::{evidence::{Direction, Evidence, MessageHints, Source}, todos::{self, Todo, Todos}},
};
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, NaiveDateTime, TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::{BTreeMap, BTreeSet, HashMap}, path::Path};

const EVAL_DIR: &str = "state/memory/eval";
const DECISIONS: &str = "state/decisions.json";
pub const FIXTURE_VERSION: u32 = 1;
pub const REPORT_VERSION: u32 = 1;
/// Samples a fixture holds and a run may use.
pub const MAX_SAMPLES: usize = 50;
pub const DEFAULT_SAMPLES: usize = 10;
/// Raw days scanned for messages and outcomes when a fixture is built.
pub const LOOKBACK_DAYS: i64 = 30;
const TEXT_MAX_CHARS: usize = 600;
const CHAT_MAX_CHARS: usize = 18;
const SENDER_MAX_CHARS: usize = 10;
const SAMPLE_MAX_MSGS: usize = 40;
const SAMPLE_MAX_ANCHORS: usize = 8;
/// Window around outcome messages: a triage batch sees the backlog before a message and its follow-ups shortly after.
const BEFORE_SECS: i64 = 90 * 60;
const AFTER_SECS: i64 = 30 * 60;
const ONLINE_WEEKS: usize = 8;

// ---------------------------------------------------------------------------------------------------------------
// Fixtures

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict { Approved, Rejected, Later }

impl Verdict {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() { "approved" => Some(Self::Approved), "rejected" => Some(Self::Rejected), "later" => Some(Self::Later), _ => None }
    }
}

/// Where an outcome comes from: `explicit` = an owner decision in `state/decisions.json` or a todo the owner marked
/// `status:rejected`; `implicit` = a todo created / completed by triage without any owner decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutcomeSource { Explicit, Implicit }

/// A message's known outcome (canonical domain).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutcomeRow { pub id: String, pub domain: String, pub verdict: Verdict, pub source: OutcomeSource }

/// One replayed message: what the triage prompt shows (redacted text ≤ 600 chars).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FixtureMsg {
    pub eid: String,
    /// `out` (owner) / `in`.
    pub dir: String,
    pub ts: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "String::is_empty")] pub chat: String,
    #[serde(default, skip_serializing_if = "String::is_empty")] pub sender: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub group: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub at_me: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Expected {
    pub approved_ids: Vec<String>, pub rejected_ids: Vec<String>, pub later_ids: Vec<String>,
    /// Source tag of every expected id.
    #[serde(default)] pub sources: BTreeMap<String, OutcomeSource>,
}

impl Expected {
    fn approved_from(&self, src: OutcomeSource) -> impl Iterator<Item = &String> {
        self.approved_ids.iter().filter(move |id| self.sources.get(*id) == Some(&src))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub id: String, pub domain: String,
    /// Local day of the window's last outcome message: "today" in the replay prompt.
    #[serde(default)] pub day: String,
    pub from: String, pub to: String, pub messages: Vec<FixtureMsg>, pub expected: Expected,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FixtureStats {
    /// Outcome ids considered (decisions + todos, deduplicated).
    pub outcomes: usize,
    /// Outcome ids found among their own domain's messages.
    pub matched: usize,
    /// Outcome ids whose message lives in another domain (never sampled).
    pub domain_mismatch: usize,
    /// Windows built before selection.
    pub candidates: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Fixture { pub version: u32, pub created_at: String, pub date: String, pub lookback_days: i64, pub stats: FixtureStats, pub samples: Vec<Sample> }

/// Replay windows hold chat rows only; `mail:` ids stay out until mail joins the offline batches.
fn is_message_id(id: &str) -> bool { matches!(Source::of(id), Some(Source::Wechat | Source::Feishu | Source::Message)) }

/// Source id a decision key refers to (`wx3:…` / `om_…` / `slack:…`, optionally suffixed `|t:<hash>`); `None` for title keys.
fn key_source(key: &str) -> Option<&str> {
    let id = key.split_once("|t:").map_or(key, |(id, _)| id).trim();
    is_message_id(id).then_some(id)
}

fn todo_message_ids(t: &Todo) -> impl Iterator<Item = &String> { t.source_ids.iter().filter(|i| is_message_id(i)) }

/// Outcome per message id: todos first (created / completed → approved, implicit; `status:rejected` → rejected,
/// explicit), then owner decisions oldest → newest (explicit; a decision overrides a todo, a later one an earlier one).
/// Title-keyed decisions map through their `todo_id`. Unknown domains are skipped.
pub fn outcomes(reg: &Domains, decisions: &Value, todos: &[Todo]) -> Vec<OutcomeRow> {
    let mut out: BTreeMap<String, OutcomeRow> = BTreeMap::new();
    for t in todos {
        let Some(domain) = reg.resolve(&t.domain) else { continue };
        let (verdict, source) = if t.rejected { (Verdict::Rejected, OutcomeSource::Explicit) } else { (Verdict::Approved, OutcomeSource::Implicit) };
        for id in todo_message_ids(t) { out.insert(id.clone(), OutcomeRow { id: id.clone(), domain: domain.clone(), verdict, source }); }
    }
    let days: BTreeMap<&String, &Value> = decisions.as_object().into_iter().flatten().collect();
    for (_, entries) in days {
        for (key, rec) in entries.as_object().into_iter().flatten() {
            let (Some(verdict), Some(domain)) = (Verdict::parse(&util::s(&rec["decision"])), reg.resolve(&util::s(&rec["domain"]))) else { continue };
            let ids: Vec<String> = match key_source(key) {
                Some(id) => vec![id.to_string()],
                None => {
                    let tid = util::s(&rec["todo_id"]);
                    todos.iter().filter(|t| !tid.is_empty() && t.id == tid && reg.resolve(&t.domain).as_deref() == Some(domain.as_str()))
                        .flat_map(|t| todo_message_ids(t).cloned()).collect()
                }
            };
            for id in ids { out.insert(id.clone(), OutcomeRow { id, domain: domain.clone(), verdict, source: OutcomeSource::Explicit }); }
        }
    }
    out.into_values().collect()
}

/// Epoch seconds of a raw timestamp: RFC 3339, or local `YYYY-MM-DD HH:MM[:SS]`, or epoch (s / ms).
fn epoch(ts: &str) -> Option<i64> {
    let t = ts.trim();
    if let Ok(d) = DateTime::parse_from_rfc3339(t) { return Some(d.timestamp()); }
    for f in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M"] {
        if let Ok(n) = NaiveDateTime::parse_from_str(t, f) { return Local.from_local_datetime(&n).earliest().map(|d| d.timestamp()); }
    }
    let n: i64 = t.parse().ok().filter(|n| *n > 0)?;
    Some(if n > 100_000_000_000 { n / 1000 } else { n })
}

fn fixture_msg(e: &Evidence, h: &MessageHints) -> FixtureMsg {
    FixtureMsg {
        eid: e.id.clone(), dir: if e.direction == Direction::Owner { "out" } else { "in" }.into(), ts: e.ts.clone(),
        text: util::clip(util::redact_secret_patterns(&e.text).trim(), TEXT_MAX_CHARS),
        chat: util::clip(util::redact_secret_patterns(h.chat.trim()).trim(), CHAT_MAX_CHARS),
        sender: util::clip(h.sender.trim(), SENDER_MAX_CHARS), group: h.group, at_me: h.at_me,
    }
}

fn iso_of(epoch: i64) -> String { Local.timestamp_opt(epoch, 0).single().map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Secs, false)).unwrap_or_default() }

/// Builds a fixture from resolved inputs: each domain's WeChat / Feishu messages (`messages`, any order, mixed domains
/// allowed) and the known outcomes. Outcome messages close in time are grouped (≤ 8 per window); a window spans 90 min
/// before its first to 30 min after its last outcome message, capped at 40 messages (outcome messages first, then the
/// nearest others). Expected ids are the outcomes of every included message. Up to `max_samples` (≤ 50) samples are
/// picked round-robin across domains, windows with rejected / later outcomes first, then the newest.
pub fn build_fixture(messages: &[(Evidence, MessageHints)], outcomes: &[OutcomeRow], max_samples: usize, date: &str) -> Fixture {
    let by_id: HashMap<&str, &OutcomeRow> = outcomes.iter().map(|o| (o.id.as_str(), o)).collect();
    let mut per_domain: BTreeMap<&str, Vec<(i64, &Evidence, &MessageHints)>> = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for (e, h) in messages {
        if !is_message_id(&e.id) || !seen.insert((e.domain.as_str(), e.id.as_str())) { continue; }
        if let Some(t) = epoch(&e.ts) { per_domain.entry(e.domain.as_str()).or_default().push((t, e, h)); }
    }
    let mut stats = FixtureStats { outcomes: outcomes.len(), ..Default::default() };
    let mut matched = BTreeSet::new();
    let mut candidates: BTreeMap<&str, Vec<(bool, i64, Sample)>> = BTreeMap::new();
    for (domain, msgs) in per_domain.iter_mut() {
        msgs.sort_by_key(|m| m.0);
        let outcome_of = |id: &str| by_id.get(id).filter(|o| o.domain == *domain).copied();
        let anchors: Vec<usize> = (0..msgs.len()).filter(|&i| outcome_of(&msgs[i].1.id).is_some()).collect();
        matched.extend(anchors.iter().map(|&i| msgs[i].1.id.clone()));
        let mut groups: Vec<Vec<usize>> = vec![];
        for &i in &anchors {
            match groups.last_mut() {
                Some(g) if g.len() < SAMPLE_MAX_ANCHORS && msgs[i].0 <= msgs[*g.last().unwrap()].0 + AFTER_SECS => g.push(i),
                _ => groups.push(vec![i]),
            }
        }
        for g in groups {
            let (from, to) = (msgs[g[0]].0 - BEFORE_SECS, msgs[*g.last().unwrap()].0 + AFTER_SECS);
            let near = |i: usize| g.iter().map(|&a| (msgs[a].0 - msgs[i].0).abs()).min().unwrap_or(i64::MAX);
            let mut others: Vec<usize> = (0..msgs.len()).filter(|&i| msgs[i].0 >= from && msgs[i].0 <= to && !g.contains(&i)).collect();
            others.sort_by_key(|&i| (near(i), i));
            let mut picked: Vec<usize> = g.iter().copied().chain(others).take(SAMPLE_MAX_MSGS).collect();
            picked.sort_unstable();
            let mut expected = Expected::default();
            for &i in &picked {
                if let Some(o) = outcome_of(&msgs[i].1.id) {
                    match o.verdict { Verdict::Approved => &mut expected.approved_ids, Verdict::Rejected => &mut expected.rejected_ids, Verdict::Later => &mut expected.later_ids }.push(o.id.clone());
                    expected.sources.insert(o.id.clone(), o.source);
                }
            }
            for v in [&mut expected.approved_ids, &mut expected.rejected_ids, &mut expected.later_ids] { v.sort(); v.dedup(); }
            let ids: Vec<&str> = picked.iter().map(|&i| msgs[i].1.id.as_str()).collect();
            let sample = Sample {
                id: format!("{domain}-{}", util::sha256(ids.join(","), 8)), domain: (*domain).into(), from: iso_of(from), to: iso_of(to),
                day: iso_of(msgs[*g.last().unwrap()].0).get(..10).unwrap_or_default().into(),
                messages: picked.iter().map(|&i| fixture_msg(msgs[i].1, msgs[i].2)).collect(), expected,
            };
            let contested = !sample.expected.rejected_ids.is_empty() || !sample.expected.later_ids.is_empty();
            candidates.entry(domain).or_default().push((contested, to, sample));
        }
    }
    stats.matched = matched.len();
    let msg_domain: HashMap<&str, &str> = messages.iter().map(|(e, _)| (e.id.as_str(), e.domain.as_str())).collect();
    stats.domain_mismatch = outcomes.iter().filter(|o| !matched.contains(&o.id) && msg_domain.get(o.id.as_str()).is_some_and(|d| *d != o.domain)).count();
    stats.candidates = candidates.values().map(Vec::len).sum();
    for list in candidates.values_mut() { list.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1))); }
    let mut queues: Vec<std::vec::IntoIter<(bool, i64, Sample)>> = candidates.into_values().map(Vec::into_iter).collect();
    let (cap, mut samples) = (max_samples.min(MAX_SAMPLES), vec![]);
    while samples.len() < cap {
        let before = samples.len();
        for q in queues.iter_mut() {
            if samples.len() >= cap { break; }
            if let Some((_, _, s)) = q.next() { samples.push(s); }
        }
        if samples.len() == before { break; }
    }
    Fixture { version: FIXTURE_VERSION, created_at: util::iso_now(), date: date.into(), lookback_days: LOOKBACK_DAYS, stats, samples }
}

fn eval_dir(root: &Path) -> std::path::PathBuf { root.join(EVAL_DIR) }

fn files_with(root: &Path, prefix: &str) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(eval_dir(root)).into_iter().flatten().flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| n.starts_with(prefix) && n.ends_with(".json")).collect();
    names.sort();
    names
}

/// The newest frozen fixture: `(file name, fixture)`.
pub fn latest_fixture(root: &Path) -> Option<(String, Fixture)> {
    files_with(root, "fixtures-").into_iter().rev().find_map(|n| util::read_typed::<Fixture>(&eval_dir(root).join(&n)).ok().flatten().map(|f| (n, f)))
}

/// Writes `fixtures-<date>.json` (replacing a same-day fixture only on an explicit refresh); returns the file name.
pub fn save_fixture(root: &Path, f: &Fixture) -> Result<String> {
    let name = format!("fixtures-{}.json", f.date);
    util::write_typed(&eval_dir(root).join(&name), f)?;
    Ok(name)
}

/// Samples of a fixture for one run: optionally one domain, then the first `n` (≤ 50) in fixture order.
pub fn select(f: &Fixture, domain: Option<&str>, n: usize) -> Vec<Sample> {
    f.samples.iter().filter(|s| domain.is_none_or(|d| s.domain == d)).take(n.min(MAX_SAMPLES)).cloned().collect()
}

/// Joined message text of a sample: the retrieval query for its memory block (as live triage does).
pub fn query_of(s: &Sample) -> String { s.messages.iter().map(|m| m.text.as_str()).collect::<Vec<_>>().join("\n") }

// ---------------------------------------------------------------------------------------------------------------
// Variants and the dreamed sandbox

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Variant { None, Current, Dreamed }

impl Variant {
    pub const ALL: [Variant; 3] = [Self::None, Self::Current, Self::Dreamed];
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() { "none" => Some(Self::None), "current" => Some(Self::Current), "dreamed" => Some(Self::Dreamed), _ => None }
    }
    pub fn as_str(self) -> &'static str { match self { Self::None => "none", Self::Current => "current", Self::Dreamed => "dreamed" } }
}

/// Pending ops of one proposal (scope / target / section as stored), given by the caller.
#[derive(Clone, Debug)]
pub struct PendingOps { pub scope: String, pub target: String, pub section: String, pub ops: Vec<(String, ReviewOp)> }

/// Scratch root holding a copy of the memory files (plus the domain registry and memory config) with pending ops
/// applied. Dropped with its temp directory.
pub struct Sandbox { dir: tempfile::TempDir, pub ops: usize, pub applied: usize }

impl Sandbox {
    pub fn root(&self) -> &Path { self.dir.path() }
    /// Memory block the triage prompt would get for `domain` and `query` from the sandboxed memory.
    pub fn inject_triage(&self, domain: &str, query: &str) -> String { retrieve::inject_triage(self.root(), domain, query) }
}

/// Copies the memory files into a temp root and applies `pending` there with `review::apply` (stale ops are skipped as
/// in a real approval). `None` when there is nothing to apply. The real memory files are only read.
pub fn memory_sandbox(root: &Path, pending: &[PendingOps]) -> Result<Option<Sandbox>> {
    let ops = pending.iter().map(|p| p.ops.len()).sum();
    if ops == 0 { return Ok(None); }
    let dir = tempfile::Builder::new().prefix("zeno-memory-eval-").tempdir().map_err(|e| e.to_string())?;
    for rel in ["config/domains.json", "config/memory.json"] {
        let p = root.join(rel);
        if p.is_file() { util::atomic_write(&dir.path().join(rel), &util::read(&p)?)?; }
    }
    files::copy_tree(root, dir.path())?;
    let mut applied = 0;
    for p in pending.iter().filter(|p| !p.ops.is_empty()) {
        let rep = review::apply(dir.path(), &p.scope, &p.target, &p.section, &p.ops)?;
        applied += rep.results.iter().filter(|r| r.outcome == Outcome::Approved).count();
    }
    Ok(Some(Sandbox { dir, ops, applied }))
}

// ---------------------------------------------------------------------------------------------------------------
// Scoring

/// One sample × variant. `ok == false`: the model call failed (not scored).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SampleScore {
    pub ok: bool,
    pub invalid_json: bool,
    pub adds: usize,
    /// Adds landing in the triage section (anything not `active` / `later`, as live triage files them).
    pub triage_adds: usize,
    /// Adds citing a message the owner rejected.
    pub reproposals: usize,
    pub approved_total: usize,
    /// Approved messages cited by an add or update.
    pub approved_hit: usize,
    /// The approved ones split by outcome source (owner decision vs todo without a decision).
    pub explicit_total: usize,
    pub explicit_hit: usize,
    pub implicit_total: usize,
    pub implicit_hit: usize,
    pub rejected_total: usize,
    pub memory_chars: usize,
    pub prompt_chars: usize,
    /// The prompt was identical to an earlier variant's, so its result was reused (no extra model call).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub reused: bool,
    /// Failure code (`llm_error`, `unsupported_provider`); never model text.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub error: Option<String>,
}

impl SampleScore {
    pub fn base(s: &Sample, memory_chars: usize, prompt_chars: usize) -> Self {
        Self {
            approved_total: s.expected.approved_ids.len(), rejected_total: s.expected.rejected_ids.len(), memory_chars, prompt_chars,
            explicit_total: s.expected.approved_from(OutcomeSource::Explicit).count(), implicit_total: s.expected.approved_from(OutcomeSource::Implicit).count(),
            ..Default::default()
        }
    }
    pub fn failed(s: &Sample, memory_chars: usize, prompt_chars: usize, code: &str) -> Self {
        Self { error: Some(code.into()), ..Self::base(s, memory_chars, prompt_chars) }
    }
}

fn msg_index(v: &Value) -> Option<usize> {
    v.as_u64().map(|n| n as usize).or_else(|| v.as_str().and_then(|s| s.trim().trim_start_matches('#').parse().ok()))
}

/// Scores one model reply against a sample (message refs are the 1-based `#` indexes of `s.messages`).
pub fn score(s: &Sample, output: &str, memory_chars: usize, prompt_chars: usize) -> SampleScore {
    let mut sc = SampleScore { ok: true, ..SampleScore::base(s, memory_chars, prompt_chars) };
    let Some(v) = util::extract_json_object(output) else { sc.invalid_json = true; return sc };
    let eid = |r: &Value| msg_index(r).and_then(|i| i.checked_sub(1)).and_then(|i| s.messages.get(i)).map(|m| m.eid.as_str());
    let mut cited: BTreeSet<&str> = BTreeSet::new();
    for a in v["adds"].as_array().into_iter().flatten().filter(|a| !util::s(&a["title"]).trim().is_empty()) {
        sc.adds += 1;
        if !matches!(util::s(&a["sec"]).trim(), "active" | "later") { sc.triage_adds += 1; }
        if let Some(id) = eid(&a["msg"]) {
            cited.insert(id);
            if s.expected.rejected_ids.iter().any(|r| r == id) { sc.reproposals += 1; }
        }
    }
    for u in v["updates"].as_array().into_iter().flatten() { if let Some(id) = eid(&u["msg"]) { cited.insert(id); } }
    sc.approved_hit = s.expected.approved_ids.iter().filter(|a| cited.contains(a.as_str())).count();
    sc.explicit_hit = s.expected.approved_from(OutcomeSource::Explicit).filter(|a| cited.contains(a.as_str())).count();
    sc.implicit_hit = s.expected.approved_from(OutcomeSource::Implicit).filter(|a| cited.contains(a.as_str())).count();
    sc
}

/// Aggregated metrics; rates use the scored samples (call ok, valid JSON), `invalid_json_rate` the completed calls.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Metrics {
    pub samples: usize,
    pub failed: usize,
    pub invalid_json: usize,
    pub invalid_json_rate: f64,
    pub adds: usize,
    pub triage_adds: usize,
    pub triage_adds_per_sample: f64,
    pub rejected_total: usize,
    pub reproposals: usize,
    pub reproposal_rate: f64,
    pub approved_total: usize,
    pub approved_hit: usize,
    pub recall: f64,
    /// Recall of approvals from owner decisions / from todos created without a decision.
    pub explicit_total: usize,
    pub explicit_hit: usize,
    pub recall_explicit: f64,
    pub implicit_total: usize,
    pub implicit_hit: usize,
    pub recall_implicit: f64,
    pub memory_chars_avg: f64,
    pub prompt_chars_avg: f64,
}

fn ratio(a: usize, b: usize) -> f64 { if b == 0 { 0.0 } else { ((a as f64 / b as f64) * 1000.0).round() / 1000.0 } }
fn avg(sum: usize, n: usize) -> f64 { if n == 0 { 0.0 } else { ((sum as f64 / n as f64) * 10.0).round() / 10.0 } }

pub fn aggregate<'a>(scores: impl IntoIterator<Item = &'a SampleScore>) -> Metrics {
    let mut m = Metrics::default();
    let (mut mem, mut prompt, mut scored) = (0, 0, 0);
    for s in scores {
        m.samples += 1;
        (mem, prompt) = (mem + s.memory_chars, prompt + s.prompt_chars);
        if !s.ok { m.failed += 1; continue; }
        if s.invalid_json { m.invalid_json += 1; continue; }
        scored += 1;
        m.adds += s.adds; m.triage_adds += s.triage_adds; m.reproposals += s.reproposals;
        m.rejected_total += s.rejected_total; m.approved_total += s.approved_total; m.approved_hit += s.approved_hit;
        m.explicit_total += s.explicit_total; m.explicit_hit += s.explicit_hit; m.implicit_total += s.implicit_total; m.implicit_hit += s.implicit_hit;
    }
    m.invalid_json_rate = ratio(m.invalid_json, m.samples - m.failed);
    m.triage_adds_per_sample = if scored == 0 { 0.0 } else { ((m.triage_adds as f64 / scored as f64) * 100.0).round() / 100.0 };
    m.reproposal_rate = ratio(m.reproposals, m.rejected_total);
    m.recall = ratio(m.approved_hit, m.approved_total);
    (m.recall_explicit, m.recall_implicit) = (ratio(m.explicit_hit, m.explicit_total), ratio(m.implicit_hit, m.implicit_total));
    (m.memory_chars_avg, m.prompt_chars_avg) = (avg(mem, m.samples), avg(prompt, m.samples));
    m
}

/// Variant minus `none` (negative re-proposals / triage adds and non-negative recall are the goal).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Delta {
    pub reproposals: i64, pub reproposal_rate: f64, pub recall: f64, pub recall_explicit: f64, pub recall_implicit: f64,
    pub triage_adds_per_sample: f64, pub invalid_json_rate: f64, pub memory_chars_avg: f64,
}

fn round3(x: f64) -> f64 { (x * 1000.0).round() / 1000.0 }

pub fn delta(v: &Metrics, base: &Metrics) -> Delta {
    Delta {
        reproposals: v.reproposals as i64 - base.reproposals as i64, reproposal_rate: round3(v.reproposal_rate - base.reproposal_rate),
        recall: round3(v.recall - base.recall), recall_explicit: round3(v.recall_explicit - base.recall_explicit),
        recall_implicit: round3(v.recall_implicit - base.recall_implicit), triage_adds_per_sample: round3(v.triage_adds_per_sample - base.triage_adds_per_sample),
        invalid_json_rate: round3(v.invalid_json_rate - base.invalid_json_rate), memory_chars_avg: round3(v.memory_chars_avg - base.memory_chars_avg),
    }
}

/// Scores of one variant, aligned with the run's samples; `skipped` (e.g. `no_pending_ops`) when it did not run.
#[derive(Clone, Debug, Default)]
pub struct VariantRun { pub variant: Option<Variant>, pub skipped: Option<String>, pub scores: Vec<SampleScore> }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VariantReport {
    pub variant: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub skipped: Option<String>,
    pub overall: Metrics,
    pub domains: BTreeMap<String, Metrics>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub delta_vs_none: Option<Delta>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")] pub domain_deltas: BTreeMap<String, Delta>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SampleRow { pub id: String, pub domain: String, pub messages: usize, pub scores: BTreeMap<String, SampleScore> }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub version: u32,
    pub generated_at: String,
    pub fixture: String,
    pub fixture_date: String,
    pub samples: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub domain: Option<String>,
    /// Model and effort used (no paths, no secrets).
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub dreamed_ops: Option<(usize, usize)>,
    pub variants: Vec<VariantReport>,
    pub rows: Vec<SampleRow>,
}

/// Assembles the report. `runs` are aligned with `samples`; deltas are against the `none` run when present.
pub fn build_report(samples: &[Sample], runs: &[VariantRun], fixture: &str, fixture_date: &str, domain: Option<&str>, model: &str) -> Report {
    let report_of = |r: &VariantRun| {
        let mut domains: BTreeMap<String, Metrics> = BTreeMap::new();
        if r.skipped.is_none() {
            let mut by: BTreeMap<&str, Vec<&SampleScore>> = BTreeMap::new();
            for (s, sc) in samples.iter().zip(&r.scores) { by.entry(s.domain.as_str()).or_default().push(sc); }
            domains = by.into_iter().map(|(d, v)| (d.to_string(), aggregate(v))).collect();
        }
        VariantReport {
            variant: r.variant.map_or("?", Variant::as_str).into(), skipped: r.skipped.clone(),
            overall: if r.skipped.is_none() { aggregate(&r.scores) } else { Metrics::default() }, domains, ..Default::default()
        }
    };
    let mut variants: Vec<VariantReport> = runs.iter().map(report_of).collect();
    if let Some(base) = variants.iter().find(|v| v.variant == "none" && v.skipped.is_none()).cloned() {
        for v in variants.iter_mut().filter(|v| v.variant != "none" && v.skipped.is_none()) {
            v.delta_vs_none = Some(delta(&v.overall, &base.overall));
            v.domain_deltas = v.domains.iter().filter_map(|(d, m)| base.domains.get(d).map(|b| (d.clone(), delta(m, b)))).collect();
        }
    }
    let rows = samples.iter().enumerate().map(|(i, s)| SampleRow {
        id: s.id.clone(), domain: s.domain.clone(), messages: s.messages.len(),
        scores: runs.iter().filter(|r| r.skipped.is_none()).filter_map(|r| Some((r.variant?.as_str().to_string(), r.scores.get(i)?.clone()))).collect(),
    }).collect();
    Report {
        version: REPORT_VERSION, generated_at: util::iso_now(), fixture: fixture.into(), fixture_date: fixture_date.into(), samples: samples.len(),
        domain: domain.map(str::to_string), model: model.into(), dreamed_ops: None, variants, rows,
    }
}

/// Writes `report-<YYYYMMDD-HHMMSS>.json`; returns the file name.
pub fn save_report(root: &Path, r: &Report) -> Result<String> {
    let name = format!("report-{}.json", Local::now().format("%Y%m%d-%H%M%S"));
    util::write_typed(&eval_dir(root).join(&name), r)?;
    Ok(name)
}

/// The newest saved report: `(file name, report)`.
pub fn latest_report(root: &Path) -> Option<(String, Report)> {
    files_with(root, "report-").into_iter().rev().find_map(|n| util::read_typed::<Report>(&eval_dir(root).join(&n)).ok().flatten().map(|r| (n, r)))
}

fn pct(x: f64) -> String { format!("{:.0}%", x * 100.0) }
fn signed(x: f64, as_pct: bool) -> String { if as_pct { format!("{:+.0}pp", x * 100.0) } else { format!("{x:+.2}") } }

fn metrics_line(label: &str, m: &Metrics, d: Option<&Delta>) -> String {
    let mut line = format!(
        "  {label:<20} 样本 {:>2}（失败 {}）· 驳回复提 {}/{}（{}）· 召回 拍板 {}/{}（{}）· 待办 {}/{}（{}）· triage新增/样本 {:.2} · 非法JSON {} · 记忆均 {:.0} 字",
        m.samples, m.failed, m.reproposals, m.rejected_total, pct(m.reproposal_rate), m.explicit_hit, m.explicit_total, pct(m.recall_explicit),
        m.implicit_hit, m.implicit_total, pct(m.recall_implicit), m.triage_adds_per_sample, pct(m.invalid_json_rate), m.memory_chars_avg,
    );
    if let Some(d) = d {
        line.push_str(&format!("\n  {:<20} Δ vs none：复提 {:+} · 召回 拍板 {} / 待办 {} · triage/样本 {} · 非法JSON {}", "", d.reproposals,
            signed(d.recall_explicit, true), signed(d.recall_implicit, true), signed(d.triage_adds_per_sample, false), signed(d.invalid_json_rate, true)));
    }
    line
}

/// Plain-text summary for the CLI (counts and rates only).
pub fn render_report(r: &Report, file: &str) -> String {
    let mut out = format!("记忆评测报告 {file}（fixture {}，样本 {}{}，模型 {}）\n", r.fixture, r.samples, r.domain.as_deref().map(|d| format!("，域 {d}")).unwrap_or_default(), r.model);
    if let Some((ops, applied)) = r.dreamed_ops { out.push_str(&format!("dreamed：待审整理/体检 op {ops} 条，沙箱中成功应用 {applied} 条\n")); }
    for v in &r.variants {
        if let Some(why) = &v.skipped { out.push_str(&format!("[{}] 跳过：{why}\n", v.variant)); continue; }
        out.push_str(&format!("[{}]\n{}\n", v.variant, metrics_line("全部", &v.overall, v.delta_vs_none.as_ref())));
        for (d, m) in &v.domains { out.push_str(&format!("{}\n", metrics_line(d, m, v.domain_deltas.get(d)))); }
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------
// Online metrics (no LLM)

/// A proposal as the online metrics need it (given by the caller; memory never reads proposals itself).
#[derive(Clone, Debug, Default)]
pub struct ProposalStat { pub created_by: String, pub status: String, pub created_at: String, pub memory: bool }

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ProposalCounts { pub created: usize, pub pending: usize, pub approved: usize, pub rejected: usize, pub partially: usize }

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DreamWeek { pub runs: usize, pub failed: usize, pub proposed: usize, pub touch_applied: usize, pub dropped: BTreeMap<String, usize> }

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DecisionWeek { pub approved: usize, pub rejected: usize, pub later: usize }

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct WeekRow {
    /// ISO week `YYYY-Www`.
    pub week: String,
    /// Memory proposals by creator (`chat` / `dream` / `checkup` / …).
    pub proposals: BTreeMap<String, ProposalCounts>,
    pub dream: DreamWeek,
    pub decisions: DecisionWeek,
}

/// Rejected items that came back later (approximate): a later decision on the same source id or title, or another
/// live todo sharing a source id or title with a `status:rejected` one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Reproposed { pub rejected_decisions: usize, pub reproposed_decisions: usize, pub rejected_todos: usize, pub reproposed_todos: usize }

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct InjectionSize { pub domain: String, pub chars: usize, pub budget: usize }

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct OnlineMetrics { pub weeks: Vec<WeekRow>, pub reproposed: Reproposed, pub injection: Vec<InjectionSize> }

fn iso_week(d: NaiveDate) -> String { let w = d.iso_week(); format!("{}-W{:02}", w.year(), w.week()) }
fn week_of(ts: &str) -> Option<String> {
    let t = ts.trim();
    DateTime::parse_from_rfc3339(t).map(|d| d.with_timezone(&Local).date_naive()).ok()
        .or_else(|| t.get(..10).and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())).map(iso_week)
}

fn reproposed(reg: &Domains, decisions: &Value, todos: &[Todo]) -> Reproposed {
    let mut r = Reproposed::default();
    let mut rows: Vec<(&str, String, Option<&str>, String, Verdict)> = vec![];
    for (day, entries) in decisions.as_object().into_iter().flatten() {
        for (key, rec) in entries.as_object().into_iter().flatten() {
            let (Some(v), Some(d)) = (Verdict::parse(&util::s(&rec["decision"])), reg.resolve(&util::s(&rec["domain"]))) else { continue };
            rows.push((day.as_str(), d, key_source(key), todos::normalize_title(&util::s(&rec["title"])), v));
        }
    }
    for (day, dom, src, title, _) in rows.iter().filter(|x| x.4 == Verdict::Rejected) {
        r.rejected_decisions += 1;
        let again = rows.iter().any(|(d2, dom2, src2, t2, _)| d2 > day && dom2 == dom && ((src.is_some() && src2 == src) || (!title.is_empty() && t2 == title)));
        if again { r.reproposed_decisions += 1; }
    }
    for rej in todos.iter().filter(|t| t.rejected) {
        r.rejected_todos += 1;
        let title = todos::normalize_title(&rej.text);
        let again = todos.iter().any(|t| !t.rejected && t.id != rej.id && t.domain == rej.domain
            && (todo_message_ids(t).any(|i| todo_message_ids(rej).any(|j| j == i)) || (!title.is_empty() && todos::normalize_title(&t.text) == title)));
        if again { r.reproposed_todos += 1; }
    }
    r
}

/// Weekly online metrics for the last 8 ISO weeks (newest first), plus approximate re-proposals of rejected items and
/// the current triage injection size per domain (empty query: standing pref / rule lines and the newest facts).
pub fn online_metrics(root: &Path, proposals: &[ProposalStat], today: NaiveDate) -> OnlineMetrics {
    let weeks: Vec<String> = (0..ONLINE_WEEKS).map(|i| iso_week(today - Duration::weeks(i as i64))).collect();
    let mut rows: BTreeMap<String, WeekRow> = weeks.iter().map(|w| (w.clone(), WeekRow { week: w.clone(), ..Default::default() })).collect();
    for p in proposals.iter().filter(|p| p.memory) {
        let Some(row) = week_of(&p.created_at).and_then(|w| rows.get_mut(&w)) else { continue };
        let c = row.proposals.entry(if p.created_by.trim().is_empty() { "unknown".into() } else { p.created_by.clone() }).or_default();
        c.created += 1;
        match p.status.as_str() {
            "approved" => c.approved += 1, "rejected" => c.rejected += 1, "partially_approved" => c.partially += 1, _ => c.pending += 1,
        }
    }
    for run in dream::recent_runs(root, 1000) {
        let Some(row) = week_of(&run.at).and_then(|w| rows.get_mut(&w)) else { continue };
        let w = &mut row.dream;
        w.runs += 1;
        if run.status == dream::STATUS_FAILED { w.failed += 1; }
        (w.proposed, w.touch_applied) = (w.proposed + run.content.len(), w.touch_applied + run.touch_applied);
        for d in &run.drops { *w.dropped.entry(d.reason.clone()).or_default() += 1; }
    }
    let decisions = util::read_json(&root.join(DECISIONS));
    for (day, entries) in decisions.as_object().into_iter().flatten() {
        let Some(row) = week_of(day).and_then(|w| rows.get_mut(&w)) else { continue };
        for rec in entries.as_object().into_iter().flatten().map(|(_, r)| r) {
            match Verdict::parse(&util::s(&rec["decision"])) {
                Some(Verdict::Approved) => row.decisions.approved += 1, Some(Verdict::Rejected) => row.decisions.rejected += 1,
                Some(Verdict::Later) => row.decisions.later += 1, None => {}
            }
        }
    }
    let store = Todos::new(root);
    let (reg, budget) = (store.registry().ok(), config::load(root).budgets.triage_chars);
    let domains: Vec<String> = reg.as_ref().map(|r| r.domains.iter().map(|d| d.id.clone()).collect()).unwrap_or_default();
    let todos: Vec<Todo> = domains.iter().flat_map(|d| store.list(d, true).unwrap_or_default()).collect();
    OnlineMetrics {
        weeks: weeks.iter().filter_map(|w| rows.remove(w)).collect(),
        reproposed: reg.as_ref().map(|r| reproposed(r, &decisions, &todos)).unwrap_or_default(),
        injection: domains.iter().map(|d| InjectionSize { domain: d.clone(), chars: retrieve::inject_triage(root, d, "").chars().count(), budget }).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        data::evidence::{self, tests::fixture as ev_fixture},
        knowledge::memory::{FactKind, MemoryOp, facts::EvidenceRef},
    };
    use serde_json::json;

    fn reg(r: &Path) -> Domains { Todos::new(r).registry().unwrap() }
    fn msgs(r: &Path) -> Vec<(Evidence, MessageHints)> {
        let since = NaiveDate::from_ymd_opt(2026, 11, 1).unwrap();
        ["work", "personal"].iter().flat_map(|d| evidence::messages_for_domain_since(r, d, since)).collect()
    }
    fn wx(id: &str, domain: &str, ts: &str, content: &str) -> Value {
        json!({"id": id, "domain": domain, "direction": "in", "timestamp": ts, "content": content, "chat_name": "研发群", "chat_type": "group", "sender": "王五"})
    }

    #[test]
    fn outcomes_map_decisions_and_todos_with_decisions_winning() {
        let root = ev_fixture();
        let r = root.path();
        let store = Todos::new(r);
        store.add("work", "active", "P1", "**接口方案**", &json!({"children": ["来源：`wx3:1001`"]})).unwrap();
        let rej = util::s(&store.add("work", "triage", "P1", "**周报自动发群**", &json!({"children": ["来源：`wx3:1002`"]})).unwrap()["todo"]["id"]);
        store.update("work", &rej, &json!({"rejected": true})).unwrap();
        let todos = store.list("work", true).unwrap();
        let tid = todos.iter().find(|t| t.source_ids.contains(&"wx3:1001".to_string())).unwrap().id.clone();
        let decisions = json!({
            "2026-12-07": {"om_self": {"decision": "later", "title": "x", "domain": "Work"}, "t:abc": {"decision": "rejected", "title": "y", "domain": "work", "todo_id": tid}},
            "2026-12-08": {"om_self|t:1": {"decision": "approved", "title": "x", "domain": "work"}, "wx3:p1": {"decision": "rejected", "domain": "mars"}},
        });
        let out = outcomes(&reg(r), &decisions, &todos);
        let get = |id: &str| out.iter().find(|o| o.id == id).map(|o| (o.domain.as_str(), o.verdict));
        let src = |id: &str| out.iter().find(|o| o.id == id).map(|o| o.source);
        assert_eq!(get("om_self"), Some(("work", Verdict::Approved)), "later decision overrides an earlier one; suffixed keys map to the id");
        assert_eq!(get("wx3:1001"), Some(("work", Verdict::Rejected)), "a title-keyed decision maps through todo_id and overrides the todo");
        assert_eq!(get("wx3:p1"), None, "unknown domain skipped");
        assert_eq!(get("wx3:1002"), Some(("work", Verdict::Rejected)), "status:rejected todo");
        assert_eq!((src("om_self"), src("wx3:1001"), src("wx3:1002")), (Some(OutcomeSource::Explicit), Some(OutcomeSource::Explicit), Some(OutcomeSource::Explicit)));
        store.add("work", "active", "P1", "**另一件事**", &json!({"children": ["来源：`wx3:1003`"]})).unwrap();
        let out2 = outcomes(&reg(r), &decisions, &store.list("work", true).unwrap());
        assert_eq!(out2.iter().find(|o| o.id == "wx3:1003").map(|o| (o.verdict, o.source)), Some((Verdict::Approved, OutcomeSource::Implicit)), "todo without a decision");
    }

    #[test]
    fn fixture_is_per_domain_redacted_capped_and_maps_outcomes() {
        let root = ev_fixture();
        let r = root.path();
        let base = "2026-12-05T10:00:00+08:00";
        let mut rows = vec![
            wx("wx3:a1", "work", base, &format!("请确认方案 token=abcdef123456 {}", "长".repeat(900))),
            wx("wx3:x1", "personal", "2026-12-05T10:01:00+08:00", "私人消息不能进 work 样本"),
            wx("wx3:r1", "work", "2026-12-05T10:05:00+08:00", "周报自动发群吧"),
            wx("wx3:far", "work", "2026-12-05T20:00:00+08:00", "很晚的无关消息"),
            wx("wx3:p2", "personal", "2026-12-05T10:02:00+08:00", "周末爬山"),
        ];
        for i in 0..60 { rows.push(wx(&format!("wx3:n{i}"), "work", &format!("2026-12-05T09:{:02}:00+08:00", i % 60), "群聊噪音")); }
        util::append_jsonl(&r.join("inbox/wechat/processed-2026-12-05.jsonl"), &rows).unwrap();
        let outs = vec![
            OutcomeRow { id: "wx3:a1".into(), domain: "work".into(), verdict: Verdict::Approved, source: OutcomeSource::Explicit },
            OutcomeRow { id: "wx3:r1".into(), domain: "work".into(), verdict: Verdict::Rejected, source: OutcomeSource::Explicit },
            OutcomeRow { id: "wx3:p2".into(), domain: "personal".into(), verdict: Verdict::Later, source: OutcomeSource::Explicit },
            OutcomeRow { id: "wx3:x1".into(), domain: "work".into(), verdict: Verdict::Approved, source: OutcomeSource::Implicit },
        ];
        let f = build_fixture(&msgs(r), &outs, 10, "2026-12-09");
        assert_eq!((f.stats.outcomes, f.stats.matched, f.stats.domain_mismatch), (4, 3, 1));
        assert_eq!(f.samples.len(), 2);
        for s in &f.samples {
            let doms: BTreeSet<String> = s.messages.iter().map(|m| evidence::resolve(r, &m.eid).unwrap().domain).collect();
            assert_eq!(doms, BTreeSet::from([s.domain.clone()]), "a sample never mixes domains");
            assert!(s.messages.len() <= SAMPLE_MAX_MSGS && s.messages.windows(2).all(|w| epoch(&w[0].ts) <= epoch(&w[1].ts)));
        }
        let work = f.samples.iter().find(|s| s.domain == "work").unwrap();
        assert_eq!(work.expected, Expected {
            approved_ids: vec!["wx3:a1".into()], rejected_ids: vec!["wx3:r1".into()], later_ids: vec![],
            sources: BTreeMap::from([("wx3:a1".into(), OutcomeSource::Explicit), ("wx3:r1".into(), OutcomeSource::Explicit)]),
        });
        assert_eq!(work.day, "2026-12-05", "the window's own day");
        assert!(!work.messages.iter().any(|m| m.eid == "wx3:x1" || m.eid == "wx3:far"), "other domain / outside the window");
        let a1 = work.messages.iter().find(|m| m.eid == "wx3:a1").unwrap();
        assert!(a1.text.chars().count() <= TEXT_MAX_CHARS + 1 && !a1.text.contains("abcdef123456") && a1.text.contains("<redacted>"));
        assert!(a1.group && a1.chat == "研发群" && a1.sender == "王五" && a1.dir == "in");
        let personal = f.samples.iter().find(|s| s.domain == "personal").unwrap();
        assert_eq!(personal.expected.later_ids, vec!["wx3:p2".to_string()]);
        // Round-robin across domains, contested windows first; caps hold.
        assert_eq!(build_fixture(&msgs(r), &outs, 1, "d").samples.len(), 1);
        assert!(build_fixture(&msgs(r), &outs, 500, "d").samples.len() <= MAX_SAMPLES);
        assert_eq!(select(&f, Some("personal"), 10).len(), 1);
        assert_eq!(select(&f, None, 1).len(), 1);
    }

    #[test]
    fn frozen_fixture_and_report_round_trip() {
        let root = util::test_root();
        let r = root.path();
        assert!(latest_fixture(r).is_none() && latest_report(r).is_none());
        let f1 = Fixture { date: "2026-12-01".into(), version: FIXTURE_VERSION, ..Default::default() };
        let f2 = Fixture { date: "2026-12-08".into(), version: FIXTURE_VERSION, ..Default::default() };
        save_fixture(r, &f2).unwrap();
        save_fixture(r, &f1).unwrap();
        assert_eq!(latest_fixture(r).unwrap(), ("fixtures-2026-12-08.json".into(), f2));
        let rep = build_report(&[], &[], "fixtures-2026-12-08.json", "2026-12-08", None, "m");
        let name = save_report(r, &rep).unwrap();
        assert_eq!(latest_report(r).unwrap(), (name, rep));
    }

    fn sample() -> Sample {
        let m = |eid: &str| FixtureMsg { eid: eid.into(), dir: "in".into(), ..Default::default() };
        Sample {
            id: "s".into(), domain: "work".into(), messages: vec![m("wx3:1"), m("wx3:2"), m("wx3:3"), m("om_4")],
            expected: Expected {
                approved_ids: vec!["wx3:1".into(), "om_4".into()], rejected_ids: vec!["wx3:2".into()], later_ids: vec![],
                sources: BTreeMap::from([("wx3:1".into(), OutcomeSource::Explicit), ("om_4".into(), OutcomeSource::Implicit), ("wx3:2".into(), OutcomeSource::Explicit)]),
            }, ..Default::default()
        }
    }

    #[test]
    fn scoring_counts_reproposals_recall_noise_and_invalid_json() {
        let s = sample();
        let out = json!({"adds": [
            {"title": "a", "sec": "triage", "msg": 1}, {"title": "rej", "msg": "#2"}, {"title": "later", "sec": "later", "msg": 3},
            {"title": "", "msg": 4}, {"title": "nomsg", "sec": "active"},
        ], "updates": [{"id": "t1", "msg": "4"}]}).to_string();
        let sc = score(&s, &format!("```json\n{out}\n```"), 12, 300);
        assert_eq!((sc.ok, sc.invalid_json, sc.adds, sc.triage_adds, sc.reproposals, sc.approved_hit, sc.approved_total, sc.rejected_total), (true, false, 4, 2, 1, 2, 2, 1));
        assert_eq!((sc.explicit_hit, sc.explicit_total, sc.implicit_hit, sc.implicit_total), (1, 1, 1, 1));
        let explicit_only = score(&s, r#"{"adds":[{"title":"a","msg":1}]}"#, 0, 0);
        assert_eq!((explicit_only.explicit_hit, explicit_only.implicit_hit), (1, 0));
        let bad = score(&s, "抱歉，我无法输出", 12, 300);
        assert!(bad.ok && bad.invalid_json && bad.adds == 0);
        let none = score(&s, r#"{"adds":[{"title":"x","msg":99}],"summary":"无"}"#, 0, 280);
        let failed = SampleScore::failed(&s, 0, 280, "llm_error");
        let m = aggregate([&sc, &bad, &none, &failed]);
        assert_eq!((m.samples, m.failed, m.invalid_json, m.reproposals, m.rejected_total, m.approved_hit, m.approved_total), (4, 1, 1, 1, 2, 2, 4));
        assert_eq!((m.invalid_json_rate, m.recall, m.reproposal_rate, m.triage_adds_per_sample), (0.333, 0.5, 0.5, 1.5));
        assert_eq!((m.explicit_hit, m.explicit_total, m.recall_explicit, m.implicit_hit, m.implicit_total, m.recall_implicit), (1, 2, 0.5, 1, 2, 0.5));
        let runs = vec![
            VariantRun { variant: Some(Variant::None), skipped: None, scores: vec![none.clone()] },
            VariantRun { variant: Some(Variant::Current), skipped: None, scores: vec![sc.clone()] },
            VariantRun { variant: Some(Variant::Dreamed), skipped: Some("no_pending_ops".into()), scores: vec![] },
        ];
        let rep = build_report(std::slice::from_ref(&s), &runs, "f", "d", None, "m");
        let cur = &rep.variants[1];
        assert_eq!(cur.delta_vs_none.as_ref().map(|d| (d.reproposals, d.recall, d.recall_explicit, d.recall_implicit)), Some((1, 1.0, 1.0, 1.0)));
        assert!(cur.domain_deltas.contains_key("work") && rep.variants[2].skipped.is_some() && rep.variants[2].delta_vs_none.is_none());
        assert_eq!(rep.rows[0].scores.len(), 2);
        let text = render_report(&rep, "report-x.json");
        assert!(text.contains("[dreamed] 跳过") && text.contains("Δ vs none"));
    }

    #[test]
    fn dreamed_sandbox_applies_pending_ops_on_a_copy_only() {
        let root = ev_fixture();
        let r = root.path();
        let original = "# Work 记忆\n\n## 人物\n\n- 张三负责前端 `mem:0a000001` `kind:person` `by:inbound` `src:wx3:in1` `seen:2026-12-01`\n";
        util::atomic_write(&r.join("memory/domains/work.md"), original.as_bytes()).unwrap();
        assert!(memory_sandbox(r, &[]).unwrap().is_none());
        let op = ReviewOp { op: MemoryOp::Append { kind: FactKind::Person, text: "王五负责测试".into(), until: None, evidence: vec![EvidenceRef { src_id: "wx3:in1".into(), excerpt: String::new() }] }, by: Some(crate::knowledge::memory::Origin::Inbound) };
        let pending = vec![PendingOps { scope: "work".into(), target: "domain_memory".into(), section: String::new(), ops: vec![("op1".into(), op)] }];
        let sb = memory_sandbox(r, &pending).unwrap().unwrap();
        assert_eq!((sb.ops, sb.applied), (1, 1));
        assert!(super::super::read_domain_raw(sb.root(), "work").contains("王五负责测试"));
        assert!(sb.inject_triage("work", "王五 测试").contains("王五负责测试"));
        assert_eq!(util::read_text(&r.join("memory/domains/work.md")).unwrap(), original, "real file untouched");
        assert!(!r.join("state/backups").exists(), "no backup written under the real root");
        let tmp = sb.root().to_path_buf();
        drop(sb);
        assert!(!tmp.exists(), "sandbox removed on drop");
    }

    #[test]
    fn online_metrics_weekly_counts_reproposals_and_injection() {
        let root = ev_fixture();
        let r = root.path();
        let today = NaiveDate::from_ymd_opt(2026, 12, 9).unwrap();
        util::write_json(&r.join(DECISIONS), &json!({
            "2026-12-07": {"om_c1": {"decision": "rejected", "title": "周报自动发群", "domain": "work"}, "wx3:p1": {"decision": "approved", "title": "爬山", "domain": "personal"}},
            "2026-12-08": {"t:zz": {"decision": "approved", "title": "周报自动发群", "domain": "work"}, "om_c3": {"decision": "later", "title": "其他", "domain": "work"}},
        })).unwrap();
        util::append_jsonl(&r.join("state/memory/dream_runs.jsonl"), &[
            json!({"at": "2026-12-08T23:30:00+08:00", "domain": "work", "status": "ok", "content": [{"op": "append", "source": "model"}], "touch_applied": 2, "drops": [{"op": "append", "reason": "fake_excerpt"}, {"op": "append", "reason": "fake_excerpt"}]}),
            json!({"at": "2026-12-01T23:30:00+08:00", "domain": "work", "status": "failed", "reason": "llm_error"}),
        ]).unwrap();
        util::atomic_write(&r.join("memory/domains/work.md"), "# Work 记忆\n\n## 偏好与规则\n\n- 汇报先给结论 `mem:0a0a0a0a` `kind:pref` `by:owner`\n".as_bytes()).unwrap();
        util::atomic_write(&r.join("todos/work.md"), "# Work\n\n## 🔴 待确认（Triage — 由 Zeno 自动采集，等你点头）\n\n\
            - [ ] `[P1]` **周报自动发群** `status:rejected`\n  - 来源：`wx3:1002`\n- [ ] `[P1]` **周报自动发群**\n  - 来源：`wx3:1001`\n- [ ] `[P2]` **无关事项** `status:rejected`\n".as_bytes()).unwrap();
        let props = vec![
            ProposalStat { created_by: "dream".into(), status: "pending_approval".into(), created_at: "2026-12-08T23:31:00+08:00".into(), memory: true },
            ProposalStat { created_by: "chat".into(), status: "partially_approved".into(), created_at: "2026-12-07T10:00:00+08:00".into(), memory: true },
            ProposalStat { created_by: "chat".into(), status: "approved".into(), created_at: "2026-12-02T10:00:00+08:00".into(), memory: true },
            ProposalStat { created_by: "chat".into(), status: "approved".into(), created_at: "2026-12-08T10:00:00+08:00".into(), memory: false },
            ProposalStat { created_by: "chat".into(), status: "approved".into(), created_at: "2025-01-01T10:00:00+08:00".into(), memory: true },
        ];
        let m = online_metrics(r, &props, today);
        assert_eq!(m.weeks.len(), ONLINE_WEEKS);
        let (w50, w49) = (&m.weeks[0], &m.weeks[1]);
        assert_eq!((w50.week.as_str(), w49.week.as_str()), ("2026-W50", "2026-W49"), "newest first");
        assert_eq!((w50.proposals["dream"].pending, w50.proposals["chat"].partially, w50.proposals["chat"].created), (1, 1, 1), "non-memory proposals ignored");
        assert_eq!((w49.proposals["chat"].approved, m.weeks.iter().map(|w| w.proposals.values().map(|c| c.created).sum::<usize>()).sum::<usize>()), (1, 3), "out-of-range weeks dropped");
        assert_eq!((w50.dream.runs, w50.dream.proposed, w50.dream.touch_applied, w50.dream.dropped["fake_excerpt"]), (1, 1, 2, 2));
        assert_eq!((w49.dream.runs, w49.dream.failed), (1, 1));
        assert_eq!((w50.decisions.approved, w50.decisions.rejected, w50.decisions.later), (2, 1, 1));
        assert_eq!((m.reproposed.rejected_decisions, m.reproposed.reproposed_decisions), (1, 1), "same title decided again later");
        assert_eq!((m.reproposed.rejected_todos, m.reproposed.reproposed_todos), (2, 1), "same title re-created as a live todo");
        let work = m.injection.iter().find(|i| i.domain == "work").unwrap();
        assert!(work.chars > 0 && work.budget > 0);
    }
}
