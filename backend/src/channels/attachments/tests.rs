use super::*;
use crate::{base::testkit::root_with_domains, data::attachment_store::cache_dir};

fn root() -> tempfile::TempDir {
    root_with_domains(json!([
        {"id": "work", "label": "Work", "inbox_dir": "inbox/work"},
        {"id": "side", "label": "Side", "inbox_dir": "inbox/side", "is_default": true},
    ]))
}
fn mail_snapshot(r: &Path, inbox: &str, records: Value) {
    util::write_json(&r.join(inbox).join("mail/main/latest.json"), &json!({"messages": records})).unwrap();
}
fn feishu_rows(r: &Path, inbox: &str, rows: &[Value]) {
    util::append_jsonl(&r.join(inbox).join("feishu").join(format!("{}.jsonl", Local::now().format("%Y-%m-%d"))), rows).unwrap();
}
fn no_run(_: &[String], _: &Path) -> Result<()> { panic!("no download expected") }

#[test]
fn mail_cache_reference_copies_into_the_domain_and_refuses_other_domains() {
    let tmp = root();
    let r = tmp.path();
    let id = "mail:aaaaaaaaaaaa";
    mail_snapshot(r, "inbox/work", json!([{"id": id, "subject": "s", "attachments": [{"name": "plan.pdf", "size": 9}, {"name": "big.zip", "size": 30_000_000}]}]));
    let parts = vec![Part::fetched("../../evil/plan.pdf", b"%PDF-plan".to_vec()), Part::missing("big.zip", 30_000_000, REASON_TOO_LARGE)];
    assert_eq!(cache_mail(r, "work_mail_main", "work", id, parts).unwrap(), 1);
    let cdir = cache_dir(r, "work_mail_main", id);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&cdir).unwrap().permissions().mode() & 0o777, 0o700);
    }
    // Names never reach the disk: content hash + sanitized extension only.
    let files: Vec<String> = fs::read_dir(&cdir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(files.iter().all(|f| !f.contains("evil") && !f.contains("plan")), "{files:?}");

    let err = reference_with(r, id, "side", &no_run).unwrap_err();
    assert!(err.contains("不在这个工作区"), "{err}");
    let got = reference_with(r, id, "work", &no_run).unwrap();
    assert_eq!(got.items.len(), 1);
    let m = &got.items[0];
    assert_eq!((m.original_name.as_str(), m.ext.as_str(), m.size, m.source_kind.as_str(), m.matched.kind.as_str()), ("plan.pdf", "pdf", 9, "mail", "exact"));
    assert_eq!(got.unavailable, vec![Unavailable { name: "big.zip".into(), size: 30_000_000, reason: "too_large".into() }]);
    let (meta, path) = lookup(r, "work", id, &m.sha256).unwrap();
    assert_eq!((fs::read(&path).unwrap(), meta.sha256.len()), (b"%PDF-plan".to_vec(), 64));
    assert!(path.starts_with(r.join("state/attachments/work")));
    assert!(lookup(r, "side", id, &m.sha256).is_none() && lookup(r, "work", id, "../x").is_none());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    // Cache expiry deletes the cache only; the domain copy stays while referenced.
    mark_triaged(r, &[id.to_string(), "wx3:1".into()]);
    assert!(read_manifest(&cdir).unwrap().triaged_at.is_some());
    let later = now() + Duration::hours(CACHE_TTL_HOURS + 1);
    assert_eq!(gc(r, later)["cache_removed"], 1);
    assert!(!cdir.exists() && lookup(r, "work", id, &m.sha256).is_some());
}

#[test]
fn untriaged_cache_is_held_up_to_seven_days_and_missing_cache_lists_expired() {
    let tmp = root();
    let r = tmp.path();
    let id = "mail:bbbbbbbbbbbb";
    cache_mail(r, "acct", "work", id, vec![Part::fetched("a.txt", b"hello".to_vec())]).unwrap();
    assert_eq!(gc(r, now() + Duration::days(3))["cache_removed"], 0);
    assert_eq!(gc(r, now() + Duration::days(UNTRIAGED_MAX_DAYS) + Duration::minutes(1))["cache_removed"], 1);
    mail_snapshot(r, "inbox/work", json!([{"id": id, "attachments": [{"name": "a.txt", "size": 5}]}]));
    let got = reference_with(r, id, "work", &no_run).unwrap();
    assert!(got.items.is_empty() && got.unavailable[0].reason == REASON_EXPIRED);
    // Triage finishing with the message (ledger commit) starts the 24-hour clock.
    let id2 = "mail:dddddddddddd";
    cache_mail(r, "acct", "work", id2, vec![Part::fetched("b.txt", b"b".to_vec())]).unwrap();
    crate::data::triage_ledger::commit_direct(r, "evt-att", "work", &[id2.to_string()]).unwrap();
    assert!(read_manifest(&cache_dir(r, "acct", id2)).unwrap().triaged_at.is_some());
    assert_eq!(gc(r, now() + Duration::hours(CACHE_TTL_HOURS) + Duration::minutes(1))["cache_removed"], 1);
}

#[test]
fn caps_symlinks_and_redaction_mode() {
    let tmp = root();
    let r = tmp.path();
    let sid = "om_cap1";
    feishu_rows(r, "inbox/work", &[json!({"id": sid, "content": "x"})]);
    for i in 0..MAX_PER_MESSAGE { store_bytes(r, "work", sid, KIND_FEISHU, &format!("f{i}.txt"), format!("{i}").as_bytes(), Match::exact()).unwrap(); }
    assert_eq!(store_bytes(r, "work", sid, KIND_FEISHU, "eleven.txt", b"11", Match::exact()).unwrap_err(), REASON_OVER_LIMIT);
    let l = list(r, "work", sid);
    assert_eq!((l.items.len(), l.unavailable[0].name.as_str(), l.unavailable[0].reason.as_str()), (MAX_PER_MESSAGE, "eleven.txt", "over_limit"));
    assert!(store_bytes(r, "nope", sid, KIND_FEISHU, "x", b"x", Match::exact()).is_err());

    #[cfg(unix)]
    {
        let outside = r.join("outside.txt");
        fs::write(&outside, b"secret").unwrap();
        let link = r.join("link.txt");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        assert_eq!(store_file(r, "work", "om_cap2", KIND_FEISHU, "link.txt", &link, Match::exact()).unwrap_err(), REASON_NOT_FOUND);
    }

    util::write_json(&r.join("config/wechat_policy.json"), &json!({"redaction_mode": "strict"})).unwrap();
    assert!(collection_blocked(r));
    assert_eq!(store_bytes(r, "work", "om_cap3", KIND_FEISHU, "a.txt", b"a", Match::exact()).unwrap_err(), REASON_REDACTION);
    assert_eq!(cache_mail(r, "acct", "work", "mail:cccccccccccc", vec![Part::fetched("a", b"a".to_vec())]).unwrap(), 0);
    feishu_rows(r, "inbox/work", &[json!({"id": "om_cap4", "content": "<file key=\"file_v3_k\" name=\"q.xlsx\"/>"})]);
    let v = reference_with(r, "om_cap4", "work", &no_run).unwrap();
    assert!(v.items.is_empty() && v.unavailable[0].reason == REASON_REDACTION && v.unavailable[0].name == "q.xlsx");
    util::write_json(&r.join("config/wechat_policy.json"), &json!({"redaction_mode": "standard"})).unwrap();
    assert!(!collection_blocked(r));
}

#[test]
fn feishu_files_download_once_through_lark_cli_into_a_temp_dir() {
    let tmp = root();
    let r = tmp.path();
    let sid = "om_feishu01";
    feishu_rows(r, "inbox/work", &[json!({"id": sid, "content": "见附件 <file key=\"file_v3_abc-1\" name=\"报价单.xlsx\"/> 和 <image key='img_v3_9'/> <file key=\"bad key\"/>"})]);
    assert_eq!(feishu_resources("<file key=\"file_v3_abc-1\" name=\"报价单.xlsx\"/><image key='img_v3_9'/><file name=\"x\" key=k2>"),
        vec![FeishuResource { key: "file_v3_abc-1".into(), name: "报价单.xlsx".into(), image: false }, FeishuResource { key: "img_v3_9".into(), name: "image".into(), image: true }, FeishuResource { key: "k2".into(), name: "x".into(), image: false }]);
    let calls = std::cell::RefCell::new(vec![]);
    let run = |args: &[String], cwd: &Path| -> Result<()> {
        calls.borrow_mut().push(args.join(" "));
        assert!(cwd.starts_with(r.join("state/attachments/_tmp")));
        let key = args[args.iter().position(|a| a == "--file-key").unwrap() + 1].clone();
        if key == "img_v3_9" { fs::write(cwd.join("img_v3_9.png"), b"\x89PNG").unwrap(); } else { fs::write(cwd.join("downloaded"), b"xlsx-bytes").unwrap(); }
        Ok(())
    };
    let got = reference_with(r, sid, "work", &run).unwrap();
    let names: Vec<&str> = got.items.iter().map(|m| m.original_name.as_str()).collect();
    assert!(names.contains(&"报价单.xlsx") && names.contains(&"image.png"), "{names:?}");
    let c = calls.borrow().clone();
    assert_eq!(c.len(), 2);
    assert!(c[0].starts_with("im +messages-resources-download --message-id om_feishu01 --file-key file_v3_abc-1 --type file --as user"), "{c:?}");
    assert!(c[1].contains("--type image"));
    // Attempted once: a second reference does not download again; other domains are refused.
    reference_with(r, sid, "work", &no_run).unwrap();
    assert!(reference_with(r, sid, "side", &no_run).is_err());
    // Download failure is recorded as not_found.
    feishu_rows(r, "inbox/work", &[json!({"id": "om_feishu02", "content": "<file key=\"k\" name=\"a.pdf\"/>"})]);
    let fail = |_: &[String], _: &Path| -> Result<()> { Err("rc=1".into()) };
    let got = reference_with(r, "om_feishu02", "work", &fail).unwrap();
    assert_eq!(got.unavailable, vec![Unavailable { name: "a.pdf".into(), size: 0, reason: "not_found".into() }]);
    assert!(fs::read_dir(r.join("state/attachments/_tmp")).unwrap().next().is_none(), "temp dirs are removed");
}

#[test]
fn a_failed_feishu_download_is_tried_again_later() {
    let tmp = root();
    let r = tmp.path();
    let sid = "om_retry01";
    feishu_rows(r, "inbox/work", &[json!({"id": sid, "content": "<file key=\"one\" name=\"a.pdf\"/><file key=\"two\" name=\"b.pdf\"/>"})]);
    let (calls, reachable) = (std::cell::Cell::new(0), std::cell::RefCell::new(vec!["one"]));
    let run = |args: &[String], cwd: &Path| -> Result<()> {
        calls.set(calls.get() + 1);
        let key = args[args.iter().position(|a| a == "--file-key").unwrap() + 1].clone();
        if !reachable.borrow().contains(&key.as_str()) { return Err("rc=1".into()); }
        fs::write(cwd.join("downloaded"), key.as_bytes()).map_err(|e| e.to_string())
    };
    let get = || { let v = reference_with(r, sid, "work", &run).unwrap(); (v.items.len(), v.unavailable.len(), calls.get()) };
    let later = || {
        let dir = domain_source_dir(r, "work", sid);
        let mut m = read_manifest(&dir).unwrap();
        m.collected_at = (now() - Duration::minutes(RETRY_MINUTES)).to_rfc3339();
        write_manifest(&dir, &m).unwrap();
    };
    assert_eq!(get(), (1, 1, 2));
    assert_eq!(get(), (1, 1, 2), "not right away");
    later();
    reachable.borrow_mut().clear();
    assert_eq!(get(), (1, 1, 4), "what is there stays");
    assert_eq!(get(), (1, 1, 4), "the pause starts again");
    later();
    reachable.replace(vec!["one", "two"]);
    assert_eq!(get(), (2, 0, 6));
    later();
    assert_eq!(get(), (2, 0, 6), "complete");
}

#[test]
fn files_near_an_open_to_do_are_kept() {
    let tmp = root();
    let r = tmp.path();
    let row = |id: &str, mins: i64, content: &str| json!({"id": id, "chat_id": "oc_a", "sender": "甲", "create_time": (now() - Duration::minutes(mins)).to_rfc3339(), "content": content});
    feishu_rows(r, "inbox/work", &[row("om_ask00001", 10, "看下这里"), row("om_shot0001", 9, "<image key=\"img_1\"/>")]);
    store_bytes(r, "work", "om_shot0001", KIND_FEISHU, "shot.png", b"x", Match::exact()).unwrap();
    let store = Todos::new(r);
    let tid = s(&store.add("work", "triage", "P2", "看登录页 `om_ask00001`", &json!({})).unwrap()["todo"]["id"]);
    let expired = || { gc(r, now()); gc(r, now() + Duration::days(RETENTION_DAYS) + Duration::minutes(1))["domain_removed"].clone() };
    assert_eq!(expired(), 0);
    store.update("work", &tid, &json!({"done": true})).unwrap();
    assert_eq!(expired(), 1);
}

#[test]
fn wechat_mentions_without_a_plugin_are_unsupported() {
    let tmp = root();
    let r = tmp.path();
    // Collected by the removed built-in reader, whose rows have no `attachment`.
    util::append_jsonl(&r.join("inbox/wechat").join(format!("processed-{}.jsonl", Local::now().format("%Y-%m-%d"))), &[json!({"id": "wx3:77", "domain": "work", "source": "wxvault3", "wx_local_id": 77, "wx_table": "Chat_0", "content": "[文件] 合同.pdf"})]).unwrap();
    let got = reference_with(r, "wx3:77", "work", &no_run).unwrap();
    assert_eq!(got.unavailable, vec![Unavailable { name: "合同.pdf".into(), size: 0, reason: "unsupported".into() }]);
    assert_eq!(got.source_kind, "wechat");
}

fn sib(id: &str, name: &str, distance: u64, stored: bool) -> SiblingFile { SiblingFile { source_id: id.into(), name: name.into(), distance, stored } }

#[test]
fn sibling_selection_prefers_named_files_then_generic_mentions_one_copy_per_name() {
    let cands = vec![
        sib("wx3:old-xls", "小词文档格式.xls", 42_000, false), sib("wx3:new-xls", "小词文档格式.xls", 120, false),
        sib("wx3:old-docx", "新建 DOCX 文档.docx", 41_900, true), sib("wx3:new-docx", "新建 DOCX 文档.docx", 100, false),
        sib("wx3:other", "旅行计划.pdf", 50, false),
    ];
    // Named (stem, case-insensitive): only that file; the closer copy wins.
    assert_eq!(select_sibling_files(&cands, "按 小词文档格式 整理", 5), ["wx3:new-xls"]);
    assert_eq!(select_sibling_files(&cands, "see 新建 docx 文档.DOCX", 5), ["wx3:old-docx"], "a stored copy wins over a closer one");
    // Generic mention: every file of the window, one per name, closest first.
    assert_eq!(select_sibling_files(&cands, "查看两个需求文档", 5), ["wx3:other", "wx3:new-xls", "wx3:old-docx"]);
    assert_eq!(select_sibling_files(&cands, "Check the attached spreadsheets", 2), ["wx3:other", "wx3:new-xls"], "capped");
    assert!(select_sibling_files(&cands, "需要做一个采集的工具", 5).is_empty(), "no file talk: nothing");
    assert!(select_sibling_files(&cands, "update the profile docker image", 5).is_empty(), "whole words only");
    assert!(has_file_word("Files attached") && has_file_word("见附件") && !has_file_word("documentary"));
}

#[test]
fn sibling_sources_stay_in_the_same_chat_domain_and_window() {
    let tmp = root();
    let r = tmp.path();
    let now = Local::now().fixed_offset();
    let at = |h: i64| (now - Duration::hours(h)).to_rfc3339();
    let wx = |id: &str, chat: &str, domain: &str, h: i64, content: &str| json!({"id": id, "domain": domain, "chat_username": chat, "timestamp": at(h), "msg_type": if content.starts_with("[文件]") { 49 } else { 1 }, "content": content});
    util::append_jsonl(&r.join("inbox/wechat").join(format!("processed-{}.jsonl", now.format("%Y-%m-%d"))), &[
        wx("wx3:src", "chat_a", "work", 1, "需要做一个采集的工具，看下两个需求文档"),
        wx("wx3:f1", "chat_a", "work", 12, "[文件] 小词文档格式.xls"),
        wx("wx3:f2", "chat_a", "work", 2, "[文件] 小词文档格式.xls"),
        wx("wx3:f3", "chat_a", "work", 2, "[文件] 新建 DOCX 文档.docx"),
        wx("wx3:img", "chat_a", "work", 2, "[图片]"),
        wx("wx3:other-chat", "chat_b", "work", 2, "[文件] 别的群.pdf"),
        wx("wx3:other-domain", "chat_a", "side", 2, "[文件] 私事.pdf"),
        wx("wx3:too-old", "chat_a", "work", 30, "[文件] 很早.pdf"),
    ]).unwrap();
    let sids = vec!["wx3:src".to_string()];
    let got = sibling_sources(r, "work", &sids, "看下两个需求文档", &[]);
    assert_eq!(got, ["wx3:f2", "wx3:f3"], "same chat + domain + window, one copy per name (nearest)");
    assert!(sibling_sources(r, "side", &sids, "需求文档", &[]).is_empty(), "the source belongs to another domain");
    assert!(sibling_sources(r, "work", &sids, "需要做一个采集的工具", &[]).is_empty());
    // Already stored copy wins; source ids of the todo itself are never siblings.
    store_bytes(r, "work", "wx3:f1", KIND_WECHAT, "小词文档格式.xls", b"xls", Match::exact()).unwrap();
    assert_eq!(sibling_sources(r, "work", &sids, "小词文档格式", &[]), ["wx3:f1"]);
    assert_eq!(sibling_sources(r, "work", &["wx3:src".into(), "wx3:f1".into()], "小词文档格式", &[]), ["wx3:f2"]);
    // Feishu: same chat_id of the source domain's inbox only.
    let ct = |h: i64| (now - Duration::hours(h)).format("%Y-%m-%d %H:%M:%S").to_string();
    feishu_rows(r, "inbox/work", &[
        json!({"id": "om_src", "chat_id": "oc_1", "create_time": ct(1), "content": "附件是报价"}),
        json!({"id": "om_file", "chat_id": "oc_1", "create_time": ct(3), "content": "<file key=\"k1\" name=\"报价.xlsx\"/>"}),
        json!({"id": "om_img", "chat_id": "oc_1", "create_time": ct(3), "content": "<image key=\"k2\"/>"}),
        json!({"id": "om_far", "chat_id": "oc_2", "create_time": ct(3), "content": "<file key=\"k3\" name=\"别的.xlsx\"/>"}),
    ]);
    feishu_rows(r, "inbox/side", &[json!({"id": "om_side", "chat_id": "oc_1", "create_time": ct(3), "content": "<file key=\"k4\" name=\"私.xlsx\"/>"})]);
    assert_eq!(sibling_sources(r, "work", &["om_src".into()], "附件是报价", &[]), ["om_file"]);
}

#[test]
fn a_card_drafted_from_a_todo_takes_the_chat_s_file_messages() {
    let tmp = root();
    let r = tmp.path();
    let now = Local::now().fixed_offset();
    let row = |id: &str, h: i64, content: &str| json!({"id": id, "domain": "work", "chat_username": "wxid_peer", "timestamp": (now - Duration::hours(h)).to_rfc3339(), "msg_type": if content.starts_with("[文件]") { 49 } else { 1 }, "content": content});
    util::append_jsonl(&r.join("inbox/wechat").join(format!("processed-{}.jsonl", now.format("%Y-%m-%d"))), &[
        row("wx3:901", 1, "需要做一个采集的工具"), row("wx3:902", 2, "[文件] 小词文档格式.xls"), row("wx3:903", 2, "[文件] 新建 DOCX 文档.docx"),
    ]).unwrap();
    let store = Todos::new(r);
    let tid = s(&store.add("work", "triage", "P2", "查看两个需求文档，做采集工具 `wx3:901`", &json!({})).unwrap()["todo"]["id"]);
    let card = crate::work::proposals::create_session_proposal(r, crate::work::proposals::CreateSessionProposalInput {
        domain: "work".into(), todo_id: Some(tid), created_by: "auto_triage".into(), title: "采集工具".into(), prompt: "按需求文档做采集工具".into(),
        workspace_kind: Some("session_dir".into()), ..Default::default()
    }).unwrap();
    let mut sids: Vec<&str> = card.payload.source_attachments.iter().map(|n| n.source_id.as_str()).collect();
    sids.sort();
    // Not downloaded / not collectable: listed on the card by name, never silently dropped.
    assert_eq!(sids, ["wx3:902", "wx3:903"], "{:?}", card.payload.source_attachments);
    assert!(card.payload.source_attachments.iter().any(|n| n.name == "小词文档格式.xls"));
}

#[test]
fn domain_copies_are_kept_while_referenced_and_removed_seven_days_after() {
    let tmp = root();
    let r = tmp.path();
    let sid = "om_keep01";
    feishu_rows(r, "inbox/work", &[json!({"id": sid, "content": "x"})]);
    store_bytes(r, "work", sid, KIND_FEISHU, "a.txt", b"a", Match::exact()).unwrap();
    let store = Todos::new(r);
    let res = store.add("work", "triage", "P2", &format!("跟进报价 `{sid}`"), &json!({})).unwrap();
    assert_eq!(res["ok"], true, "{res}");
    let dir = domain_source_dir(r, "work", sid);
    gc(r, now());
    assert!(read_manifest(&dir).unwrap().unreferenced_since.is_none());
    let tid = s(&res["todo"]["id"]);
    store.update("work", &tid, &json!({"done": true})).unwrap();
    gc(r, now());
    assert!(read_manifest(&dir).unwrap().unreferenced_since.is_some());
    assert_eq!(gc(r, now() + Duration::days(3))["domain_removed"], 0);
    assert_eq!(gc(r, now() + Duration::days(RETENTION_DAYS) + Duration::minutes(1))["domain_removed"], 1);
    assert!(!dir.exists());
}

#[test]
fn feishu_markdown_inline_images_sibling_screenshots_and_todo_uploads_work() {
    let tmp = root();
    let r = tmp.path();
    // 1. Feishu rich-text Markdown inline images (`![...](img_v3_...)` / `![...](image_...)`) + XML tags.
    let res = feishu_resources("报错如图 ![截图A](img_v3_02ab_cd-ef12) 以及 ![](image_legacy99) 和 <image key=\"img_v3_xml01\"/>");
    let keys: Vec<&str> = res.iter().map(|it| { assert!(it.image); it.key.as_str() }).collect();
    assert_eq!(keys, ["img_v3_xml01", "img_v3_02ab_cd-ef12", "image_legacy99"]);

    // 2. Sibling screenshot collection: same-speaker burst (≤10 min) OR explicit image keyword within 24 h.
    let t0 = Local::now().fixed_offset();
    let iso = |mins: i64| (t0 - Duration::minutes(mins)).to_rfc3339();
    util::append_jsonl(&r.join("inbox/wechat").join(format!("processed-{}.jsonl", t0.format("%Y-%m-%d"))), &[
        json!({"id": "wx3:burst_src", "domain": "work", "chat_username": "chat_img", "sender": "alice", "timestamp": iso(10), "msg_type": 1, "content": "线上登录报错了，帮看下"}),
        json!({"id": "wx3:burst_shot", "domain": "work", "chat_username": "chat_img", "sender": "alice", "timestamp": iso(8), "msg_type": 3, "content": "[图片]"}),
        json!({"id": "wx3:other_speaker_shot", "domain": "work", "chat_username": "chat_img", "sender": "bob", "timestamp": iso(9), "msg_type": 3, "content": "[图片]"}),
        json!({"id": "wx3:old_shot", "domain": "work", "chat_username": "chat_img", "sender": "alice", "timestamp": iso(120), "msg_type": 3, "content": "[图片]"}),
    ]).unwrap();
    let sids = vec!["wx3:burst_src".to_string()];
    // Without image keyword: only same-speaker burst screenshot within 10 min is collected.
    assert_eq!(sibling_sources(r, "work", &sids, "线上登录报错了，帮看下", &[]), ["wx3:burst_shot"]);
    assert!(sibling_sources(r, "work", &sids, "线上登录报错了，帮看下", &["wx3:burst_shot"]).is_empty(), "already there");
    // With image keyword ("报错截图"): screenshots within 24 h in the same chat are also collected (nearest first).
    assert_eq!(
        sibling_sources(r, "work", &sids, "请结合报错截图排查", &[]),
        ["wx3:other_speaker_shot", "wx3:burst_shot", "wx3:old_shot"],
    );

    // 3. Owner workbench upload (`upload:<todo_id>`) is domain-isolated and retained while the todo is open.
    let store = Todos::new(r);
    let tid = s(&store.add("work", "triage", "P1", "排查报错截图", &json!({})).unwrap()["todo"]["id"]);
    assert!(store_upload(r, "side", &tid, "shot.png", b"png-bytes").is_err(), "cross-domain upload must fail");
    let meta = store_upload(r, "work", &tid, "shot.png", b"png-bytes").unwrap();
    assert_eq!((meta.source_id.as_str(), meta.source_kind.as_str()), (format!("upload:{tid}").as_str(), KIND_UPLOAD));
    assert!(lookup(r, "work", &format!("upload:{tid}"), &meta.sha256).is_some());
    gc(r, now() + Duration::days(10));
    assert!(lookup(r, "work", &format!("upload:{tid}"), &meta.sha256).is_some(), "open todo keeps uploaded file");
    // A session without a to-do has files of its own, also in its workspace only.
    let card = |domain: &str| crate::work::proposals::create_session_proposal(r, crate::work::proposals::CreateSessionProposalInput {
        domain: domain.into(), title: "t".into(), prompt: "p".into(), workspace_kind: Some(crate::data::records::task::SESSION_DIR.into()), ..Default::default()
    }).unwrap().id;
    let pid = card("work");
    assert!(store_upload(r, "side", &pid, "a.txt", b"a").is_err() && store_upload(r, "work", "p_none", "a.txt", b"a").is_err());
    let meta = store_upload(r, "work", &pid, "a.txt", b"a").unwrap();
    gc(r, now() + Duration::days(10));
    assert!(lookup(r, "work", &meta.source_id, &meta.sha256).is_some() && remove_upload(r, "work", &pid, &meta.sha256).unwrap());
    // Owner uploads are not capped by MAX_PER_MESSAGE (multi-turn conversations upload freely).
    for i in 0..=MAX_PER_MESSAGE + 2 {
        let up = store_upload(r, "work", &tid, &format!("shot-{i}.png"), format!("bytes-{i}").as_bytes()).unwrap();
        assert!(lookup(r, "work", &up.source_id, &up.sha256).is_some());
    }
    assert!(list(r, "work", &format!("upload:{tid}")).items.len() > MAX_PER_MESSAGE);
}

#[test]
fn large_mail_attachments_have_no_20mb_cap_and_mail_thread_siblings_are_discovered() {
    let tmp = root();
    let r = tmp.path();
    let parent_id = "mail:111111111111";
    let reply_id = "mail:222222222222";
    let other_thread_id = "mail:333333333333";
    let side_same_thread = "mail:444444444444";
    mail_snapshot(r, "inbox/work", json!([
        {
            "id": parent_id, "account": "main", "folder": "INBOX", "thread_key": "thr_v13",
            "date": "2026-12-10T09:00:00+08:00", "subject": "V1.3 需求包",
            "attachments": [{"name": "V1.3.zip", "size": 22_000_000}]
        },
        {
            "id": reply_id, "account": "main", "folder": "INBOX", "thread_key": "thr_v13",
            "date": "2026-12-10T10:00:00+08:00", "subject": "Re: V1.3 需求包",
            "attachments": []
        },
        {
            "id": other_thread_id, "account": "main", "folder": "INBOX", "thread_key": "thr_other",
            "date": "2026-12-10T10:30:00+08:00", "subject": "别的主题",
            "attachments": [{"name": "other.pdf", "size": 100}]
        },
    ]));
    mail_snapshot(r, "inbox/side", json!([
        {
            "id": side_same_thread, "account": "main", "folder": "INBOX", "thread_key": "thr_v13",
            "date": "2026-12-10T09:30:00+08:00", "subject": "跨域同线程",
            "attachments": [{"name": "secret.pdf", "size": 100}]
        }
    ]));
    util::write_json(&r.join("inbox/work/mail/other_box/latest.json"), &json!({"messages": [
        {
            "id": "mail:555555555555", "account": "other_box", "folder": "INBOX", "thread_key": "thr_v13",
            "date": "2026-12-10T09:15:00+08:00", "subject": "同域另一邮箱同线程",
            "attachments": [{"name": "other_box.pdf", "size": 100}]
        },
        {
            "id": "mail:666666666666", "account": "", "folder": "INBOX", "thread_key": "thr_v13",
            "date": "2026-12-10T09:20:00+08:00", "subject": "空账号记录",
            "attachments": []
        }
    ]})).unwrap();

    // >20 MB zip attachment caches, copies to domain dir, stages into session inputs, and previews without 404.
    let mut big_zip = vec![0x50, 0x4b, 0x03, 0x04];
    big_zip.resize(21 * 1024 * 1024, b'Z');
    assert_eq!(cache_mail(r, "work_mail_main", "work", parent_id, vec![Part::fetched("V1.3.zip", big_zip.clone())]).unwrap(), 1);
    assert_eq!(cache_mail(r, "side_mail_main", "side", side_same_thread, vec![Part::fetched("secret.pdf", b"%PDF".to_vec())]).unwrap(), 1);

    // Todo cites ONLY the reply email (no attachments on reply itself, no generic "附件" word in title).
    let sibs = sibling_sources(r, "work", &[reply_id.into()], "跟进 V1.3 需求评审", &[]);
    assert_eq!(sibs, vec![parent_id.to_string()]);
    assert!(sibling_sources(r, "work", &["mail:666666666666".into()], "跟进", &[]).is_empty(), "empty account never crosses mailboxes");
    assert!(sibling_sources(r, "side", &[reply_id.into()], "跟进", &[]).is_empty(), "cross-domain refused");

    // Sweep promotes sibling mail cache entries into the domain store before cache expires.
    let store = Todos::new(r);
    let _tid = s(&store.add("work", "triage", "P1", &format!("跟进 V1.3 需求评审 `{reply_id}`"), &json!({})).unwrap()["todo"]["id"]);
    assert_eq!(sweep_references(r), 1);
    let got = list(r, "work", parent_id);
    assert_eq!(got.items.len(), 1);
    assert_eq!((got.items[0].original_name.as_str(), got.items[0].size), ("V1.3.zip", big_zip.len() as u64));

    // Task session accepts >20 MB source attachment without failing the 20 MB cap.
    let input_ref = crate::data::records::task::InputRef::source_attachment(parent_id, &got.items[0].sha256);
    let inputs_dir = r.join("session_inputs");
    let staged = crate::engines::task_session::prepare_inputs_dir(r, "work", &inputs_dir, &[input_ref], false).unwrap();
    assert_eq!(staged.len(), 1);
    assert_eq!(fs::metadata(inputs_dir.join("V1.3.zip")).unwrap().len(), big_zip.len() as u64);

    // File preview returns O(1) binary unsupported (200) rather than 404 for >20 MB source zip.
    let (status, pv) = crate::work::file_preview::preview_api(r, &[
        ("kind".into(), "source_attachment".into()),
        ("domain".into(), "work".into()),
        ("source_id".into(), parent_id.into()),
        ("attachment_id".into(), got.items[0].sha256.clone()),
    ]).unwrap();
    assert_eq!((status, pv["viewer"].as_str(), pv["reason"].as_str()), (200, Some("unsupported"), Some("binary")), "{pv}");
}
