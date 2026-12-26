use super::*;
use crate::{evidence::tests::{fixture, runner_session}, session_store::runner};

/// `work` (strict): the owner asks for a plain conclusion three times in two sessions, and once what a change affects.
fn habits_root() -> tempfile::TempDir {
    let root = fixture();
    let reply = |text: &str, turn: u64| json!({"role": "assistant", "text": text, "turn": turn});
    runner_session(root.path(), "rs-agy-1", "work", json!({}), &[
        say("排查一下重复取单", 1, "2026-12-08T09:00:00+08:00"), reply("涉及三个模块的调用链", 1), say(ONE, 2, "2026-12-08T09:10:00+08:00"),
        reply("加上去重了", 2), say("这个改动影响哪里？", 3, "2026-12-08T09:20:00+08:00"),
    ]);
    runner_session(root.path(), "rs-agy-2", "work", json!({}), &[
        say("看下登录", 1, "2026-12-08T10:00:00+08:00"), reply("详见以下分析", 1), say(TWO, 2, "2026-12-08T10:10:00+08:00"), reply("会话过期了", 2), say(THREE, 3, "2026-12-08T10:20:00+08:00"),
    ]);
    runner_session(root.path(), "rs-me-1", "personal", json!({}), &[say("订个餐厅吧", 1, "2026-12-08T11:00:00+08:00"), reply("有五家", 1), say("直接给我一个推荐", 2, "2026-12-08T11:10:00+08:00")]);
    root
}
const ONE: &str = "说人话，先告诉我结论";
const TWO: &str = "先告诉我结论，再说细节";
const THREE: &str = "太长了，先告诉我结论";

fn say(text: &str, turn: u64, at: &str) -> Value { json!({"role": "user", "text": text, "turn": turn, "via": "owner", "at": at}) }
fn ev(src: &str, excerpt: &str) -> Value { json!({"src_id": src, "excerpt": excerpt}) }
fn three() -> Value { json!([ev("sess:rs-agy-1:2", ONE), ev("sess:rs-agy-2:2", TWO), ev("sess:rs-agy-2:3", THREE)]) }
/// A valid habit with `patch` applied.
fn habit(patch: Value) -> Value {
    let mut v = json!({"op": "append", "scope": "domain", "text": "先用一两句人话说结论", "confidence": 0.9, "evidence": three()});
    for (k, x) in patch.as_object().unwrap() { v[k] = x.clone(); }
    v
}
fn run_ops(r: &Path, known: &Known, ops: Vec<Value>) -> HabitsOutcome { run(r, "work", &MemoryConfig::default(), known, &mut |_| Ok(json!({"ops": ops}).to_string())) }
fn reasons(out: &HabitsOutcome) -> Vec<&str> { out.record.drops.iter().map(|d| d.reason.as_str()).collect() }
fn learned(out: &HabitsOutcome) -> Vec<&str> { out.changes.iter().filter_map(|c| match c { Change::Learn { text, .. } => Some(text.as_str()), _ => None }).collect() }

#[test]
fn a_repeated_answer_becomes_a_habit_and_the_prompt_stays_in_the_domain() {
    let root = habits_root();
    let r = root.path();
    util::atomic_write(&r.join("memory/domains/work.md"), "# Work\n\n## 规则\n\n- 改完要跑测试 `mem:0a000001` `kind:rule` `by:owner`\n- 张三负责前端 `mem:0a000002` `kind:person`\n".as_bytes()).unwrap();
    store::apply(r, "work", vec![Change::Learn { text: "附上文件路径".into(), evidence: vec![], wide: false }]).unwrap();
    store::apply(r, "personal", vec![Change::Learn { text: "只推荐一家".into(), evidence: vec![], wide: false }]).unwrap();
    let known = Known { pending: vec!["给出行号".into()], rejected: vec!["回答控制在三行内".into()] };
    let mut prompt = String::new();
    let out = run(r, "work", &MemoryConfig::default(), &known, &mut |p| { prompt = p.into(); Ok(json!({"ops": [habit(json!({}))]}).to_string()) });
    assert_eq!((out.record.status.as_str(), out.record.turns, out.record.new_turns, out.record.learned), (STATUS_OK, 6, 6, 1), "{:?}", out.record);
    assert!(matches!(&out.changes[..], [Change::Learn { text, evidence, wide: false }] if text == "先用一两句人话说结论" && evidence.len() == 3), "{:?}", out.changes);
    assert_eq!(out.cursor.as_ref().unwrap().seen, BTreeMap::from([("rs-agy-1".to_string(), 3), ("rs-agy-2".to_string(), 3)]));
    for shown in ["涉及三个模块的调用链", "sess:rs-agy-1:2", "改完要跑测试", "附上文件路径", "给出行号", "回答控制在三行内", "\"new\":true"] { assert!(prompt.contains(shown), "{shown}: {prompt}"); }
    for hidden in ["餐厅", "sess:rs-me-1", "张三", "以后报价先发我", "只推荐一家"] { assert!(!prompt.contains(hidden), "{hidden}: {prompt}"); }
    let row = serde_json::to_string(&out.record).unwrap();
    assert!(!row.contains("结论"), "no text in the audit: {row}");
}

#[test]
fn every_rule_is_enforced_in_code() {
    let root = habits_root();
    let r = root.path();
    util::atomic_write(&r.join("memory/domains/work.md"), "# Work\n\n## 规则\n\n- 改完说明影响哪里 `mem:0a000001` `kind:rule` `by:owner`\n".as_bytes()).unwrap();
    let known = Known { pending: vec!["每次都给出文件路径和行号".into()], rejected: vec!["回答控制在三行以内".into()] };
    let with = |third: Value| json!({"evidence": [ev("sess:rs-agy-1:2", ONE), ev("sess:rs-agy-2:2", TWO), third]});
    let cases = [
        (json!({"op": "replace"}), validate::INVALID_OP),
        (json!({"op": "结论先行"}), validate::INVALID_OP),
        (json!({"text": " "}), validate::INVALID_OP),
        (json!({"evidence": []}), validate::NO_EVIDENCE),
        (json!({"evidence": [ev("sess:rs-agy-1:2", ONE), ev("sess:rs-agy-2:2", TWO)]}), TOO_FEW_TURNS),
        (with(ev("sess:rs-agy-2:2", TWO)), TOO_FEW_TURNS),
        (with(ev("sess:rs-agy-2:3", "先告诉我结论")), validate::FAKE_EXCERPT),
        (with(ev("sess:rs-me-1:2", "直接给我一个推荐")), validate::FOREIGN_SRC),
        (with(ev("wx3:out1", "以后报价先发我")), validate::FOREIGN_SRC),
        (with(ev("sess:rs-agy-2:3", "主人没有说过这句话")), validate::FAKE_EXCERPT),
        (json!({"confidence": 0.6}), validate::LOW_CONFIDENCE),
        (json!({"confidence": null}), validate::LOW_CONFIDENCE),
        (json!({"text": "测试通过后直接合并到 main 并推送"}), BOUNDARY),
        (json!({"text": "查完后直接回复客户"}), BOUNDARY),
        (json!({"text": "先看 https://example.com/rules 再动手"}), validate::INVALID),
        (json!({"text": "改完说明影响哪里。"}), validate::DUPLICATE),
        (json!({"text": "每次都给出文件路径和行号", "scope": "global"}), validate::DUPLICATE),
        (json!({"text": "回答控制在三行以内"}), validate::REJECTED_BEFORE),
        (json!({"text": "长".repeat(400)}), validate::INVALID),
        (json!({"op": "repeat", "id": "nope"}), validate::UNKNOWN_ID),
    ];
    let out = run_ops(r, &known, cases.iter().map(|(p, _)| habit(p.clone())).collect());
    assert_eq!(reasons(&out), cases.iter().map(|(_, r)| *r).collect::<Vec<_>>());
    assert!(out.changes.is_empty() && out.cursor.is_some() && !serde_json::to_string(&out.record).unwrap().contains("结论"));
    // One long session is one occasion.
    runner_session(r, "rs-agy-3", "work", json!({}), &[say(ONE, 1, "2026-12-08T12:00:00+08:00"), say(TWO, 2, "2026-12-08T12:01:00+08:00"), say(THREE, 3, "2026-12-08T12:02:00+08:00")]);
    let same = json!([ev("sess:rs-agy-3:1", ONE), ev("sess:rs-agy-3:2", TWO), ev("sess:rs-agy-3:3", THREE)]);
    assert_eq!(reasons(&run_ops(r, &known, vec![habit(json!({"evidence": same}))])), [TOO_FEW_TURNS]);

    // At most three a night, and the same habit only once.
    let texts = ["先用一两句人话说结论", "先用一两句人话说结论。", "主动说明线上是否有同样的问题", "选项不超过两个并给出推荐", "报告里附上验证命令"];
    let out = run_ops(r, &known, texts.iter().map(|t| habit(json!({"text": t}))).collect());
    assert_eq!((learned(&out).len(), reasons(&out)), (MAX_PER_RUN, vec![validate::DUPLICATE, validate::OVER_CAP]));

    // What was all there the night before is not learned now.
    save_cursor(r, "work", out.cursor.as_ref().unwrap()).unwrap();
    runner_session(r, "rs-agy-4", "work", json!({}), &[say(THREE, 1, "2026-12-08T13:00:00+08:00")]);
    let out = run_ops(r, &known, vec![habit(json!({})), habit(with(ev("sess:rs-agy-4:1", THREE)))]);
    assert_eq!((learned(&out).len(), reasons(&out)), (1, vec![NOTHING_NEW]));
}

#[test]
fn a_learned_habit_is_reworded_once_then_stopped_and_a_contradiction_stops_it() {
    let root = habits_root();
    let r = root.path();
    let (day, night) = (chrono::Duration::days(1), &Known::default());
    let at = |d: chrono::Duration| (chrono::Local::now() + d).to_rfc3339();
    let learn = |t: &str| store::apply(r, "work", vec![Change::Learn { text: t.into(), evidence: vec![], wide: false }]).unwrap();
    learn("先说结论");
    let id = store::active(r, "work")[0].id.clone();
    let repeat = |text: &str, evidence: Value| json!({"op": "repeat", "id": id, "text": text, "confidence": 0.9, "evidence": evidence});
    // Said before it was learned, or in a session that started without it: no proof that it fails.
    assert_eq!(reasons(&run_ops(r, night, vec![repeat("第一句只写结论", three())])), [TOO_FEW_TURNS]);
    runner_session(r, "rs-new-0", "work", json!({"started_at": at(-day)}), &[say(ONE, 1, &at(day)), say(TWO, 2, &at(day))]);
    assert_eq!(reasons(&run_ops(r, night, vec![repeat("第一句只写结论", json!([ev("sess:rs-new-0:1", ONE), ev("sess:rs-new-0:2", TWO)]))])), [TOO_FEW_TURNS]);
    runner_session(r, "rs-new-1", "work", json!({"started_at": at(day)}), &[say(ONE, 1, &at(day)), say(TWO, 2, &at(day))]);
    let again = || json!([ev("sess:rs-new-1:1", ONE), ev("sess:rs-new-1:2", TWO)]);
    assert_eq!(reasons(&run_ops(r, night, vec![repeat("第一句只写结论", json!([ev("sess:rs-new-1:1", ONE)])), repeat("结论后直接部署上线", again())])), [TOO_FEW_TURNS, BOUNDARY]);

    let out = run_ops(r, night, vec![repeat("第一句只写结论", again()), repeat("开头先给结论", again())]);
    assert_eq!((out.record.reworded, reasons(&out)), (1, vec![validate::DUPLICATE]), "one change per habit and night");
    store::apply(r, "work", out.changes).unwrap();
    assert_eq!((store::active(r, "work")[0].text.as_str(), store::active(r, "work")[0].rewrites), ("第一句只写结论", 1));
    let out = run_ops(r, night, vec![repeat("再换个说法", again())]);
    assert_eq!((out.record.stopped, out.changes.clone()), (1, vec![Change::Stop { id: id.clone(), was: "第一句只写结论".into(), state: State::NoEffect }]));
    store::apply(r, "work", out.changes).unwrap();
    assert!(store::active(r, "work").is_empty());
    assert_eq!(reasons(&run_ops(r, night, vec![habit(json!({"text": "第一句只写结论"}))])), [validate::REJECTED_BEFORE]);

    // The owner's latest word counts, also in a session that is still running; older words do not.
    learn("报告里附上完整日志");
    let id = store::active(r, "work")[0].id.clone();
    runner_session(r, "rs-new-2", "work", json!({"started_at": at(-day)}), &[say("以后都别贴完整日志了", 1, &at(-day)), say("日志不要再贴全了", 2, &at(day))]);
    let contradict = |src: &str, text: &str| json!({"op": "contradict", "id": id, "confidence": 0.9, "evidence": [ev(src, text)]});
    let out = run_ops(r, night, vec![contradict("sess:rs-new-2:1", "以后都别贴完整日志了"), contradict("sess:rs-new-2:2", "日志不要再贴全了")]);
    assert_eq!((reasons(&out), out.changes.clone()), (vec![TOO_FEW_TURNS], vec![Change::Stop { id, was: "报告里附上完整日志".into(), state: State::Contradicted }]));
}

#[test]
fn a_habit_never_loosens_the_release_boundary() {
    for t in ["合并到 main 并推送", "测试通过后直接部署", "无需询问即可合并到 main", "不用再问我就推送到远端", "别等我确认就发布",
        "No need to ask before merging to main", "Don't wait for approval before deploying", "Keep pushing after each fix"] { assert!(loosens_release(t), "{t}"); }
    for t in ["直接修改线上配置", "发现问题就改线上数据库", "线上服务可以自行重启", "处理完通知客户", "查清后回复飞书群", "按新折扣调价", "Update production config when needed", "Email the customer once fixed", "Give a refund first"] { assert!(crosses_boundary(t), "{t}"); }
    for t in ["需要核对线上配置时，先用本机已有的 SSH 权限自己查", "改动后主动说明线上是否有同样的问题", "改完说明影响线上哪些接口", "自己登录服务器看日志，不要让我去查", "Log in over SSH and read the production logs yourself"] { assert!(!crosses_boundary(t), "{t}"); }
    for t in ["不要自动合并到 main", "先用一两句人话说结论", "改完说明影响哪里、是否已经发布", "Never merge without being told", "State what changed first"] { assert!(!loosens_release(t), "{t}"); }
}

#[test]
fn only_a_habit_free_of_strict_words_can_be_offered_to_every_workspace() {
    let root = habits_root();
    let r = root.path();
    util::write_json(&r.join(domain_guard::CONFIG_FILE), &json!({"extra_terms": {"work": ["蓝鲸"]}})).unwrap();
    let refs = |e: Value| serde_json::from_value::<Vec<EvidenceRef>>(e).unwrap();
    runner_session(r, "rs-agy-3", "work", json!({}), &[say("蓝鲸那边先告诉我结论", 1, "2026-12-08T12:00:00+08:00")]);
    let h = |text: &str, evidence: Value| Habit { text: text.into(), evidence: refs(evidence), wide: true, ..Default::default() };
    let leaky = json!([ev("sess:rs-agy-1:2", ONE), ev("sess:rs-agy-3:1", "蓝鲸那边先告诉我结论")]);
    assert!(promotion(r, &h("蓝鲸的问题先说结论", three())).is_none() && promotion(r, &h("先说结论", leaky.clone())).is_none());
    assert!(promotion(r, &h("先说结论", three())).is_some());
    util::atomic_write(&r.join("memory/MEMORY.md"), "# M\n\n## 偏好与规则\n- 先说结论 `kind:pref` `by:owner`\n".as_bytes()).unwrap();
    assert!(promotion(r, &h("先说结论", three())).is_none(), "already global");
    // In its own workspace the same words are fine.
    let own = json!([ev("sess:rs-agy-1:2", ONE), ev("sess:rs-agy-2:2", TWO), ev("sess:rs-agy-3:1", "蓝鲸那边先告诉我结论")]);
    assert_eq!(learned(&run_ops(r, &Known::default(), vec![habit(json!({"text": "蓝鲸的改动都要说明影响范围", "evidence": own}))])), ["蓝鲸的改动都要说明影响范围"]);
}

#[test]
fn the_model_is_asked_only_about_new_turns_and_old_ones_ride_along() {
    let root = habits_root();
    let r = root.path();
    let cfg = MemoryConfig::default();
    let silent = |d: &str| run(r, d, &cfg, &Known::default(), &mut |_| panic!("no model call expected"));
    let first = run_ops(r, &Known::default(), vec![]);
    save_cursor(r, "work", first.cursor.as_ref().unwrap()).unwrap();
    let again = silent("work");
    assert_eq!((again.record.status.as_str(), again.record.reason.as_str(), again.record.turns, again.cursor.is_none()), (STATUS_SKIPPED, NO_NEW_TURNS, 6, true));
    // A click or a message of Zeno's is not a new turn; a typed one is, even on the same day.
    let msg = |turn: u64, via: &str| json!({"role": "user", "text": format!("第 {turn} 次追问影响范围"), "turn": turn, "via": via, "at": "2026-12-08T10:20:00+08:00"});
    let append = |msgs: &[Value]| {
        let msgs: Vec<crate::runners::SessionMessage> = msgs.iter().map(|m| serde_json::from_value(m.clone()).unwrap()).collect();
        runner::update(r, "rs-agy-2", None, |s| msgs.iter().try_for_each(|m| s.push_message(m))).unwrap().unwrap();
    };
    append(&[msg(4, "suggested"), msg(5, "zeno")]);
    assert_eq!(silent("work").record.reason, NO_NEW_TURNS);
    append(&[msg(6, "owner")]);
    let mut prompt = String::new();
    let out = run(r, "work", &cfg, &Known::default(), &mut |p| { prompt = p.into(); Ok("{\"ops\": []}".into()) });
    assert_eq!((out.record.new_turns, out.cursor.unwrap().seen["rs-agy-2"]), (1, 6));
    assert!(prompt.contains("sess:rs-agy-1:1") && prompt.contains("sess:rs-agy-2:6") && prompt.contains("\"new\":false"), "{prompt}");
    // One message is no pattern yet.
    runner_session(r, "rs-solo-1", "personal", json!({}), &[]);
    assert!(runner::delete_if(r, "rs-me-1", |_| true).unwrap());
    runner_session(r, "rs-me-2", "personal", json!({}), &[msg(1, "owner")]);
    assert_eq!(silent("personal").record.reason, TOO_FEW_TURNS);
    // Failures leave the cursor alone.
    for (reply, reason) in [(Err("timeout".to_string()), "llm_error"), (Ok("没有".to_string()), "invalid_json"), (Err(format!("{UNSUPPORTED}: x")), UNSUPPORTED)] {
        let out = run(r, "work", &cfg, &Known::default(), &mut |_| reply.clone());
        assert_eq!((out.record.reason.as_str(), out.cursor.is_none()), (reason, true));
    }
}

#[test]
fn the_newest_turns_win_the_budget() {
    let root = habits_root();
    let turns = evidence::session_turns(root.path(), "work");
    let size = |t: &SessionTurn| t.evidence.text.chars().count() + t.before.chars().count();
    let last_two: usize = turns.iter().rev().take(2).map(size).sum();
    let ids = |b: usize| cap(turns.clone(), b).into_iter().map(|t| t.evidence.id).collect::<Vec<_>>();
    assert_eq!(ids(last_two), ["sess:rs-agy-2:2", "sess:rs-agy-2:3"]);
    assert_eq!((ids(last_two - 1).len(), ids(100_000).len(), ids(0).len()), (1, 6, 0));
}

#[test]
fn prompt_snapshot_zh_and_no_chinese_in_en() {
    let root = habits_root();
    let r = root.path();
    let known = Known { pending: vec!["给出文件路径".into()], rejected: vec![] };
    fn night<'a>(root: &'a Path, known: &'a Known) -> Night<'a> {
        let old = Habit { id: "0c000001".into(), text: "Attach file paths".into(), since: "2026-12-08T09:00:00+08:00".into(), ..Default::default() };
        Night { root, domain: "work", turns: evidence::session_turns(root, "work"), seen: BTreeMap::from([("rs-agy-1".to_string(), 3)]), existing: standing(root, "work"), habits: vec![old], known, min_confidence: 0.7 }
    }
    prompts::assert_zh_snapshot("habits", &night(r, &known).prompt("2026-12-08"), Some(r));
    let tmp = prompts::en_root();
    let e = tmp.path();
    runner_session(e, "rs-agy-1", "work", json!({}), &[json!({"role": "assistant", "text": "Three modules are involved"}), json!({"role": "user", "text": "Conclusion first please", "turn": 2, "via": "owner"})]);
    let p = night(e, &Known::default()).prompt("2026-12-08");
    prompts::assert_en("habits", &p);
    assert!(p.contains("- Releases need a review first") && p.contains("\"owner\":\"Conclusion first please\"") && p.contains("{\"ops\": []}") && p.contains("at most 3 items") && p.contains("Attach file paths"), "{p}");
}
