//! Token usage accounting for every LLM call (Fast Brain HTTP + local CLI engines).
//! Normalizes provider payloads to uncached input/output/cache counts; `state/usage/YYYY-MM-DD.jsonl`
//! stores only ids, labels and counts — never prompt or response text.
use crate::base::{perf_cache::{self, FileStamp}, util};
use chrono::{DateTime, Duration, Local, NaiveDate, Timelike};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, BTreeSet, HashMap, HashSet}, fs, path::{Path, PathBuf}, sync::{Arc, LazyLock, Mutex}};

pub const KEEP_DAYS: u32 = 90;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    pub metered: bool,
    pub calls: u32,
}

/// How full an engine session is, as the engine reports it. `max_tokens` 0: it does not say how much fits.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextUsage {
    pub total_tokens: u64,
    pub max_tokens: u64,
    pub percentage: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_compact_threshold: Option<u64>,
}

impl ContextUsage {
    /// `None`: nothing was reported yet.
    pub fn new(total_tokens: u64, max_tokens: u64) -> Option<Self> {
        let percentage = (total_tokens * 100).checked_div(max_tokens).unwrap_or(0).min(100) as u8;
        (total_tokens > 0).then_some(Self { total_tokens, max_tokens, percentage, auto_compact_threshold: None })
    }
}

fn n(v: &Value) -> u64 { v.as_u64().or_else(|| v.as_f64().filter(|f| *f >= 0.0).map(|f| f as u64)).unwrap_or(0) }
fn max_n(u: &Value, keys: &[&str]) -> u64 { keys.iter().map(|k| n(&u[*k])).max().unwrap_or(0) }

impl TokenUsage {
    pub fn add(&mut self, other: &TokenUsage) {
        self.input_tokens += other.input_tokens;
        self.output_tokens += other.output_tokens;
        self.cache_read_tokens += other.cache_read_tokens;
        self.cache_write_tokens += other.cache_write_tokens;
        self.cost_usd = match (self.cost_usd, other.cost_usd) {
            (None, None) => None, (a, b) => Some(a.unwrap_or(0.0) + b.unwrap_or(0.0)),
        };
        self.metered |= other.metered;
        self.calls += other.calls;
    }

    pub fn is_known(&self) -> bool { self.metered || self.cost_usd.is_some() }

    pub fn delta_from(&self, prev: &TokenUsage) -> TokenUsage {
        if !prev.metered || self.input_tokens < prev.input_tokens || self.output_tokens < prev.output_tokens {
            return TokenUsage { calls: 1, ..self.clone() };
        }
        TokenUsage {
            input_tokens: self.input_tokens.saturating_sub(prev.input_tokens),
            output_tokens: self.output_tokens.saturating_sub(prev.output_tokens),
            cache_read_tokens: self.cache_read_tokens.saturating_sub(prev.cache_read_tokens),
            cache_write_tokens: self.cache_write_tokens.saturating_sub(prev.cache_write_tokens),
            cost_usd: match (self.cost_usd, prev.cost_usd) { (Some(c), Some(p)) if c >= p => Some(c - p), (c, _) => c },
            metered: self.metered, calls: 1,
        }
    }

    pub fn from_openai(u: &Value) -> TokenUsage {
        if !u.is_object() { return Default::default(); }
        let cached = n(&u["prompt_tokens_details"]["cached_tokens"]).max(n(&u["prompt_cache_hit_tokens"]));
        TokenUsage { input_tokens: n(&u["prompt_tokens"]).saturating_sub(cached), output_tokens: n(&u["completion_tokens"]), cache_read_tokens: cached, metered: true, ..Default::default() }
    }

    pub fn from_anthropic(u: &Value) -> TokenUsage {
        if !u.is_object() { return Default::default(); }
        TokenUsage {
            input_tokens: n(&u["input_tokens"]), output_tokens: n(&u["output_tokens"]),
            cache_read_tokens: max_n(u, &["cache_read_input_tokens", "cache_read_tokens", "cached_input_tokens"]),
            cache_write_tokens: max_n(u, &["cache_creation_input_tokens", "cache_write_tokens", "cache_write_input_tokens"]),
            metered: true, ..Default::default()
        }
    }

    pub fn from_gemini(m: &Value) -> TokenUsage {
        if !m.is_object() { return Default::default(); }
        let cached = n(&m["cachedContentTokenCount"]);
        TokenUsage {
            input_tokens: n(&m["promptTokenCount"]).saturating_sub(cached) + n(&m["toolUsePromptTokenCount"]),
            output_tokens: n(&m["candidatesTokenCount"]) + n(&m["thoughtsTokenCount"]),
            cache_read_tokens: cached, metered: true, ..Default::default()
        }
    }

    pub fn from_claude_cli(doc: &Value) -> TokenUsage {
        let mut out = TokenUsage::default();
        if let Some(models) = doc["modelUsage"].as_object().filter(|m| !m.is_empty()) {
            for u in models.values() {
                out.input_tokens += n(&u["inputTokens"]);
                out.output_tokens += n(&u["outputTokens"]);
                out.cache_read_tokens += n(&u["cacheReadInputTokens"]);
                out.cache_write_tokens += n(&u["cacheCreationInputTokens"]);
            }
            out.metered = true;
        } else if doc["usage"].is_object() {
            out = Self::from_anthropic(&doc["usage"]);
        }
        out.cost_usd = doc["total_cost_usd"].as_f64();
        out
    }

    pub fn from_codex_stdout(stdout: &str) -> TokenUsage {
        let mut out = TokenUsage::default();
        for ev in stdout.lines().filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok()) {
            if ev["type"] == "turn.completed" && ev["usage"].is_object() {
                let (u, cached) = (&ev["usage"], n(&ev["usage"]["cached_input_tokens"]));
                out = TokenUsage { input_tokens: n(&u["input_tokens"]).saturating_sub(cached), output_tokens: n(&u["output_tokens"]), cache_read_tokens: cached, metered: true, ..Default::default() };
            }
        }
        out
    }

    pub fn from_any(doc: &Value) -> TokenUsage {
        if doc["modelUsage"].is_object() { return Self::from_claude_cli(doc); }
        for u in ["usage", "stats", "usageMetadata", "usage_metadata"].into_iter().map(|k| &doc[k]).filter(|v| v.is_object()) {
            if u.get("promptTokenCount").is_some() || u.get("candidatesTokenCount").is_some() { return Self::from_gemini(u); }
            if u.get("prompt_tokens").is_some() || u.get("completion_tokens").is_some() { return Self::from_openai(u); }
            if u.get("input_tokens").is_some() || u.get("output_tokens").is_some() { return Self::from_anthropic(u); }
            if u.get("inputTokens").is_some() || u.get("outputTokens").is_some() {
                return TokenUsage {
                    input_tokens: n(&u["inputTokens"]), output_tokens: n(&u["outputTokens"]),
                    cache_read_tokens: max_n(u, &["cacheReadInputTokens", "cacheReadTokens"]),
                    cache_write_tokens: max_n(u, &["cacheCreationInputTokens", "cacheWriteTokens"]),
                    metered: true, ..Default::default()
                };
            }
        }
        Default::default()
    }
}

#[derive(Serialize)]
pub struct UsageRow<'a> {
    pub kind: &'a str,
    pub domain: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")] pub session: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")] pub event_id: Option<&'a str>,
    pub engine: &'a str,
    pub provider: &'a str,
    pub model: &'a str,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")] pub duration_seconds: Option<f64>,
    #[serde(flatten)] pub usage: &'a TokenUsage,
}

/// Per-attempt counts only. The enclosing usage row sums all attempts of one batch.
#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct TriageAttempt {
    pub resumed: bool,
    pub prompt_chars: usize,
    pub memory_chars: usize,
    pub todo_chars: usize,
    pub message_chars: usize,
    pub usage: TokenUsage,
}

#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct TriageStats {
    pub resumed: bool,
    pub session_turn: u32,
    pub since_last_seconds: Option<i64>,
    pub reason: &'static str,
    pub retry_count: usize,
    pub attempts: Vec<TriageAttempt>,
}

fn ledger_dir(root: &Path) -> PathBuf { root.join("state/usage") }
fn day_str(d: NaiveDate) -> String { d.format("%Y-%m-%d").to_string() }
static PRUNED: LazyLock<Mutex<HashSet<(PathBuf, NaiveDate)>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

fn prune(root: &Path, today: NaiveDate) {
    let dir = ledger_dir(root);
    if PRUNED.lock().is_ok_and(|mut done| !done.insert((dir.clone(), today))) { return; }
    let cutoff = today - Duration::days(KEEP_DAYS as i64);
    for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
        let day = entry.file_name().to_str().and_then(|n| n.strip_suffix(".jsonl"))
            .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok());
        if day.is_some_and(|d| d < cutoff) { let _ = fs::remove_file(entry.path()); }
    }
}

pub fn record(root: &Path, row: UsageRow) {
    record_with_triage(root, row, None);
}

pub(crate) fn record_with_triage(root: &Path, row: UsageRow, triage: Option<&TriageStats>) {
    let u = row.usage;
    if triage.is_none() && !row.ok && !u.is_known() { return; }
    #[derive(Serialize)]
    struct Entry<'a> {
        at: String,
        #[serde(flatten)] row: UsageRow<'a>,
        #[serde(skip_serializing_if = "Option::is_none")] triage: Option<&'a TriageStats>,
        #[serde(skip_serializing_if = "Option::is_none")] unmetered_calls: Option<u64>,
    }
    let today = Local::now().date_naive();
    let usage = TokenUsage { calls: u.calls.max(1), ..u.clone() };
    let clean = UsageRow {
        session: row.session.filter(|s| !s.is_empty()), event_id: row.event_id.filter(|e| !e.is_empty()),
        usage: &usage, ..row
    };
    let unmetered_calls = triage.map(|t| t.attempts.iter().filter(|a| !a.usage.metered).count() as u64);
    if let Ok(doc) = serde_json::to_value(Entry { at: util::iso_now(), row: clean, triage, unmetered_calls }) {
        let _ = util::append_jsonl(&ledger_dir(root).join(format!("{}.jsonl", day_str(today))), &[doc]);
    }
    prune(root, today);
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct LedgerLine {
    at: Option<String>,
    kind: Option<Value>,
    domain: Option<Value>,
    session: Option<String>,
    event_id: Option<String>,
    engine: Option<Value>,
    provider: Option<Value>,
    model: Option<Value>,
    input_tokens: u64,
    output_tokens: u64,
    cache_read_tokens: u64,
    cache_write_tokens: u64,
    cost_usd: Option<f64>,
    metered: bool,
    calls: u32,
    unmetered_calls: Option<u64>,
}

fn opt_val_str(v: &Option<Value>) -> String {
    v.as_ref().map_or_else(String::new, util::s)
}

#[derive(Clone)]
struct DaySummaryRow {
    kind: String, domain: String, engine: String, provider: String, model: String,
    hour_bucket: Option<String>,
    usage: TokenUsage,
    unmetered_calls: u64,
    sessions: Vec<String>,
}

struct CachedDayLedger {
    daily: Vec<DaySummaryRow>,
    hourly: Vec<DaySummaryRow>,
}

type UsageDayMap = HashMap<PathBuf, (FileStamp, Arc<CachedDayLedger>)>;
static USAGE_DAY_CACHE: LazyLock<Mutex<UsageDayMap>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn load_day_cached(path: &Path) -> Option<Arc<CachedDayLedger>> {
    let before = perf_cache::file_stamp(path)?;
    if let Ok(cache) = USAGE_DAY_CACHE.lock()
        && let Some((st, val)) = cache.get(path)
        && *st == before
    {
        return Some(Arc::clone(val));
    }
    let text = util::read_text(path).ok()?;
    let mut daily_map: BTreeMap<[String; 5], BreakdownAcc> = BTreeMap::new();
    let mut hourly_map: BTreeMap<[String; 6], BreakdownAcc> = BTreeMap::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.starts_with('{') { continue; }
        let Ok(row) = serde_json::from_str::<LedgerLine>(trimmed) else { continue; };
        let u = TokenUsage {
            input_tokens: row.input_tokens,
            output_tokens: row.output_tokens,
            cache_read_tokens: row.cache_read_tokens,
            cache_write_tokens: row.cache_write_tokens,
            cost_usd: row.cost_usd,
            metered: row.metered,
            calls: row.calls.max(1),
        };
        let unmetered = row.unmetered_calls.unwrap_or(if u.metered { 0 } else { u.calls as u64 });
        let (kind, domain, engine, provider, model) = (
            opt_val_str(&row.kind), opt_val_str(&row.domain),
            opt_val_str(&row.engine), opt_val_str(&row.provider), opt_val_str(&row.model),
        );
        let sid = row.session.as_deref().map(str::trim).filter(|s| !s.is_empty())
            .or_else(|| row.event_id.as_deref().map(str::trim).filter(|s| !s.is_empty()));
        {
            let acc = daily_map.entry([kind.clone(), domain.clone(), engine.clone(), provider.clone(), model.clone()]).or_default();
            acc.unmetered_calls += unmetered;
            acc.usage.add(&u);
            if let Some(id) = sid { acc.sessions.insert(id.into()); }
        }
        if let Some(at) = row.at.as_deref().and_then(|a| DateTime::parse_from_rfc3339(a).ok()) {
            let hb = at.with_timezone(&Local).format("%Y-%m-%dT%H").to_string();
            let acc = hourly_map.entry([hb, kind, domain, engine, provider, model]).or_default();
            acc.unmetered_calls += unmetered;
            acc.usage.add(&u);
            if let Some(id) = sid { acc.sessions.insert(id.into()); }
        }
    }
    let ledger = Arc::new(CachedDayLedger {
        daily: daily_map.into_iter().map(|([kind, domain, engine, provider, model], acc)| DaySummaryRow {
            kind, domain, engine, provider, model, hour_bucket: None,
            usage: acc.usage, unmetered_calls: acc.unmetered_calls,
            sessions: acc.sessions.into_iter().collect(),
        }).collect(),
        hourly: hourly_map.into_iter().map(|([hb, kind, domain, engine, provider, model], acc)| DaySummaryRow {
            kind, domain, engine, provider, model, hour_bucket: Some(hb),
            usage: acc.usage, unmetered_calls: acc.unmetered_calls,
            sessions: acc.sessions.into_iter().collect(),
        }).collect(),
    });
    if perf_cache::file_stamp(path) == Some(before)
        && let Ok(mut cache) = USAGE_DAY_CACHE.lock()
    {
        if cache.len() > 256 { cache.clear(); }
        cache.insert(path.to_path_buf(), (before, Arc::clone(&ledger)));
    }
    Some(ledger)
}

pub fn summary(root: &Path, days: u32) -> Value { summary_at(root, days, Local::now().date_naive()) }

fn summary_at(root: &Path, days: u32, today: NaiveDate) -> Value {
    let days = days.clamp(1, KEEP_DAYS);
    let (mut totals, mut unmetered) = (TokenUsage::default(), 0u64);
    let mut groups: BTreeMap<[String; 5], (TokenUsage, u64)> = BTreeMap::new();
    for back in (0..days).rev() {
        let day = day_str(today - Duration::days(back as i64));
        let Some(ledger) = load_day_cached(&ledger_dir(root).join(format!("{day}.jsonl"))) else { continue; };
        for r in &ledger.daily {
            let e = groups.entry([day.clone(), r.kind.clone(), r.engine.clone(), r.provider.clone(), r.model.clone()]).or_default();
            unmetered += r.unmetered_calls;
            e.1 += r.unmetered_calls;
            totals.add(&r.usage);
            e.0.add(&r.usage);
        }
    }
    let rows: Vec<Value> = groups.into_iter().map(|([date, kind, engine, provider, model], (u, unmetered_calls))| json!({
        "date": date, "kind": kind, "engine": engine, "provider": provider, "model": model, "usage": u, "unmetered_calls": unmetered_calls,
    })).collect();
    json!({"days": days, "totals": totals, "unmetered_calls": unmetered, "rows": rows})
}

#[derive(Default)]
struct BreakdownAcc { usage: TokenUsage, unmetered_calls: u64, sessions: BTreeSet<String> }

pub fn breakdown(root: &Path, range: &str) -> Value { breakdown_at(root, range, Local::now()) }

fn breakdown_at(root: &Path, range: &str, now: DateTime<Local>) -> Value {
    let (range, days) = match range.trim() { "24h" => ("24h", 0), "7d" => ("7d", 7), "90d" => ("90d", 90), _ => ("30d", 30) };
    let (today, hourly) = (now.date_naive(), days == 0);
    let (mut buckets, mut files) = (vec![], vec![]);
    if hourly {
        let top = now.with_minute(0).and_then(|t| t.with_second(0)).and_then(|t| t.with_nanosecond(0)).unwrap_or(now);
        for back in (0..24).rev() {
            let label = (top - Duration::hours(back)).format("%Y-%m-%dT%H").to_string();
            if !buckets.contains(&label) { buckets.push(label); }
        }
        files.extend([1, 0].map(|b| (None, day_str(today - Duration::days(b)))));
    } else {
        for back in (0..days).rev() {
            let day = day_str(today - Duration::days(back as i64));
            buckets.push(day.clone());
            files.push((Some(day.clone()), day));
        }
    }
    let in_range: HashSet<&str> = buckets.iter().map(String::as_str).collect();
    let mut groups: BTreeMap<[String; 6], BreakdownAcc> = BTreeMap::new();
    for (fixed, day) in &files {
        let Some(ledger) = load_day_cached(&ledger_dir(root).join(format!("{day}.jsonl"))) else { continue; };
        let src = if fixed.is_some() { &ledger.daily } else { &ledger.hourly };
        for r in src {
            let bucket = match fixed {
                Some(b) => b.as_str(),
                None => match r.hour_bucket.as_deref() { Some(hb) => hb, None => continue },
            };
            if !in_range.contains(bucket) { continue; }
            let acc = groups.entry([bucket.to_string(), r.kind.clone(), r.domain.clone(), r.engine.clone(), r.provider.clone(), r.model.clone()]).or_default();
            acc.unmetered_calls += r.unmetered_calls;
            acc.usage.add(&r.usage);
            acc.sessions.extend(r.sessions.iter().cloned());
        }
    }
    let rows: Vec<Value> = groups.into_iter().map(|([bucket, kind, domain, engine, provider, model], acc)| {
        let u = acc.usage;
        json!({
            "bucket": bucket, "kind": kind, "domain": domain, "engine": engine, "provider": provider, "model": model,
            "input_tokens": u.input_tokens, "output_tokens": u.output_tokens, "cache_read_tokens": u.cache_read_tokens,
            "cache_write_tokens": u.cache_write_tokens, "cost_usd": u.cost_usd, "calls": u.calls,
            "unmetered_calls": acc.unmetered_calls, "sessions": acc.sessions.into_iter().collect::<Vec<_>>(),
        })
    }).collect();
    json!({"range": range, "bucket": if hourly { "hour" } else { "day" }, "buckets": buckets, "rows": rows})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_day(root: &Path, day: NaiveDate, rows: &[Value]) {
        util::append_jsonl(&ledger_dir(root).join(format!("{}.jsonl", day_str(day))), rows).unwrap();
    }
    fn fixed_now() -> DateTime<Local> {
        use chrono::TimeZone;
        Local.with_ymd_and_hms(2026, 12, 7, 10, 30, 0).unwrap()
    }

    #[test]
    fn extractors_normalize_to_uncached_input() {
        let o = TokenUsage::from_openai(&json!({"prompt_tokens":100,"completion_tokens":20,"prompt_tokens_details":{"cached_tokens":60}}));
        assert_eq!((o.input_tokens, o.cache_read_tokens, o.output_tokens, o.metered), (40, 60, 20, true));
        let ds = TokenUsage::from_openai(&json!({"prompt_tokens":10,"completion_tokens":1,"prompt_cache_hit_tokens":30}));
        assert_eq!((ds.input_tokens, ds.cache_read_tokens, TokenUsage::from_openai(&Value::Null).metered), (0, 30, false));
        let a = TokenUsage::from_anthropic(&json!({"input_tokens":5,"output_tokens":7,"cache_read_input_tokens":11,"cache_creation_input_tokens":13}));
        assert_eq!((a.input_tokens, a.output_tokens, a.cache_read_tokens, a.cache_write_tokens), (5, 7, 11, 13));
        let g = TokenUsage::from_gemini(&json!({"promptTokenCount":50,"cachedContentTokenCount":20,"toolUsePromptTokenCount":3,"candidatesTokenCount":8,"thoughtsTokenCount":4}));
        assert_eq!((g.input_tokens, g.cache_read_tokens, g.output_tokens), (33, 20, 12));
        let c = TokenUsage::from_codex_stdout("{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":10,\"cached_input_tokens\":4,\"output_tokens\":2}}\n{\"type\":\"item.completed\",\"item\":{\"text\":\"x\"}}\n{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":100,\"cached_input_tokens\":40,\"output_tokens\":9}}\n");
        assert_eq!((c.input_tokens, c.cache_read_tokens, c.output_tokens, c.metered), (60, 40, 9, true));
        assert!(!TokenUsage::from_codex_stdout("not json").metered && !TokenUsage::from_any(&json!({"status":"SUCCESS"})).metered);
        let any = TokenUsage::from_any(&json!({"stats":{"input_tokens":3,"output_tokens":4}}));
        assert_eq!((any.input_tokens, any.output_tokens, any.metered), (3, 4, true));
        let t1 = TokenUsage::from_any(&json!({"usage": {"input_tokens": 16413, "output_tokens": 8, "thinking_tokens": 0, "cache_read_tokens": 0}}));
        let t2 = TokenUsage::from_any(&json!({"usage": {"input_tokens": 18695, "output_tokens": 16, "thinking_tokens": 0, "cache_read_tokens": 14364}}));
        assert_eq!((t2.input_tokens, t2.output_tokens, t2.cache_read_tokens, t2.metered), (18695, 16, 14364, true));
        let d = t2.delta_from(&t1);
        assert_eq!((d.input_tokens, d.output_tokens, d.cache_read_tokens, d.calls, t1.delta_from(&t2).input_tokens), (2282, 8, 14364, 1, 16413));
    }

    #[test]
    fn add_sums_counts_and_optional_cost() {
        let mut a = TokenUsage { input_tokens: 1, calls: 1, metered: true, ..Default::default() };
        a.add(&TokenUsage { output_tokens: 2, cost_usd: Some(0.5), calls: 1, ..Default::default() });
        assert_eq!(a.cost_usd, Some(0.5));
        a.add(&TokenUsage { cost_usd: Some(0.25), calls: 1, ..Default::default() });
        assert_eq!((a.input_tokens, a.output_tokens, a.calls, a.cost_usd, a.metered), (1, 2, 3, Some(0.75), true));
        let mut none = TokenUsage::default();
        none.add(&TokenUsage::default());
        assert!(none.cost_usd.is_none() && serde_json::to_value(&none).unwrap().get("cost_usd").is_none());
        let leg: TokenUsage = serde_json::from_value(json!({"input_tokens": 3})).unwrap();
        assert_eq!((leg.input_tokens, leg.metered), (3, false));
    }

    #[test]
    fn ledger_records_ids_only_and_summary_windows_day_files() {
        let (root, today) = (tempfile::tempdir().unwrap(), Local::now().date_naive());
        let u = TokenUsage { input_tokens: 10, output_tokens: 5, metered: true, calls: 1, ..Default::default() };
        let unk = TokenUsage { calls: 1, ..Default::default() };
        let row = |kind, ok, usage| UsageRow {
            kind, domain: "personal", session: Some("s1"), event_id: None, engine: "fast_brain",
            provider: "openai_compatible", model: "m", ok, duration_seconds: None, usage,
        };
        for (k, ok, us) in [("chat", true, &u), ("chat", true, &u), ("triage", true, &unk), ("triage", false, &unk)] {
            record(root.path(), row(k, ok, us));
        }
        let file = ledger_dir(root.path()).join(format!("{}.jsonl", day_str(today)));
        let rows = util::jsonl(&file);
        assert!(rows.len() == 3 && rows[0]["session"] == "s1" && rows[0]["kind"] == "chat" && rows[0].get("text").is_none());
        write_day(root.path(), today - Duration::days(3), &[json!({"kind":"chat","engine":"local_cli","provider":"claude","model":"x","input_tokens":100,"output_tokens":1,"metered":true,"calls":1,"cost_usd":0.1})]);
        write_day(root.path(), today - Duration::days(30), &[json!({"kind":"chat","engine":"local_cli","provider":"claude","model":"x","input_tokens":9999,"metered":true,"calls":1})]);
        let (s1, s7) = (summary_at(root.path(), 1, today), summary_at(root.path(), 7, today));
        assert_eq!((&s1["totals"]["input_tokens"], &s1["totals"]["calls"], &s1["unmetered_calls"], s1["rows"].as_array().unwrap().len()), (&json!(20), &json!(3), &json!(1), 2));
        assert_eq!((&s7["totals"]["input_tokens"], &s7["totals"]["cost_usd"], s7["rows"].as_array().unwrap().len()), (&json!(120), &json!(0.1), 3));
        assert_eq!((&summary_at(root.path(), 90, today)["totals"]["input_tokens"], &summary_at(root.path(), 1000, today)["days"]), (&json!(10119), &json!(90)));
        let ancient = today - Duration::days(KEEP_DAYS as i64 + 5);
        write_day(root.path(), ancient, &[json!({"kind":"chat"})]);
        prune(root.path(), today + Duration::days(1));
        assert!(!ledger_dir(root.path()).join(format!("{}.jsonl", day_str(ancient))).exists() && file.exists());
    }

    #[test]
    fn breakdown_groups_rows_lists_empty_buckets_and_dedups_sessions() {
        let (root, now) = (tempfile::tempdir().unwrap(), fixed_now());
        let today = now.date_naive();
        let base = json!({"kind":"chat","domain":"personal","engine":"local_cli","provider":"claude","model":"opus","input_tokens":10,"output_tokens":2,"cache_read_tokens":100,"cache_write_tokens":1,"metered":true,"calls":1,"session":"s1"});
        let with = |p: Value| { let mut v = base.clone(); for (k, x) in p.as_object().unwrap() { v[k] = x.clone(); } v };
        write_day(root.path(), today, &[
            with(json!({"cost_usd": 0.5})), with(json!({"cost_usd": 0.25})), with(json!({"session": "s2"})),
            with(json!({"model": "haiku", "session": null, "event_id": "om_1"})),
            with(json!({"model": "haiku", "session": null, "event_id": "om_1"})),
            with(json!({"kind": "triage", "metered": false, "input_tokens": 0, "session": null})),
            with(json!({"domain": "company"})),
        ]);
        write_day(root.path(), today - Duration::days(6), std::slice::from_ref(&base));
        write_day(root.path(), today - Duration::days(7), &[base]);
        let b = breakdown_at(root.path(), "7d", now);
        let buckets: Vec<_> = b["buckets"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
        assert_eq!((b["range"].as_str(), b["bucket"].as_str(), buckets.len(), buckets[0], buckets[6]), (Some("7d"), Some("day"), 7, "2026-12-01", "2026-12-07"));
        let rows = b["rows"].as_array().unwrap();
        assert!(rows.len() == 5 && rows.iter().all(|r| r.get("text").is_none() && r.get("at").is_none()));
        let find = |bk, k, d, m| rows.iter().find(|r| r["bucket"] == bk && r["kind"] == k && r["domain"] == d && r["model"] == m).unwrap();
        let opus = find("2026-12-07", "chat", "personal", "opus");
        assert_eq!((&opus["calls"], &opus["input_tokens"], &opus["cache_read_tokens"], opus["cost_usd"].as_f64(), &opus["sessions"]), (&json!(3), &json!(30), &json!(300), Some(0.75), &json!(["s1", "s2"])));
        assert!(find("2026-12-07", "chat", "personal", "haiku")["sessions"] == json!(["om_1"]) && find("2026-12-07", "chat", "personal", "haiku")["cost_usd"].is_null());
        let tr = find("2026-12-07", "triage", "personal", "opus");
        assert_eq!((tr["unmetered_calls"].as_u64(), tr["calls"].as_u64(), &tr["sessions"], &find("2026-12-01", "chat", "personal", "opus")["calls"]), (Some(1), Some(1), &json!([]), &json!(1)));
        let empty = tempfile::tempdir().unwrap();
        let d = breakdown_at(empty.path(), "bogus", now);
        assert_eq!((&d["range"], d["buckets"].as_array().unwrap().len(), &d["rows"], breakdown_at(empty.path(), "90d", now)["buckets"].as_array().unwrap().len()), (&json!("30d"), 30, &json!([]), 90));
    }

    #[test]
    fn breakdown_24h_buckets_by_local_hour() {
        let (root, now) = (tempfile::tempdir().unwrap(), fixed_now());
        let today = now.date_naive();
        let row = |h: i64| json!({"at": (now - Duration::hours(h)).to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
            "kind":"chat","domain":"personal","engine":"fast_brain","provider":"anthropic","model":"m","input_tokens":1,"metered":true,"calls":1});
        write_day(root.path(), today, &[row(0), row(0), row(2)]);
        write_day(root.path(), today - Duration::days(1), &[row(20), row(30), json!({"kind":"chat"})]);
        let b = breakdown_at(root.path(), "24h", now);
        let buckets = b["buckets"].as_array().unwrap();
        assert_eq!((&b["bucket"], buckets.len(), &buckets[0], &buckets[23]), (&json!("hour"), 24, &json!("2026-12-06T11"), &json!("2026-12-07T10")));
        let got: Vec<_> = b["rows"].as_array().unwrap().iter().map(|r| (r["bucket"].as_str().unwrap(), r["calls"].as_u64().unwrap())).collect();
        assert_eq!(got, vec![("2026-12-06T14", 1), ("2026-12-07T08", 1), ("2026-12-07T10", 2)]);
    }
}
