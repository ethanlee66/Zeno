//! Harvest-time code-change & verification-evidence assessment for dispatched turns.
//!
//! Combines lightweight git change signals (`verify::git_snap::proposal_changes`) and SQLite-filtered tool events
//! (`session_store::runner::turn_tool_events`) with concrete command-and-result extraction from the full unclipped
//! `DELIVERY.md` / final reply. Verbal claims without actual commands and observed pass outcomes never count as
//! verified, while non-code tasks and `plan_only` turns are never flagged.
use super::{git_snap, policy};
use crate::{
    base::util::{self, clip, redact_secrets},
    data::{records::{card::ActionProposal, task::Verification}, session_store::runner as runner_store},
    engines::task_session,
};
use fancy_regex::Regex;
use serde_json::Value;
use std::{collections::HashMap, path::Path, sync::LazyLock};

const MAX_CHANGED_FILES: usize = 8;
const MAX_EVIDENCE_ITEMS: usize = 4;
const EVIDENCE_LINE_CHARS: usize = 160;
const FOLLOWUP_RESULT_WINDOW: usize = 6;

/// Reusable harvest-time probe data for one proposal turn, computed once and shared across open dispatch records.
pub struct HarvestContext {
    design_ready: bool,
    git: git_snap::ProposalChanges,
    repo_gates: Vec<String>,
    tools: TurnToolSignals,
}

impl HarvestContext {
    /// Runs the lightweight git probe, repo gate lookup, and SQLite tool-event query once for `p`. `checks_only`: the turn
    /// was to check the code, not to change it, so a script it wrote elsewhere for that is no change.
    pub fn collect(root: &Path, p: &ActionProposal, checks_only: bool) -> Option<Self> {
        let r = p.receipt.as_ref()?;
        let design_ready = r.is_design_ready();
        if design_ready {
            return Some(Self {
                design_ready: true,
                git: git_snap::ProposalChanges::default(),
                repo_gates: vec![],
                tools: TurnToolSignals::default(),
            });
        }
        let git = git_snap::proposal_changes(root, p);
        let repo_gates = if r.repo_path.trim().is_empty() {
            vec![]
        } else {
            policy::check_commands(root, &r.repo_path)
        };
        let tools = inspect_turn_events(root, &r.session_id, r.turn + 1, Dirs { session: r.session_dir.as_deref(), worktree: r.worktree_path.as_deref(), checks_only }, &repo_gates);
        Some(Self { design_ready: false, git, repo_gates, tools })
    }

    /// Evaluates one dispatch record against the collected turn probes and full unclipped texts.
    /// Returns `None` for `plan_only` / `design_ready` turns.
    pub fn assess(&self, plan_only: bool, before_change_mark: Option<&str>, texts: &[Option<&str>]) -> Option<Verification> {
        if plan_only || self.design_ready {
            return None;
        }
        let git_changed = !self.git.files.is_empty()
            && before_change_mark.is_none_or(|before| self.git.fingerprint.as_deref() != Some(before));
        let code_changed = git_changed || self.tools.code_changed;
        if !code_changed {
            return Some(Verification { code_changed: false, changed_files: vec![], verified: false, evidence: vec![] });
        }

        let mut changed_files = Vec::new();
        if git_changed {
            for f in &self.git.files {
                push_unique(&mut changed_files, f.clone(), MAX_CHANGED_FILES);
            }
        }
        for f in &self.tools.edited_files {
            push_unique(&mut changed_files, f.clone(), MAX_CHANGED_FILES);
        }

        let evidence = self.evidence(texts);
        Some(Verification {
            code_changed: true,
            changed_files,
            verified: !evidence.is_empty(),
            evidence,
        })
    }

    /// The checks that were really run in the turn, with what came out of them.
    pub fn evidence(&self, texts: &[Option<&str>]) -> Vec<String> {
        let mut evidence = Vec::new();
        for ev in &self.tools.verified_cmds {
            push_unique(&mut evidence, ev.clone(), MAX_EVIDENCE_ITEMS);
        }
        // Skip full-text regex scanning once tool records already fill the evidence cap.
        if evidence.len() < MAX_EVIDENCE_ITEMS {
            for ev in extract_text_evidence(texts, &self.repo_gates, MAX_EVIDENCE_ITEMS) {
                push_unique(&mut evidence, ev, MAX_EVIDENCE_ITEMS);
                if evidence.len() >= MAX_EVIDENCE_ITEMS {
                    break;
                }
            }
        }
        evidence
    }
}

/// Convenience one-shot assessment for callers that do not share a [`HarvestContext`] across records.
pub fn assess(
    root: &Path,
    p: &ActionProposal,
    plan_only: bool,
    before_change_mark: Option<&str>,
    texts: &[Option<&str>],
) -> Option<Verification> {
    if plan_only {
        return None;
    }
    HarvestContext::collect(root, p, false)?.assess(false, before_change_mark, texts)
}

static VERIFY_CMD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)(?:",
        r"\br?cargo(?:\s+--\S+(?:\s+\S+)?)*\s+(?:test|check|clippy|build|nextest)\b",
        r"|\br?go(?:\s+--\S+(?:\s+\S+)?)*\s+(?:test|build|vet)\b",
        r"|\br?(?:pnpm|npm|yarn|bun)(?:\s+(?:--dir|--cwd|--prefix|--filter|-C|--pull)\s+\S+)*\s+(?:run\s+)?(?:test|build|typecheck|lint(?::\S+)?|check(?::\S+)?|verify)\b",
        r"|\b(?:vitest|jest|mocha|playwright|cypress|vue-tsc|eslint|pyright|mypy|flake8|pytest|ctest|shellcheck|hadolint)\b",
        r"|\b(?:tsc|biome|prettier)\s+(?:--noEmit|--check|check)\b",
        r"|\b(?:uv|ruv)(?:\s+--directory\s+\S+)*\s+run\s+(?:pytest|ruff\s+check|mypy|pyright|python3?\s+-m\s+(?:pytest|unittest))\b",
        r"|\bpython3?\s+-m\s+(?:pytest|unittest)\b",
        r"|\b(?:ruff\s+check|rgradle|(?:\./)?gradlew|gradle|mvn\s+(?:test|verify|package)|dotnet\s+(?:test|build)|swift\s+(?:test|build)|xcodebuild\s+test|bazel\s+test|buck2\s+test)\b",
        r"|\bmake\s+(?:test|check|build|lint|verify)\b",
        r"|\b(?:node\s+\S*check[-_](?:guardrails|i18n|ui)\S*|(?:\./|bash\s+|sh\s+)?scripts/(?:check|verify)\S*)\b",
        r"|\b(?:git\s+diff\s+--check|terraform\s+validate|helm\s+lint|nginx\s+-t|r?docker\s+(?:build|buildx\s+build)|curl\s+-\S*\s+https?://)\b",
        r")",
    ))
    .expect("verify command regex")
});

static NEGATED_CMD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)(?:",
        r"未执行|未运行|没运行|没跑|没有运行|没有执行|未跑|跳过|略过|无法运行|无法执行|未能运行|未能执行|尚未运行|尚未执行|未验证|尚未验证|待验证|暂未|建议运行|请运行|可运行|可以运行|如需验证",
        r"|\b(?:not\s+run|did\s+not\s+run|didn'?t\s+run|haven'?t\s+run|hasn'?t\s+run|not\s+executed|not\s+tested|not\s+verified|unverified|(?<!\b0\s)skipped|unable\s+to\s+run|could\s+not\s+run|cannot\s+run|can'?t\s+run|failed\s+to\s+run|please\s+run|you\s+can\s+run|should\s+run)\b",
        r")",
    ))
    .expect("negated command regex")
});

static UNVERIFIED_HEADING_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:未验证|未测试|未执行|待验证|\bunverified\b|\bnot\s+(?:verified|tested|run)\b|\bskipped\b|\bpending\s+verification\b)")
        .expect("unverified heading regex")
});

static PASS_OUTCOME_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)(?:",
        r"test\s+result:\s*ok\b",
        r"|\b\d+\s+passed\b",
        r"|\b0\s+(?:failed|errors?|warnings?|violations?)\b",
        r"|\bexit(?:\s+code)?\s*[:=]?\s*0\b",
        r"|\bexited(?:\s+with)?\s*(?:code\s*)?0\b",
        r"|\bstatus\s*[:=]?\s*0\b",
        r"|退出码\s*[:：=]?\s*`?0\b",
        r"|\b(?:all\s+)?(?:tests?|checks?)\s+passed\b",
        r"|\b(?:build\s+succeeded|compiled\s+successfully|succeeded)\b",
        r"|\bpass(?:ed)?\b",
        r"|(?:->|=>|[:：]|\()\s*ok\b",
        r"|\bok\.\s*\d+",
        r"|HTTP/\d(?:\.\d)?\s+200\b|\b200\s+OK\b",
        r"|✓|✅",
        r"|通过|构建成功|编译成功|无报错|零报错|0\s*报错|0\s*错误|0\s*失败|0\s*告警|正常返回|全部成功",
        r")",
    ))
    .expect("pass outcome regex")
});

static FAIL_OUTCOME_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)(?:",
        r"test\s+result:\s*failed\b",
        r"|\b[1-9]\d*\s+(?:failed|errors?|violations?)\b",
        r"|\bexit(?:\s+code)?\s*[:=]?\s*[1-9]\d*\b",
        r"|退出码\s*[:：=]?\s*`?[1-9]\d*\b",
        r"|\berror\[E\d+\]",
        r"|(?<!0\s)(?<!no\s)(?<!without\s)\bfailed\b",
        r"|未通过|不通过|测试失败|编译失败|构建失败|检查失败|校验失败|执行失败",
        r")",
    ))
    .expect("fail outcome regex")
});

fn re_hit(re: &Regex, text: &str) -> bool { re.is_match(text).unwrap_or(false) }

fn push_unique(list: &mut Vec<String>, item: String, cap: usize) {
    if list.len() < cap && !item.is_empty() && !list.contains(&item) {
        list.push(item);
    }
}

#[derive(Default)]
struct TurnToolSignals {
    code_changed: bool,
    edited_files: Vec<String>,
    verified_cmds: Vec<String>,
}

/// Where a turn worked, to tell its changes from its notes and scratch files.
#[derive(Clone, Copy)]
struct Dirs<'a> { session: Option<&'a str>, worktree: Option<&'a str>, checks_only: bool }

impl Dirs<'_> {
    fn in_worktree<'p>(&self, path: &'p str) -> Option<&'p str> {
        let dir = self.worktree.map(|w| w.trim().trim_end_matches('/')).filter(|w| !w.is_empty())?;
        path.trim().strip_prefix(dir)?.strip_prefix('/')
    }
    fn is_change(&self, path: &str) -> bool {
        let elsewhere = self.checks_only && self.worktree.is_some() && Path::new(path.trim()).is_absolute() && self.in_worktree(path).is_none();
        !elsewhere && !is_session_delivery_path(path, self.session)
    }
}

fn inspect_turn_events(
    root: &Path,
    session_id: &str,
    event_turn: u32,
    dirs: Dirs,
    repo_gates: &[String],
) -> TurnToolSignals {
    let mut out = TurnToolSignals::default();
    if session_id.trim().is_empty() {
        return out;
    }
    let Ok(turn_events) = runner_store::turn_tool_events(root, session_id, event_turn) else {
        return out;
    };
    if turn_events.is_empty() {
        return out;
    }

    let mut starts: HashMap<String, (Option<String>, Option<Value>)> = HashMap::new();
    for ev in &turn_events {
        if ev.kind == "tool_start"
            && let Some(id) = ev.step_id.as_deref()
        {
            starts.insert(id.to_string(), (ev.name.clone(), ev.arguments.clone()));
        }
    }

    let mut last_edit_idx: Option<usize> = None;
    let mut verified_with_idx: Vec<(usize, String)> = Vec::new();

    for (idx, ev) in turn_events.iter().enumerate() {
        let started = ev.step_id.as_deref().and_then(|id| starts.get(id));
        let name = ev
            .name
            .as_deref()
            .or_else(|| started.and_then(|(n, _)| n.as_deref()))
            .unwrap_or("");
        let args = ev.arguments.as_ref().or_else(|| started.and_then(|(_, a)| a.as_ref()));

        if is_file_edit_tool(name) && ev.ok != Some(false) {
            let paths = extract_edit_paths(args);
            if paths.is_empty() {
                if ev.kind == "tool_done" {
                    out.code_changed = true;
                    last_edit_idx = Some(idx);
                }
            } else {
                for p in paths {
                    if dirs.is_change(&p) {
                        out.code_changed = true;
                        last_edit_idx = Some(idx);
                        push_unique(&mut out.edited_files, dirs.in_worktree(&p).map_or_else(|| display_path(&p, dirs.session), |rel| clip(rel, 80)), MAX_CHANGED_FILES);
                    }
                }
            }
        }

        if ev.kind == "tool_done" && is_command_tool(name) && ev.ok != Some(false) {
            let cmd = extract_command(args).or_else(|| ev.summary.as_deref().map(str::trim).filter(|s| !s.is_empty()));
            if let Some(cmd) = cmd
                && contains_verification_command(cmd, repo_gates)
            {
                let summary = ev.summary.as_deref().unwrap_or("");
                if !re_hit(&FAIL_OUTCOME_RE, summary) {
                    let clean_cmd = clip(&util::clean(&redact_secrets(cmd)), 90);
                    let item = if summary.trim().is_empty() || summary.trim() == cmd.trim() {
                        format!("`{clean_cmd}` (ok)")
                    } else {
                        let sum = clip(&util::clean(&redact_secrets(summary)), 60);
                        format!("`{clean_cmd}` -> {sum}")
                    };
                    verified_with_idx.push((idx, clip(&item, EVIDENCE_LINE_CHARS)));
                }
            }
        }
    }

    for (idx, item) in verified_with_idx {
        if last_edit_idx.is_none_or(|edit_idx| idx > edit_idx) {
            push_unique(&mut out.verified_cmds, item, MAX_EVIDENCE_ITEMS);
        }
    }

    out
}

fn bare_tool_name(raw: &str) -> String {
    raw.trim()
        .rsplit([':', '/', '.'])
        .next()
        .unwrap_or(raw)
        .to_ascii_lowercase()
}

fn is_file_edit_tool(raw: &str) -> bool {
    matches!(
        bare_tool_name(raw).as_str(),
        "edit_file"
            | "write_file"
            | "write_to_file"
            | "create_file"
            | "delete_file"
            | "multi_edit"
            | "multiedit"
            | "replace_file_content"
            | "multi_replace_file_content"
            | "apply_patch"
            | "patch"
            | "edit"
            | "write"
            | "notebookedit"
            | "notebook_edit"
            | "str_replace_editor"
            | "str_replace_based_edit_tool"
    )
}

fn is_command_tool(raw: &str) -> bool {
    matches!(
        bare_tool_name(raw).as_str(),
        "run_command"
            | "bash"
            | "shell"
            | "shell_command"
            | "exec_command"
            | "execute_command"
            | "run_shell_command"
            | "terminal"
            | "command"
            | "exec"
    )
}

fn extract_edit_paths(args: Option<&Value>) -> Vec<String> {
    let Some(obj) = args.and_then(Value::as_object) else {
        return vec![];
    };
    let mut out = Vec::new();
    for key in ["Path", "path", "file_path", "target_file", "TargetFile", "filename", "file"] {
        if let Some(p) = obj.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            out.push(p.to_string());
        }
    }
    for key in ["patch", "input", "diff"] {
        if let Some(patch) = obj.get(key).and_then(Value::as_str) {
            for line in patch.lines() {
                for prefix in ["*** Update File: ", "*** Add File: ", "*** Delete File: ", "+++ b/"] {
                    if let Some(rest) = line.strip_prefix(prefix).map(str::trim).filter(|s| !s.is_empty() && *s != "/dev/null") {
                        out.push(rest.to_string());
                    }
                }
            }
        }
    }
    out
}

fn extract_command(args: Option<&Value>) -> Option<&str> {
    let obj = args?.as_object()?;
    for key in ["CommandLine", "command", "cmd", "script", "input"] {
        if let Some(s) = obj.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            return Some(s);
        }
    }
    None
}

fn is_session_delivery_path(raw: &str, session_dir: Option<&str>) -> bool {
    let norm = raw.trim().replace('\\', "/");
    let rel = session_dir
        .map(|d| d.trim().replace('\\', "/"))
        .filter(|d| !d.is_empty())
        .and_then(|d| norm.strip_prefix(&format!("{}/", d.trim_end_matches('/'))).map(str::to_string))
        .unwrap_or_else(|| norm.trim_start_matches("./").to_string());
    rel == task_session::DELIVERY_MD
        || rel.ends_with(&format!("/{}", task_session::DELIVERY_MD))
        || rel.starts_with(&format!("{}/", task_session::DELIVERABLES_DIR))
        || rel.contains(&format!("/{}/", task_session::DELIVERABLES_DIR))
}

fn display_path(raw: &str, session_dir: Option<&str>) -> String {
    let norm = raw.trim().replace('\\', "/");
    if let Some(d) = session_dir.map(|d| d.trim().replace('\\', "/")).filter(|d| !d.is_empty())
        && let Some(rel) = norm.strip_prefix(&format!("{}/", d.trim_end_matches('/')))
    {
        return clip(rel, 80);
    }
    let segs: Vec<&str> = norm.split('/').filter(|s| !s.is_empty()).collect();
    if segs.len() > 3 && norm.starts_with('/') {
        clip(&segs[segs.len() - 3..].join("/"), 80)
    } else {
        clip(&norm, 80)
    }
}

pub(crate) fn contains_verification_command(line: &str, repo_gates: &[String]) -> bool {
    if re_hit(&VERIFY_CMD_RE, line) {
        return true;
    }
    let lower = line.to_ascii_lowercase();
    repo_gates.iter().any(|gate| {
        let g = gate.trim().to_ascii_lowercase();
        !g.is_empty() && lower.contains(&g)
    })
}

/// Extracts up to `limit` concise verification-evidence lines (command + observed pass outcome) from full unclipped
/// text, stopping immediately once `limit` is reached.
pub(crate) fn extract_text_evidence(texts: &[Option<&str>], repo_gates: &[String], limit: usize) -> Vec<String> {
    let mut out = Vec::new();
    if limit == 0 {
        return out;
    }
    for raw in texts.iter().flatten() {
        if out.len() >= limit {
            return out;
        }
        let redacted = redact_secrets(raw);
        let lines: Vec<&str> = redacted.lines().collect();
        let mut in_unverified_section = false;
        let mut in_fence = false;

        for (idx, line) in lines.iter().enumerate() {
            if out.len() >= limit {
                return out;
            }
            let trimmed = line.trim();
            if trimmed.starts_with("```") {
                in_fence = !in_fence;
                continue;
            }
            if !in_fence && trimmed.starts_with('#') {
                in_unverified_section = re_hit(&UNVERIFIED_HEADING_RE, trimmed);
                continue;
            }
            if in_unverified_section || trimmed.is_empty() {
                continue;
            }
            if !contains_verification_command(trimmed, repo_gates) {
                continue;
            }
            if re_hit(&NEGATED_CMD_RE, trimmed) {
                continue;
            }
            if in_fence && prev_prose_negated(&lines, idx) {
                continue;
            }
            if re_hit(&PASS_OUTCOME_RE, trimmed) && !re_hit(&FAIL_OUTCOME_RE, trimmed) {
                let clean = clip(&util::clean(trimmed), EVIDENCE_LINE_CHARS);
                push_unique(&mut out, clean, limit);
                continue;
            }
            if let Some(obs) = find_following_pass_result(&lines, idx + 1) {
                let cmd_part = clip(&util::clean(trimmed), 80);
                let obs_part = clip(&util::clean(obs), 70);
                push_unique(&mut out, clip(&format!("{cmd_part} -> {obs_part}"), EVIDENCE_LINE_CHARS), limit);
            }
        }
    }
    out
}

fn prev_prose_negated(lines: &[&str], idx: usize) -> bool {
    let mut seen_fence = false;
    for l in lines[..idx].iter().rev().take(4) {
        let t = l.trim();
        if t.is_empty() {
            continue;
        }
        if t.starts_with("```") {
            seen_fence = true;
            continue;
        }
        if seen_fence {
            return re_hit(&NEGATED_CMD_RE, t) || re_hit(&UNVERIFIED_HEADING_RE, t);
        }
    }
    false
}

fn find_following_pass_result<'a>(lines: &[&'a str], start: usize) -> Option<&'a str> {
    let mut non_empty = 0usize;
    let mut saw_fail = false;
    let mut first_pass = None;
    for line in lines.get(start..).unwrap_or(&[]) {
        let t = line.trim();
        if t.is_empty() || t.starts_with("```") {
            continue;
        }
        if t.starts_with('#') || re_hit(&NEGATED_CMD_RE, t) {
            break;
        }
        non_empty += 1;
        if re_hit(&FAIL_OUTCOME_RE, t) {
            saw_fail = true;
        } else if re_hit(&PASS_OUTCOME_RE, t) && first_pass.is_none() {
            first_pass = Some(t);
        }
        if non_empty >= FOLLOWUP_RESULT_WINDOW {
            break;
        }
    }
    (!saw_fail).then_some(first_pass).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        base::i18n::Locale,
        data::{
            git_tools::tests::{g, repo_with_worktree}, next_input,
            records::{card::{ActionProposal, SessionExecutionReceipt, SessionProposalPayload}, task}, session_store,
        },
    };
    use serde_json::json;
    use std::fs;

    #[test]
    fn extract_text_evidence_distinguishes_real_runs_from_verbal_claims_negations_and_failures() {
        let ok1 = extract_text_evidence(
            &[Some("已完成修改。\n- 执行 `rcargo test --manifest-path backend/Cargo.toml`：test result: ok. 18 passed; 0 failed")],
            &[],
            MAX_EVIDENCE_ITEMS,
        );
        assert_eq!(ok1.len(), 1, "{ok1:?}");
        assert!(ok1[0].contains("rcargo test") && ok1[0].contains("18 passed"));

        let ok2 = extract_text_evidence(
            &[Some("## Verification\n```bash\npnpm --dir web run typecheck\n```\nOutput:\n```text\nexit code 0\n```")],
            &[],
            MAX_EVIDENCE_ITEMS,
        );
        assert_eq!(ok2.len(), 1, "{ok2:?}");
        assert!(ok2[0].contains("pnpm --dir web run typecheck") && ok2[0].contains("exit code 0"));

        let ok3 = extract_text_evidence(
            &[Some("运行 `./scripts/custom-gate.sh` 校验通过")],
            &["./scripts/custom-gate.sh".into()],
            MAX_EVIDENCE_ITEMS,
        );
        assert_eq!(ok3.len(), 1, "{ok3:?}");

        let verbal = extract_text_evidence(&[Some("已修复登录超时问题，改动已自测全部通过。")], &[], MAX_EVIDENCE_ITEMS);
        assert!(verbal.is_empty(), "verbal claim must not count as verified: {verbal:?}");

        let negated = extract_text_evidence(
            &[Some("已修改代码。\n未验证项：因本地缺依赖，未执行 `rcargo test`（预期通过）。")],
            &[],
            MAX_EVIDENCE_ITEMS,
        );
        assert!(negated.is_empty(), "negated command must not count as verified: {negated:?}");

        let under_heading = extract_text_evidence(
            &[Some("## 改动\n更新了 auth.rs\n\n## 未验证项\n- `rcargo test`（上次通过，本次未跑）")],
            &[],
            MAX_EVIDENCE_ITEMS,
        );
        assert!(under_heading.is_empty(), "unverified section must not count: {under_heading:?}");

        let failed = extract_text_evidence(
            &[Some("执行 `rcargo test --manifest-path backend/Cargo.toml`\ntest result: FAILED. 10 passed; 2 failed")],
            &[],
            MAX_EVIDENCE_ITEMS,
        );
        assert!(failed.is_empty(), "failed test run must not count as verified: {failed:?}");

        // Nothing skipped is no gap, and the exit code may be set as code.
        let listed = extract_text_evidence(&[Some("- 执行 `npm run check`：\n  - 退出码：`0`\n  - 测试结果：`5 pass / 0 fail / 0 skipped`")], &[], MAX_EVIDENCE_ITEMS);
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert!(extract_text_evidence(&[Some("- 执行 `npm run check`：\n  - 退出码：`1`")], &[], MAX_EVIDENCE_ITEMS).is_empty());
        assert!(extract_text_evidence(&[Some("- `npm test` skipped, all passed before")], &[], MAX_EVIDENCE_ITEMS).is_empty());

        // Early exit once limit is filled.
        let many = (1..=8)
            .map(|i| format!("- 执行 `rcargo test case_{i}`：test result: ok. {i} passed; 0 failed"))
            .collect::<Vec<_>>()
            .join("\n");
        let capped = extract_text_evidence(&[Some(&many)], &[], MAX_EVIDENCE_ITEMS);
        assert_eq!(capped.len(), MAX_EVIDENCE_ITEMS);
        assert!(capped.iter().all(|l| !l.contains("case_5")));
    }

    #[test]
    fn a_scratch_script_of_a_checker_is_no_change() {
        let dirs = |checks_only| Dirs { session: Some("/s/run"), worktree: Some("/w/shop/"), checks_only };
        for (path, builder, checker) in [("/w/shop/web/app.js", true, true), ("web/app.js", true, true), ("/w/scratch/e2e.mjs", true, false), ("/w/shop-old/a.js", true, false), ("/s/run/DELIVERY.md", false, false)] {
            assert_eq!((dirs(false).is_change(path), dirs(true).is_change(path)), (builder, checker), "{path}");
        }
        assert_eq!(dirs(false).in_worktree("/w/shop/web/app.js"), Some("web/app.js"));
    }

    #[test]
    fn assess_detects_git_worktree_changes_and_tracks_multiturn_baseline() {
        let tmp = util::test_root();
        let r = tmp.path();
        let (repo, wt, base) = repo_with_worktree(r, "zeno/verify-a");
        fs::write(wt.join("src/lib.rs"), "pub fn a() { let _ = 1; }\n").unwrap();

        let mut p = ActionProposal {
            id: "p_v1".into(),
            domain: "work".into(),
            payload: SessionProposalPayload {
                repo_path: repo.to_string_lossy().into_owned(),
                workspace_kind: task::WORKTREE.into(),
                use_worktree: true,
                ..Default::default()
            },
            receipt: Some(SessionExecutionReceipt {
                session_id: "ext-v1".into(),
                repo_path: repo.to_string_lossy().into_owned(),
                worktree_path: Some(wt.to_string_lossy().into_owned()),
                branch: Some("zeno/verify-a".into()),
                worktree: Some("main".into()),
                base_sha: Some(base),
                turn: 0,
                ..Default::default()
            }),
            ..Default::default()
        };

        let v_unverified = assess(r, &p, false, None, &[Some("已改完 src/lib.rs，没问题。")]).unwrap();
        assert!(v_unverified.code_changed && !v_unverified.verified && v_unverified.changed_files == ["src/lib.rs"], "{v_unverified:?}");

        let v_ok = assess(r, &p, false, None, &[Some("改动 src/lib.rs。\n验证：`rcargo test` -> test result: ok. 5 passed; 0 failed")]).unwrap();
        assert!(v_ok.code_changed && v_ok.verified && !v_ok.evidence.is_empty(), "{v_ok:?}");

        // Follow-up Q&A turn with unchanged git fingerprint -> code_changed=false.
        let fp = git_snap::proposal_changes(r, &p).fingerprint;
        p.receipt.as_mut().unwrap().turn = 1;
        let v_qa = assess(r, &p, false, fp.as_deref(), &[Some("刚才修改是因为超时阈值过短。")]).unwrap();
        assert!(!v_qa.code_changed, "unchanged worktree on follow-up Q&A must not flag unverified: {v_qa:?}");

        // Follow-up edits file and commits -> fingerprint changes -> code_changed=true again.
        fs::write(wt.join("src/lib.rs"), "pub fn a() { let _ = 2; }\n").unwrap();
        g(&wt, &["commit", "-qam", "follow-up tweak"]);
        let v_tweak = assess(r, &p, false, fp.as_deref(), &[Some("按要求改成了 2。")]).unwrap();
        assert!(v_tweak.code_changed && !v_tweak.verified, "{v_tweak:?}");
    }

    #[test]
    fn assess_detects_tool_edits_recovers_past_1000_stream_events_and_early_exits_when_tool_evidence_full() {
        let tmp = util::test_root();
        let r = tmp.path();
        let sdir = r.join("session_dir");
        fs::create_dir_all(&sdir).unwrap();
        let proposal = |sid: &str| ActionProposal {
            id: format!("p_{sid}"),
            domain: "work".into(),
            payload: SessionProposalPayload { workspace_kind: task::SESSION_DIR.into(), use_worktree: false, ..Default::default() },
            receipt: Some(SessionExecutionReceipt {
                session_id: sid.into(),
                session_dir: Some(sdir.to_string_lossy().into_owned()),
                turn: 0,
                ..Default::default()
            }),
            ..Default::default()
        };

        // 1. Non-code task writing only DELIVERY.md & deliverables/report.md -> code_changed=false.
        session_store::seed_runner(
            r, "rs-noncode", json!({"state": "completed", "turn_count": 1}), vec![],
            vec![
                json!({"turn": 1, "kind": "tool_start", "step_id": "s1", "name": "write_file", "arguments": {"Path": sdir.join("DELIVERY.md").to_string_lossy()}}),
                json!({"turn": 1, "kind": "tool_done", "step_id": "s1", "name": "write_file", "ok": true}),
                json!({"turn": 1, "kind": "tool_start", "step_id": "s2", "name": "write_file", "arguments": {"Path": sdir.join("deliverables/report.md").to_string_lossy()}}),
                json!({"turn": 1, "kind": "tool_done", "step_id": "s2", "name": "write_file", "ok": true}),
            ],
        );
        let v_noncode = assess(r, &proposal("rs-noncode"), false, None, &[Some("调研完成，见 deliverables/report.md。")]).unwrap();
        assert!(!v_noncode.code_changed, "{v_noncode:?}");

        // 2. Config edit followed by > 1,100 streaming text/thinking events: early tool events are still found via SQLite filter!
        let mut long_stream = vec![
            json!({"turn": 1, "kind": "tool_start", "step_id": "e1", "name": "edit_file", "arguments": {"path": "config/app.toml"}}),
            json!({"turn": 1, "kind": "tool_done", "step_id": "e1", "name": "edit_file", "ok": true}),
        ];
        for i in 0..1_150 {
            long_stream.push(json!({"turn": 1, "kind": if i % 2 == 0 { "thinking" } else { "text" }, "text": format!("chunk {i}")}));
        }
        session_store::seed_runner(r, "rs-long-stream", json!({"state": "completed", "turn_count": 1}), vec![], long_stream);
        let v_long = assess(r, &proposal("rs-long-stream"), false, None, &[Some("已更新配置并确认正常。")]).unwrap();
        assert!(v_long.code_changed && !v_long.verified && v_long.changed_files == ["config/app.toml"], "{v_long:?}");

        // 3. Test ran BEFORE the final edit -> stale test discarded -> verified=false.
        session_store::seed_runner(
            r, "rs-stale", json!({"state": "completed", "turn_count": 1}), vec![],
            vec![
                json!({"turn": 1, "kind": "tool_start", "step_id": "t1", "name": "run_command", "arguments": {"CommandLine": "rcargo test"}}),
                json!({"turn": 1, "kind": "tool_done", "step_id": "t1", "name": "run_command", "ok": true, "summary": "test result: ok. 12 passed; 0 failed"}),
                json!({"turn": 1, "kind": "tool_start", "step_id": "e2", "name": "edit_file", "arguments": {"path": "src/main.rs"}}),
                json!({"turn": 1, "kind": "tool_done", "step_id": "e2", "name": "edit_file", "ok": true}),
            ],
        );
        let v_stale = assess(r, &proposal("rs-stale"), false, None, &[Some("已改完 src/main.rs。")]).unwrap();
        assert!(v_stale.code_changed && !v_stale.verified, "test before final edit is stale: {v_stale:?}");

        // 4. Full tool evidence (4 passing commands after edit) skips text scanning cleanly and caps at MAX_EVIDENCE_ITEMS.
        let mut full_events = vec![
            json!({"turn": 1, "kind": "tool_start", "step_id": "e1", "name": "edit_file", "arguments": {"path": "src/main.rs"}}),
            json!({"turn": 1, "kind": "tool_done", "step_id": "e1", "name": "edit_file", "ok": true}),
        ];
        for i in 1..=4 {
            full_events.push(json!({"turn": 1, "kind": "tool_start", "step_id": format!("t{i}"), "name": "run_command", "arguments": {"CommandLine": format!("rcargo test suite_{i}")}}));
            full_events.push(json!({"turn": 1, "kind": "tool_done", "step_id": format!("t{i}"), "name": "run_command", "ok": true, "summary": "test result: ok. 5 passed; 0 failed"}));
        }
        session_store::seed_runner(r, "rs-full-tools", json!({"state": "completed", "turn_count": 1}), vec![], full_events);
        let v_full = assess(
            r,
            &proposal("rs-full-tools"),
            false,
            None,
            &[Some("额外文本验证：`pnpm run typecheck` -> exit code 0")],
        )
        .unwrap();
        assert!(v_full.code_changed && v_full.verified && v_full.evidence.len() == MAX_EVIDENCE_ITEMS, "{v_full:?}");
        assert!(v_full.evidence.iter().all(|e| !e.contains("pnpm run typecheck")), "text scan skipped once tool evidence is full: {:?}", v_full.evidence);
    }

    #[test]
    fn plan_only_skips_verification_and_clip_middle_preserves_head_tail_and_small_caps() {
        let tmp = util::test_root();
        let p = ActionProposal {
            id: "p_plan".into(),
            domain: "work".into(),
            receipt: Some(SessionExecutionReceipt { design_phase: Some("design_ready".into()), ..Default::default() }),
            ..Default::default()
        };
        assert!(assess(tmp.path(), &p, true, None, &[Some("方案如下")]).is_none());

        let plan_zh = next_input::with_reminder(Locale::ZhCn, "请给方案", false, true, false);
        let plan_en = next_input::with_reminder(Locale::En, "Give a plan", false, true, false);
        let code_zh = next_input::with_reminder(Locale::ZhCn, "修复超时", false, false, false);
        let code_en = next_input::with_reminder(Locale::En, "Fix timeout", false, false, false);
        assert!(!plan_zh.contains("验证命令") && !plan_en.contains("verification commands"));
        assert!(code_zh.contains("验证命令") && code_zh.contains("未验证项及原因"));
        assert!(code_en.contains("verification commands") && code_en.contains("unverified items"));

        // Long output (> 4000 chars) keeps both opening conclusion and trailing verification evidence.
        let long = format!(
            "HEAD-CONCLUSION: 修复了超时重试逻辑。\n{}\nTAIL-VERIFY: `rcargo test --manifest-path backend/Cargo.toml` -> test result: ok. 42 passed; 0 failed",
            "中间排查过程日志与背景说明。".repeat(320),
        );
        assert!(long.chars().count() > 4_000);
        let clipped = util::clip_middle(&long, 4_000);
        assert!(clipped.chars().count() <= 4_000, "len={}", clipped.chars().count());
        assert!(clipped.contains("HEAD-CONCLUSION") && clipped.contains("TAIL-VERIFY") && clipped.contains("\n…\n"), "{clipped}");

        // Small caps (< 32) fall back cleanly without exceeding max_chars.
        assert_eq!(util::clip_middle("abcdef", 0), "");
        assert!(util::clip_middle("abcdefghijklmnopqrstuvwxyz0123456789", 10).chars().count() <= 10);
        assert!(util::clip_middle("abcdefghijklmnopqrstuvwxyz0123456789", 32).chars().count() <= 32);
    }
}
