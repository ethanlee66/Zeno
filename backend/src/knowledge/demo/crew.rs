//! The demo's crew (`docs/design/crews.md`): one finished job that was sent back once, in a real little repository so
//! that its changes can be looked at. Without git there is no crew.
use crate::{
    base::util::{self, Result, redact_secrets},
    data::{
        card_store, crews::{self, handover::{self, Handover}, notes::{self, Note, Notes}}, git_tools,
        records::{
            card::{ActionProposal, CREATED_BY_DISPATCH, KIND_TASK_SESSION, SessionExecutionReceipt, SessionProposalPayload},
            chat::{ChatRecord, ROLE_SUBAGENT_REPORT, SpawnItem},
            crew::{CrewStep, MemberRef, Verdict},
            dispatch::{Child, Dispatch, NewTopic, State, Target},
            runner::{ManagedSessionMeta, SessionMessage, SessionState},
        },
        next_input::VIA_DISPATCH,
        session_store::{self, chat, dispatch as rows, runner},
    },
};
use chrono::{DateTime, Duration, Local, SecondsFormat};
use serde_json::json;
use std::{fs, path::Path};

const BRANCH: &str = "zeno/note-edit-time";
const JOB: &str = "j_demo_edit_time";

/// One turn of a member. Times are minutes ago.
struct Turn { member: usize, run: &'static str, index: usize, turn: u32, from: i64, to: i64, verdict: Option<Verdict>, ask: &'static str, answer: &'static str }

fn git(root: &Path, dir: &Path, args: &[&str]) -> Option<String> {
    let mut full = vec!["-c", "user.name=Zeno Demo", "-c", "user.email=demo@example.com", "-c", "commit.gpgsign=false"];
    full.extend(args);
    git_tools::git(root, dir, &full).map(|out| out.trim().to_string())
}

/// The repository with its first commit, and the job's worktree with what the members committed. `(worktree, base)`.
fn code(root: &Path, repo: &Path) -> Option<(String, String)> {
    let commit = |dir: &Path, message: &str, files: &[(&str, &str)]| {
        for (rel, text) in files { util::atomic_write(&dir.join(rel), text.as_bytes()).ok()?; }
        git(root, dir, &["add", "-A"])?;
        git(root, dir, &["commit", "-q", "-m", message])
    };
    fs::create_dir_all(repo).ok()?;
    git(root, repo, &["init", "-q", "-b", "main"])?;
    commit(repo, "feat: list notes", &[
        ("server/notes.js", "export function listNotes(db) {\n  return db.notes.map((n) => ({ id: n.id, title: n.title }));\n}\n"),
        ("web/NoteRow.jsx", "export function NoteRow({ note }) {\n  return <li>{note.title}</li>;\n}\n"),
    ])?;
    let base = git(root, repo, &["rev-parse", "HEAD"])?;
    let tree = root.join("code/worktrees/note-edit-time");
    git(root, repo, &["worktree", "add", "-q", "-b", BRANCH, &tree.to_string_lossy()])?;
    commit(&tree, "feat: return when a note was edited", &[("server/notes.js",
        "export function listNotes(db) {\n  return db.notes.map((n) => ({ id: n.id, title: n.title, editedAt: n.editedAt ?? null }));\n}\n")])?;
    commit(&tree, "feat: show when a note was edited", &[("web/NoteRow.jsx",
        "export function NoteRow({ note }) {\n  return (\n    <li>\n      {note.title}\n      <time>{new Date(note.editedAt).toLocaleString()}</time>\n    </li>\n  );\n}\n")])?;
    commit(&tree, "fix: no time for a note that was never edited", &[("web/NoteRow.jsx",
        "export function NoteRow({ note }) {\n  return (\n    <li>\n      {note.title}\n      {note.editedAt && <time>{new Date(note.editedAt).toLocaleString()}</time>}\n    </li>\n  );\n}\n")])?;
    Some((tree.to_string_lossy().into_owned(), base))
}

pub(super) fn seed(root: &Path, en: bool) -> Result<()> {
    let p = |en_text: &'static str, zh_text: &'static str| if en { en_text } else { zh_text };
    let at = |min: i64| -> DateTime<Local> { Local::now() - Duration::minutes(min) };
    let iso = |min: i64| at(min).to_rfc3339_opts(SecondsFormat::Millis, false);
    let repo = root.join("code/pebbleboard");
    let Some((tree, base)) = code(root, &repo) else { return Ok(()) };
    util::write_json(&root.join("config/repos.json"), &json!({"version": 1, "repos": [{"workspace": "side", "name": "pebbleboard", "path": repo.to_string_lossy()}]}))?;
    let members = json!([
        {"id": "backend", "kind": "build", "name": p("Backend", "后端"), "duty": p("backend code and APIs", "后端代码和接口")},
        {"id": "frontend", "kind": "build", "name": p("Frontend", "前端"), "duty": p("frontend code and the interface", "前端代码和界面")},
        {"id": "tester", "kind": "check", "name": p("Tester", "测试"), "duty": p("check commands and the real page", "检查命令与真页面验收")},
    ]);
    let Ok(crew) = crews::save(root, &json!({"repo": "pebbleboard", "workspace": "side", "name": p("Pebbleboard", "卵石笔记"), "members": members}))? else { return Ok(()) };

    let turns = [
        Turn { member: 0, run: "r_de00000000000c01", index: 1, turn: 0, from: 52, to: 47, verdict: None,
            ask: p("Return when each note was last edited in the list endpoint; null when it never was.", "列表接口返回每条笔记的最后编辑时间，从没编辑过的返回空值。"),
            answer: p("The list endpoint now returns `editedAt`, and `null` for a note that was never edited.", "列表接口现在返回 `editedAt`，从没编辑过的笔记返回 `null`。") },
        Turn { member: 1, run: "r_de00000000000c01", index: 2, turn: 0, from: 47, to: 41, verdict: None,
            ask: p("Show the time a note was last edited in its row, from `editedAt`.", "在笔记那一行显示最后编辑时间，用接口的 `editedAt`。"),
            answer: p("Each row shows when the note was last edited.", "每一行都显示最后编辑时间了。") },
        Turn { member: 2, run: "r_de00000000000c01", index: 3, turn: 0, from: 41, to: 36, verdict: Some(Verdict::Fail),
            ask: p("Run the checks, then look at the list in the browser: one edited note, one that never was.", "跑一遍检查，再到真页面看列表：一条编辑过的，一条从没编辑过的。"),
            answer: p("Not passed: a note that was never edited shows \"1970\". The checks are green.", "没通过：从没编辑过的笔记显示成 1970 年。检查命令都是绿的。") },
        Turn { member: 1, run: "r_de00000000000c02", index: 1, turn: 1, from: 34, to: 31, verdict: None,
            ask: p("A note that was never edited shows \"1970\". Show no time for it.", "从没编辑过的笔记显示成 1970 年，改成不显示时间。"),
            answer: p("A note that was never edited shows no time now.", "从没编辑过的笔记现在不显示时间。") },
        Turn { member: 2, run: "r_de00000000000c02", index: 2, turn: 1, from: 31, to: 27, verdict: Some(Verdict::Pass),
            ask: p("Look at both notes once more and run the checks.", "两条笔记再看一遍，检查也再跑一遍。"),
            answer: p("Passed. Both notes look right in the browser and the checks are green.", "通过。两条笔记在真页面上都对，检查命令都是绿的。") },
    ];
    let (child_id, pid, sid) = (|m: usize| format!("c_demo_crew{m}"), |m: usize| format!("prop_demo_crew{m}"), |m: usize| format!("demo-crew-{m}"));
    let member = |m: usize| &crew.members[m];

    for m in 0..crew.members.len() {
        let mine: Vec<&Turn> = turns.iter().filter(|t| t.member == m).collect();
        let (Some(first), Some(last)) = (mine.first(), mine.last()) else { continue };
        card_store::save_proposal(root, &ActionProposal {
            id: pid(m), kind: KIND_TASK_SESSION.into(), domain: crew.workspace.clone(), status: "executed".into(), created_by: CREATED_BY_DISPATCH.into(),
            created_at: iso(first.from), updated_at: iso(last.to),
            payload: SessionProposalPayload {
                repo_name: "pebbleboard".into(), repo_path: crew.repo.clone(), title: member(m).name.clone(), prompt: first.ask.into(), use_worktree: true,
                branch: Some(BRANCH.into()), workspace_kind: "worktree".into(), provider: Some("claude".into()), ..Default::default()
            },
            receipt: Some(SessionExecutionReceipt {
                runner_id: "claude".into(), session_id: sid(m), title: member(m).name.clone(), repo_path: crew.repo.clone(), worktree_path: Some(tree.clone()), branch: Some(BRANCH.into()),
                provider: Some("claude".into()), executed_at: iso(first.from), session_status: Some("completed".into()), finished_at: Some(iso(last.to)), harvested_at: Some(iso(last.to)),
                result_summary: Some(last.answer.into()), base_sha: Some(base.clone()), turn: last.turn, ..Default::default()
            }),
            ..Default::default()
        })?;
        let messages: Vec<SessionMessage> = mine.iter().flat_map(|t| [
            SessionMessage { role: "user".into(), text: t.ask.into(), turn: Some(t.turn + 1), via: Some(VIA_DISPATCH.into()), at: Some(iso(t.from)), ..Default::default() },
            SessionMessage { role: "assistant".into(), text: t.answer.into(), turn: Some(t.turn + 1), at: Some(iso(t.to)), ..Default::default() },
        ]).collect();
        runner::create(root, &ManagedSessionMeta {
            session_id: sid(m), runner_id: "claude".into(), workspace_path: tree.clone(), repo_path: Some(crew.repo.clone()), worktree_path: Some(tree.clone()), workspace_kind: "worktree".into(),
            use_worktree: true, domain: Some(crew.workspace.clone()), proposal_id: Some(pid(m)), branch: Some(BRANCH.into()), title: member(m).name.clone(), provider: Some("claude".into()),
            state: SessionState::Completed, turn_count: last.turn + 1, started_at: iso(first.from), updated_at: iso(last.to), ..Default::default()
        }, &messages)?;
    }

    let id = |t: &Turn| format!("d_{:011x}{:04x}demo", at(t.from).timestamp_millis(), t.member);
    let spawns = |run: &str, done: bool| -> Vec<SpawnItem> {
        turns.iter().filter(|t| t.run == run).map(|t| SpawnItem {
            proposal_id: Some(pid(t.member)), domain: crew.workspace.clone(), title: member(t.member).name.clone(), state: if done { "completed".into() } else { String::new() },
            dispatch_id: Some(id(t)), child_id: Some(child_id(t.member)),
            member: Some(MemberRef { id: member(t.member).id.clone(), name: member(t.member).name.clone(), failed: done && t.verdict == Some(Verdict::Fail) }), ..Default::default()
        }).collect()
    };
    let says = |role: &str, min: i64, text: &str| ChatRecord { role: role.into(), content: redact_secrets(text), at: iso(min), ..Default::default() };
    let lead = |min: i64, text: &str, run: Option<&str>| ChatRecord {
        engine: Some("fast".into()), duration_seconds: Some(14.0), run_id: run.map(str::to_string), spawns: run.map(|r| spawns(r, false)).unwrap_or_default(), ..says("assistant", min, text)
    };
    let report = |min: i64, run: &str| ChatRecord {
        run_id: Some(run.into()), spawns: spawns(run, true),
        ..says(ROLE_SUBAGENT_REPORT, min, &turns.iter().filter(|t| t.run == run).map(|t| format!("{}: {}", member(t.member).name, t.answer)).collect::<Vec<_>>().join("\n"))
    };
    let talk = [
        says("user", 53, p("The note list doesn't show when a note was last edited. Add it.", "笔记列表看不到最后编辑时间，加一个")),
        lead(52, p("This needs the backend and the frontend. The backend adds the field first, the frontend shows it, then the tester looks at the real page.",
            "要动前后端。后端先加字段，前端照着显示，最后测试在真页面走一遍。"), Some("r_de00000000000c01")),
        report(36, "r_de00000000000c01"),
        lead(34, p("The tester sent it back: a note that was never edited shows \"1970\". The frontend is fixing it.", "测试打回一次：从没编辑过的笔记显示成 1970 年。前端正在改，改完重新测。"), Some("r_de00000000000c02")),
        report(27, "r_de00000000000c02"),
        lead(26, p("Done: the list shows when each note was last edited. It went back once, for notes that were never edited; those show no time now. The changes are on `zeno/note-edit-time`, not pushed yet.",
            "做完了，列表能看到最后编辑时间。中间打回过一次：从没编辑过的笔记显示成 1970 年，现在不显示。改动在 `zeno/note-edit-time` 分支上，还没推送。"), None),
    ];
    session_store::write(root, |c| {
        for m in 0..crew.members.len() {
            let Some(last) = turns.iter().rfind(|t| t.member == m) else { continue };
            rows::put_child_on(c, &Child {
                id: child_id(m), target: Target { domain: crew.workspace.clone(), todo_id: None, proposal_id: Some(pid(m)) }, parent_chat: crew.chat_session.clone(), title: member(m).name.clone(),
                created_at: iso(52), last_dispatch_at: iso(last.from), seen_at: (m == 0).then(|| iso(20)), hidden_at: None,
            })?;
        }
        for (n, t) in turns.iter().enumerate() {
            rows::put_record_on(c, &Dispatch {
                id: id(t), child_id: child_id(t.member), message: t.ask.into(), chat_session: crew.chat_session.clone(), run_id: t.run.into(), index: t.index, state: State::Completed,
                runner_session_id: Some(sid(t.member)), proposal_id: Some(pid(t.member)), turn: Some(t.turn), created_at: iso(t.from), sent_at: Some(iso(t.from)), finished_at: Some(iso(t.to)),
                result: Some(t.answer.into()), followup_at: Some(iso(t.to)), reported: true, new: Some(NewTopic { repo: Some(crew.repo.clone()), ..Default::default() }),
                crew: Some(CrewStep { crew_id: crew.id.clone(), member_id: member(t.member).id.clone(), job_id: JOB.into(), step: n + 1, auto: t.index != n + 1, check: t.verdict.is_some(), verdict: t.verdict, noted: true, ..Default::default() }),
                ..Default::default()
            })?;
        }
        let head = chat::header_on(c, &crew.chat_session)?.unwrap_or_default();
        chat::save_on(c, &crate::data::records::chat::ChatSession { created_at: iso(53), updated_at: iso(26), ..head }, &talk)
    })?;
    let learned = [
        p("The dev server only picks up a changed list endpoint after a restart; restart it before you look at the page.", "改了列表接口要重启开发服务，页面才拿到新数据；先重启再看页面。"),
        p("Times from the API can be null: check for that before you format one, or the page shows 1970.", "接口给的时间可能是空值：先判断再格式化，否则页面会显示 1970 年。"),
    ];
    notes::write(root, &crew.id, &member(1).id, Notes { notes: learned.map(|text| Note { at: iso(26), ..Note::new(text) }).into(), ..Default::default() })?;
    // Of the whole talk, as if the lead's session had just ended.
    handover::write(root, &crew.id, &Handover {
        at: iso(25), upto: talk.len() as i64, upto_at: talk.last().map(|m| m.at.clone()).unwrap_or_default(), replaces: String::new(),
        text: p("## What the owner wants\n- The note list shows when a note was last edited.\n\n## Jobs done\n- Last edit time in the list, on `zeno/note-edit-time`. Went back once: a note that was never edited showed \"1970\", now it shows no time. The tester passed it on the real page. Not pushed.\n\n## What you found out\n- A new field needs the backend first; the frontend cannot start before the endpoint returns it.",
            "## 主人要什么\n- 笔记列表能看到最后编辑时间。\n\n## 做过的活\n- 列表显示最后编辑时间，分支 `zeno/note-edit-time`。打回过一次：从没编辑过的笔记显示成 1970 年，现在不显示。测试在真页面上通过。还没推送。\n\n## 摸清的情况\n- 要加新字段时后端先做，接口返回了前端才能开始。").into(),
    })?;
    for m in 0..crew.members.len() { crews::set_child(root, &crew.id, &member(m).id, &child_id(m))?; }
    Ok(())
}
