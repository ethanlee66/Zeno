//! `zeno-runtime memory-eval` (§9.1, M6): offline replay of past single-domain triage batches. Builds (or reuses the
//! frozen) fixture from the raw layer (WeChat / Feishu messages via `evidence`, outcomes from `state/decisions.json`
//! and the todo files), then for each sample and variant (`none` / `current` / `dreamed`) renders the live triage
//! prompt with that memory block (`single_shot::replay_prompt`), runs it once through the agy single shot (sequential, the
//! one-shot timeout applies), scores it with `memory::eval` and writes `state/memory/eval/report-<ts>.json`. `dreamed`
//! applies the pending dream / checkup ops to a scratch copy of the memory files; identical prompts reuse the earlier
//! result. Also serves `GET /api/memory/eval` (latest report summary + no-LLM online metrics). Output and reports hold
//! ids, counts and rates only.
use super::single_shot;
use crate::{
    base::{http::Http, usage::{self, UsageRow}, util::{self, Result}},
    data::{evidence, records::evolution::{KIND_MEMORY_UPDATE, OP_PENDING, STATUS_PENDING}, todos::{Todo, Todos}},
    knowledge::memory::{self, eval::{self, Fixture, PendingOps, Sample, SampleScore, Variant, VariantRun}, review::ReviewOp},
    engines::brain::{self, oneshot},
    learning::evolution::{self, registry},
};
use chrono::{Duration, Local, NaiveDate};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, BTreeSet, HashMap}, path::Path};

/// Creators whose pending memory ops form the `dreamed` variant.
const DREAM_CREATORS: &[&str] = &["dream", "checkup"];
const NO_PENDING: &str = "no_pending_ops";

#[derive(Clone, Debug)]
pub struct Options { pub samples: usize, pub domain: Option<String>, pub variants: Vec<Variant>, pub refresh: bool, pub dry_run: bool }

impl Default for Options {
    fn default() -> Self { Self { samples: eval::DEFAULT_SAMPLES, domain: None, variants: Variant::ALL.to_vec(), refresh: false, dry_run: false } }
}

/// `none,current,dreamed` (any subset, order kept; duplicates dropped).
pub fn parse_variants(raw: &str) -> Result<Vec<Variant>> {
    let mut out = vec![];
    for part in raw.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let v = Variant::parse(part).ok_or_else(|| format!("未知变体 {part}（可选 none / current / dreamed）"))?;
        if !out.contains(&v) { out.push(v); }
    }
    if out.is_empty() { return Err("--variants 不能为空".into()); }
    Ok(out)
}

/// A fresh fixture from the raw layer of the last `LOOKBACK_DAYS` days (all domains; selection happens per run).
pub fn collect_fixture(root: &Path, today: NaiveDate) -> Result<Fixture> {
    let store = Todos::new(root);
    let reg = store.registry()?;
    let since = today - Duration::days(eval::LOOKBACK_DAYS);
    let messages: Vec<_> = reg.domains.iter().flat_map(|d| evidence::messages_for_domain_since(root, &d.id, since)).collect();
    let todos: Vec<Todo> = reg.domains.iter().flat_map(|d| store.list(&d.id, true).unwrap_or_default()).collect();
    let outcomes = eval::outcomes(&reg, &store.decision_history()?, &todos);
    Ok(eval::build_fixture(&messages, &outcomes, eval::MAX_SAMPLES, &today.format("%Y-%m-%d").to_string()))
}

/// Pending ops of intact pending dream / checkup proposals on the given domains.
fn pending_dream_ops(root: &Path, domains: &BTreeSet<String>) -> Vec<PendingOps> {
    evolution::list_all(root, Some(STATUS_PENDING)).into_iter()
        .filter(|p| p.kind == KIND_MEMORY_UPDATE && p.target == "domain_memory" && DREAM_CREATORS.contains(&p.created_by.as_str()))
        .filter(|p| domains.contains(&p.scope) && registry::intact(p))
        .map(|p| PendingOps {
            ops: p.ops.iter().filter(|o| o.status == OP_PENDING)
                .filter_map(|o| serde_json::from_value::<ReviewOp>(o.payload.clone()).ok().map(|r| (o.id.clone(), r))).collect(),
            scope: p.scope, target: p.target, section: p.section_or_skill,
        }).collect()
}

/// One sample's prompt for one variant.
struct Planned { memory_chars: usize, prompt: String }

fn plan(root: &Path, labels: &BTreeMap<String, String>, s: &Sample, memory: Option<String>) -> Planned {
    let label = labels.get(&s.domain).map_or(s.domain.as_str(), String::as_str);
    Planned { memory_chars: memory.as_deref().map_or(0, |m| m.chars().count()), prompt: single_shot::replay_prompt(root, &s.domain, label, &s.day, &s.messages, memory.as_deref()) }
}

fn render_dry_run(name: &str, frozen: bool, f: &Fixture, samples: &[Sample], opts: &Options, plans: &[(Variant, Option<Vec<Planned>>)], dreamed: Option<(usize, usize)>) -> String {
    let st = &f.stats;
    let mut out = format!(
        "记忆评测 dry-run（不调用模型，不写文件）\nfixture：{name}（{}）日期 {} · 结局 {}（匹配 {}，跨域未用 {}）· 候选窗口 {} · fixture 样本 {}\n本次样本 {}（--samples {}{}）\n",
        if frozen { "已冻结，复用" } else { "新建" }, f.date, st.outcomes, st.matched, st.domain_mismatch, st.candidates, f.samples.len(),
        samples.len(), opts.samples, opts.domain.as_deref().map(|d| format!(", --domain {d}")).unwrap_or_default(),
    );
    let mut by: BTreeMap<&str, [usize; 6]> = BTreeMap::new();
    for s in samples {
        let e = by.entry(s.domain.as_str()).or_default();
        let sc = SampleScore::base(s, 0, 0);
        for (i, n) in [1, s.messages.len(), sc.explicit_total, sc.implicit_total, sc.rejected_total, s.expected.later_ids.len()].into_iter().enumerate() { e[i] += n; }
    }
    out.push_str("域 | 样本 | 消息 | 批准(拍板) | 批准(待办) | 驳回 | 延后\n");
    for (d, c) in &by { out.push_str(&format!("{d} | {} | {} | {} | {} | {} | {}\n", c[0], c[1], c[2], c[3], c[4], c[5])); }
    out.push_str("变体 | 域 | 记忆字数 均/最大 | 提示字数 均/最大\n");
    for (v, planned) in plans {
        let Some(planned) = planned else { out.push_str(&format!("{} | 跳过：无待审整理/体检 op\n", v.as_str())); continue };
        let mut per: BTreeMap<&str, Vec<&Planned>> = BTreeMap::new();
        for (s, p) in samples.iter().zip(planned) { per.entry(s.domain.as_str()).or_default().push(p); }
        for (d, ps) in per {
            let n = ps.len().max(1);
            let (mem, prompt) = (ps.iter().map(|p| p.memory_chars).collect::<Vec<_>>(), ps.iter().map(|p| p.prompt.chars().count()).collect::<Vec<_>>());
            out.push_str(&format!("{} | {d} | {}/{} | {}/{}\n", v.as_str(), mem.iter().sum::<usize>() / n, mem.iter().max().unwrap_or(&0), prompt.iter().sum::<usize>() / n, prompt.iter().max().unwrap_or(&0)));
        }
    }
    if let Some((ops, applied)) = dreamed { out.push_str(&format!("dreamed：待审整理/体检 op {ops} 条，沙箱中成功应用 {applied} 条（真实记忆文件未改动）\n")); }
    out
}

/// Runs the evaluation with an injected model callback `(domain, prompt) -> text` (never called in `dry_run`).
/// Returns the CLI text. Writes the fixture (when new and not a dry run) and the report.
pub fn run_with(root: &Path, opts: &Options, model: &str, llm: &mut dyn FnMut(&str, &str) -> Result<String>) -> Result<String> {
    if opts.samples == 0 || opts.samples > eval::MAX_SAMPLES { return Err(format!("--samples 必须在 1..={} 之间", eval::MAX_SAMPLES)); }
    let store = Todos::new(root);
    let reg = store.registry()?;
    let domain = opts.domain.as_deref().map(|d| store.lookup(d)?.ok_or_else(|| format!("未知域：{d}"))).transpose()?;
    let labels: BTreeMap<String, String> = reg.domains.iter().map(|d| (d.id.clone(), d.label.clone())).collect();
    let today = Local::now().date_naive();
    let (name, fixture, frozen) = match eval::latest_fixture(root).filter(|_| !opts.refresh) {
        Some((n, f)) => (n, f, true),
        None => {
            let f = collect_fixture(root, today)?;
            let n = if opts.dry_run { "（未写入：dry-run）".to_string() } else { eval::save_fixture(root, &f)? };
            (n, f, false)
        }
    };
    let samples = eval::select(&fixture, domain.as_deref(), opts.samples);
    let sample_domains: BTreeSet<String> = samples.iter().map(|s| s.domain.clone()).collect();
    let sandbox = if opts.variants.contains(&Variant::Dreamed) { eval::memory_sandbox(root, &pending_dream_ops(root, &sample_domains))? } else { None };
    let plans: Vec<(Variant, Option<Vec<Planned>>)> = opts.variants.iter().map(|&v| {
        let memory = |s: &Sample| match v {
            Variant::None => Some(None),
            Variant::Current => Some(Some(memory::inject_triage(root, &s.domain, &eval::query_of(s)))),
            Variant::Dreamed => sandbox.as_ref().map(|sb| Some(sb.inject_triage(&s.domain, &eval::query_of(s)))),
        };
        let planned: Option<Vec<Planned>> = samples.iter().map(|s| memory(s).map(|m| plan(root, &labels, s, m))).collect();
        (v, planned)
    }).collect();
    let dreamed = sandbox.as_ref().map(|sb| (sb.ops, sb.applied));
    if opts.dry_run { return Ok(render_dry_run(&name, frozen, &fixture, &samples, opts, &plans, dreamed)); }
    if samples.is_empty() { return Err("fixture 中没有符合条件的样本（可加 --refresh 重新固化，或换 --domain）".into()); }

    let mut cache: HashMap<String, SampleScore> = HashMap::new();
    let mut runs = vec![];
    for (v, planned) in plans {
        let Some(planned) = planned else { runs.push(VariantRun { variant: Some(v), skipped: Some(NO_PENDING.into()), scores: vec![] }); continue };
        let mut scores = vec![];
        for (s, p) in samples.iter().zip(planned) {
            let key = util::sha256(&p.prompt, 16);
            if let Some(hit) = cache.get(&key) { scores.push(SampleScore { reused: true, ..hit.clone() }); continue; }
            let prompt_chars = p.prompt.chars().count();
            let sc = match llm(&s.domain, &p.prompt) {
                Ok(text) => eval::score(s, &text, p.memory_chars, prompt_chars),
                Err(e) if e.starts_with(oneshot::UNSUPPORTED) => return Err(e),
                Err(_) => SampleScore::failed(s, p.memory_chars, prompt_chars, "llm_error"),
            };
            cache.insert(key, sc.clone());
            scores.push(sc);
        }
        runs.push(VariantRun { variant: Some(v), skipped: None, scores });
    }
    let mut report = eval::build_report(&samples, &runs, &name, &fixture.date, domain.as_deref(), model);
    report.dreamed_ops = dreamed;
    let file = eval::save_report(root, &report)?;
    Ok(eval::render_report(&report, &file))
}

/// CLI entry: the brain's sandboxed Text single shot at the triage effort, with usage accounting (`memory_eval`).
pub fn run(root: &Path, opts: &Options) -> Result<String> {
    if opts.dry_run { return run_with(root, opts, "dry-run", &mut |_, _| Err("dry-run".into())); }
    let (_, cfg) = brain::load(root, &util::read_json(&root.join("config/events.json")))?;
    if !oneshot::supported(root, &cfg, oneshot::Need::Text) {
        return Err(format!("{}: 评测需要可沙箱单发的大脑（当前 {} / {}）：切换到 claude / codex / agy，或开启 Fast Brain 单发兜底", oneshot::UNSUPPORTED, cfg.mode, cfg.provider));
    }
    let effort = single_shot::effective_effort(&cfg);
    let label = format!("{} · {effort}", cfg.model);
    run_with(root, opts, &label, &mut |domain, prompt| {
        let res = oneshot::single(root, &cfg, prompt, &effort, oneshot::Session::Off)?;
        let model = if res.resolved_model.is_empty() { cfg.model.clone() } else { res.resolved_model.clone() };
        let (engine, provider) = oneshot::usage_identity(&res, &cfg);
        usage::record(root, UsageRow {
            kind: "memory_eval", domain, session: None, event_id: None, engine, provider,
            model: &model, ok: res.ok, duration_seconds: Some(res.duration_seconds), usage: &res.usage,
        });
        oneshot::text_of(res)
    })
}

/// `GET /api/memory/eval`: the latest report (without per-sample rows), the frozen fixture's counts and the weekly
/// online metrics.
pub fn eval_api(root: &Path) -> Result<Http> {
    let report = eval::latest_report(root).map(|(file, r)| {
        let mut v = serde_json::to_value(&r).unwrap_or(Value::Null);
        if let Some(m) = v.as_object_mut() { m.remove("rows"); m.insert("file".into(), json!(file)); }
        v
    });
    let fixture = eval::latest_fixture(root).map(|(file, f)| {
        let mut per: BTreeMap<String, usize> = BTreeMap::new();
        for s in &f.samples { *per.entry(s.domain.clone()).or_default() += 1; }
        json!({"file": file, "date": f.date, "samples": f.samples.len(), "domains": per, "stats": f.stats})
    });
    let proposals: Vec<eval::ProposalStat> = evolution::list_all(root, None).into_iter().map(|p| eval::ProposalStat {
        memory: p.kind == KIND_MEMORY_UPDATE, created_by: p.created_by, status: p.status, created_at: p.created_at,
    }).collect();
    let online = eval::online_metrics(root, &proposals, Local::now().date_naive());
    Ok((200, json!({"ok": true, "report": report, "fixture": fixture, "online": online})))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        data::evidence::tests::fixture as ev_fixture,
        knowledge::memory::{EvidenceRef, FactKind, MemoryOp, Origin},
    };

    /// Work messages around an approved and a rejected outcome, two days ago (inside the lookback).
    fn eval_root() -> tempfile::TempDir {
        let root = ev_fixture();
        let r = root.path();
        let day = Local::now() - Duration::days(2);
        let ts = |min: i64| (day + Duration::minutes(min)).to_rfc3339();
        util::append_jsonl(&r.join(format!("inbox/wechat/processed-{}.jsonl", day.format("%Y-%m-%d"))), &[
            json!({"id": "wx3:e1", "domain": "work", "direction": "in", "at_me": true, "chat_name": "研发群", "chat_type": "group", "sender": "王五", "timestamp": ts(0), "content": "@我 明天前确认接口方案"}),
            json!({"id": "wx3:e2", "domain": "work", "direction": "in", "chat_name": "研发群", "chat_type": "group", "sender": "赵六", "timestamp": ts(5), "content": "周报自动发群吧"}),
            json!({"id": "wx3:e3", "domain": "personal", "direction": "in", "timestamp": ts(6), "content": "私人消息"}),
        ]).unwrap();
        util::write_json(&r.join("state/decisions.json"), &json!({
            day.format("%Y-%m-%d").to_string(): {"wx3:e1": {"decision": "approved", "title": "确认接口方案", "domain": "work"}, "wx3:e2": {"decision": "rejected", "title": "周报自动发群", "domain": "work"}},
        })).unwrap();
        util::atomic_write(&r.join("memory/domains/work.md"), "# Work 记忆\n\n## 偏好与规则\n\n- 周报不自动发群 `mem:0a0a0a0a` `kind:rule` `by:owner`\n".as_bytes()).unwrap();
        root
    }

    fn opts(variants: &[Variant], dry: bool) -> Options { Options { samples: 5, variants: variants.to_vec(), dry_run: dry, ..Default::default() } }
    fn eval_files(r: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(r.join("state/memory/eval")).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    #[test]
    fn variants_parse_and_dry_run_never_calls_the_model_or_writes() {
        assert_eq!(parse_variants("current, none,current").unwrap(), vec![Variant::Current, Variant::None]);
        assert!(parse_variants("none,bogus").is_err() && parse_variants(" , ").is_err());
        let root = eval_root();
        let r = root.path();
        let out = run_with(r, &opts(&Variant::ALL, true), "m", &mut |_, _| panic!("dry-run must not call the model")).unwrap();
        assert!(out.contains("dry-run") && out.contains("work | 1 | 2 | 1 | 0 | 1 | 0"), "{out}");
        assert!(out.contains("none | work | 0/0") && out.contains("dreamed | 跳过"), "{out}");
        assert!(!out.contains("接口方案") && !out.contains("周报"), "no message text in the output");
        assert!(eval_files(r).is_empty(), "dry-run writes nothing");
        assert!(run_with(r, &Options { samples: 51, ..opts(&Variant::ALL, true) }, "m", &mut |_, _| unreachable!()).is_err());
        assert!(run_with(r, &Options { domain: Some("mars".into()), ..opts(&Variant::ALL, true) }, "m", &mut |_, _| unreachable!()).is_err());
        // The CLI entry's dry run needs no brain config.
        assert!(run(r, &opts(&[Variant::None], true)).unwrap().contains("dry-run"));
    }

    #[test]
    fn full_run_freezes_fixture_scores_variants_and_reuses_identical_prompts() {
        let root = eval_root();
        let r = root.path();
        let mut prompts: Vec<(String, String)> = vec![];
        let mut llm = |d: &str, p: &str| -> Result<String> {
            prompts.push((d.into(), p.into()));
            // Without memory the model re-proposes the rejected item; with the rule it does not.
            Ok(if p.contains("[域记忆]") { r#"{"adds":[{"title":"确认接口方案","sec":"triage","msg":1}]}"# } else { r#"{"adds":[{"title":"确认接口方案","sec":"triage","msg":1},{"title":"周报","msg":2}]}"# }.into())
        };
        let out = run_with(r, &opts(&Variant::ALL, false), "m", &mut llm).unwrap();
        assert_eq!(prompts.len(), 2, "none + current; dreamed skipped without pending ops");
        let day = eval::latest_fixture(r).unwrap().1.samples[0].day.clone();
        assert_eq!(day.len(), 10);
        assert!(prompts.iter().all(|(d, p)| d == "work" && !p.contains("私人消息") && !p.contains("[近期拍板") && p.contains(&format!("今日 {day}）"))));
        assert!(prompts[1].1.contains("[域记忆]\n- 周报不自动发群") && !prompts[0].1.contains("[域记忆]"));
        assert!(out.contains("[dreamed] 跳过") && out.contains("Δ vs none：复提 -1"), "{out}");
        let files = eval_files(r);
        assert!(files.len() == 2 && files[0].starts_with("fixtures-") && files[1].starts_with("report-"), "{files:?}");
        let (_, rep) = eval::latest_report(r).unwrap();
        let cur = rep.variants.iter().find(|v| v.variant == "current").unwrap();
        assert_eq!((cur.overall.reproposals, cur.overall.recall, cur.delta_vs_none.as_ref().unwrap().reproposals), (0, 1.0, -1));
        assert_eq!((cur.overall.explicit_total, cur.overall.recall_explicit, cur.overall.implicit_total), (1, 1.0, 0), "decision-backed approval");
        let raw = util::read_text(&r.join("state/memory/eval").join(&files[1])).unwrap();
        assert!(!raw.contains("接口方案") && !raw.contains("周报"), "reports hold no text");

        // A pending dream op makes `dreamed` run; `none` is reused from the identical prompt (frozen fixture reused).
        let op = ReviewOp { op: MemoryOp::Append { kind: FactKind::Person, text: "王五负责接口方案".into(), until: None, evidence: vec![EvidenceRef { src_id: "wx3:e1".into(), excerpt: String::new() }] }, by: Some(Origin::Inbound) };
        evolution::submit_memory_ops(r, "work", "domain_memory", "", "t", "r", "dream", &[op], None).unwrap();
        let before = memory::read_domain_raw(r, "work");
        let mut calls = 0;
        let out = run_with(r, &opts(&[Variant::None, Variant::Dreamed], false), "m", &mut |_, p| { calls += 1; assert!(p.contains("王五负责接口方案") || !p.contains("[域记忆]")); Ok("not json".into()) }).unwrap();
        assert_eq!(calls, 2);
        assert!(out.contains("沙箱中成功应用 1 条") && out.contains("非法JSON 100%"), "{out}");
        assert_eq!(memory::read_domain_raw(r, "work"), before, "real memory untouched");
        assert_eq!(eval_files(r).iter().filter(|f| f.starts_with("fixtures-")).count(), 1, "fixture reused");
        let mut n = 0;
        run_with(r, &opts(&[Variant::None, Variant::None], false), "m", &mut |_, _| { n += 1; Ok("{}".into()) }).unwrap();
        assert_eq!(n, 1);
        let rerun = run_with(r, &opts(&[Variant::None, Variant::Current], false), "m", &mut |_, _| Err("boom".into())).unwrap();
        assert!(rerun.contains("失败 1"), "{rerun}");
        assert!(run_with(r, &opts(&[Variant::None], false), "m", &mut |_, _| Err(format!("{}: x", oneshot::UNSUPPORTED))).is_err());

        let (code, body) = eval_api(r).unwrap();
        assert_eq!(code, 200);
        assert!(body["report"]["variants"].is_array() && body["report"].get("rows").is_none() && body["report"]["file"].as_str().is_some_and(|f| f.starts_with("report-")));
        assert_eq!((body["fixture"]["samples"].as_u64(), body["fixture"]["domains"]["work"].as_u64()), (Some(1), Some(1)));
        assert!(body["online"]["weeks"].as_array().is_some_and(|w| w.len() == 8) && body["online"]["weeks"][0]["proposals"]["dream"]["pending"] == 1);
    }
}
