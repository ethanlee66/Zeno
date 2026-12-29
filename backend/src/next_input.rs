//! The owner's next input in a Todo / task session (docs/design/owner-habits.md).
//!
//! * Every agent reply ends with a fenced `zeno-next` block: the one line the owner will most likely send next. [`extract`]
//!   takes it out of the reply; the console turns it into a button. What only the owner can decide is not guessed.
//! * Merging, pushing and publishing need the owner to name them ([`authorizes_release`]); otherwise the session's
//!   `git push` is locked ([`push_lock_env`]).
//! * [`stats`] compares the predictions with what the owner really sent, per domain.
use crate::i18n::Locale;
use crate::{brain::providers, prompts, util::{self, Result}};
use fancy_regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// Info string of the fenced block.
pub const FENCE: &str = "zeno-next";
/// Longer predictions are dropped: a button holds one short line.
const TEXT_MAX: usize = 60;
const KINDS: &[&str] = &["accept", "continue", "check", "explain", "verify", "release"];

/// The owner typed the message.
pub const VIA_OWNER: &str = "owner";
/// The owner clicked the suggested line without changing it.
pub const VIA_SUGGESTED: &str = "suggested";
/// Zeno wrote the message (card prompts, rework, design follow-ups).
pub const VIA_ZENO: &str = "zeno";
/// Ask Zeno passed on what the owner asked for in a chat (`crate::dispatch`): not the owner's words, so it teaches no
/// habit and never unlocks a push.
pub const VIA_DISPATCH: &str = "zeno_chat";
/// The owner clicked an action of a to-do's card (`crate::todo_card`). Zeno worded it, so the same holds as for
/// [`VIA_DISPATCH`].
pub const VIA_CARD: &str = "card";

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct NextInput {
    pub kind: String,
    pub text: String,
}

fn one_line(raw: &str) -> String {
    providers::redact_secrets(&raw.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn parse(raw: &str) -> Option<NextInput> {
    let v: Value = serde_json::from_str(raw.trim()).ok()?;
    let mut kind = util::s(&v["kind"]).trim().to_ascii_lowercase();
    let text = one_line(v["text"].as_str().unwrap_or(""));
    // An unknown kind is not a prediction.
    if text.is_empty() || !KINDS.contains(&kind.as_str()) || text.chars().count() > TEXT_MAX { return None; }
    if authorizes_release(&text) { kind = "release".into(); }
    // A release button must name the action it authorizes.
    else if kind == "release" { return None; }
    Some(NextInput { kind, text })
}

/// Splits a reply into its visible text and the prediction. The last block wins; every block (also one cut off by a
/// stop) is removed. A `zeno-next` fence nested in other prose is only recognised at the start of a line.
pub fn extract(content: &str) -> (String, Option<NextInput>) {
    if !content.contains(FENCE) { return (content.to_string(), None); }
    let (mut body, mut block, mut next) = (Vec::new(), None::<String>, None);
    for line in content.lines() {
        let t = line.trim();
        match block.as_mut() {
            Some(_) if t.starts_with("```") => { next = parse(&block.take().unwrap_or_default()); }
            Some(b) => { b.push_str(line); b.push('\n'); }
            None if t.strip_prefix("```").is_some_and(|i| i.trim() == FENCE) => block = Some(String::new()),
            None => body.push(line),
        }
    }
    if let Some(b) = block { next = parse(&b); }
    (body.join("\n").trim_end().to_string(), next)
}

/// Same line after dropping spacing, case and closing punctuation.
pub fn same_text(a: &str, b: &str) -> bool {
    let norm = |t: &str| t.chars().filter(|c| !c.is_whitespace() && !"，。！？、,.!?~～".contains(*c)).flat_map(char::to_lowercase).collect::<String>();
    let (a, b) = (norm(a), norm(b));
    !a.is_empty() && a == b
}

// ---------------------------------------------------------------------------
// Release gate
// ---------------------------------------------------------------------------

/// Words that name a merge, push or release. Uses such as "发布后…", "上线时间" or "release notes" only talk about one.
static RELEASE: LazyLock<Regex> = LazyLock::new(|| Regex::new(concat!(
    r"(?i)(?:",
    r"(?<!已)(?<!已经)(?<!刚)(?<!刚才)(?<!上次)(?<!没)(?<!没有)(?<!未)(?<!正在)(?<!怎么)(?<!如何)(?<!为什么)",
    r"(?:合并(?!单元格|重复|同类|成|为|冲突)|推送(?!通知|消息|服务)|发布|上线|部署|发版)",
    r"(?!之?[前后]|时|的|过|失败|成功|记录|文档|说明|流程|状态|计划|方案|清单|脚本|日期|环境|配置|版本)",
    r"|合[到入进]\s*(?:main|master|dev|主干|主分支|线上|生产|\S{0,30}\s*分支)",
    r"|推(?:到|去)\s*(?:main|master|dev|origin|远端|远程|线上|生产|git|仓库|\S{0,30}\s*分支)|推上去",
    r"|(?<![a-z])(?:merge(?! conflict)|push(?! notification)|deploy|publish|release(?! note)|ship it|go live)(?![a-z])",
    r")")).expect("release pattern"));
static NEGATED: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)不|别|勿|禁止|没让|无需|(?<![a-z])(?:don'?t|don’t|not|never|without|no need)(?![a-z])").expect("negation pattern"));
static QUESTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)[?？]\s*$|[吗么嘛呢没]\s*$|没有\s*$|要不要|是不是|有没有|能不能|可不可以|是否|需不需要|^\s*(?:did|do|does|is|are|was|were|has|have|should|how|why|what|when|which)(?![a-z])").expect("question pattern"));
static REQUEST: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)帮我|请|麻烦|(?<![a-z])(?:please|can you|could you|would you)(?![a-z])").expect("request pattern"));
/// Clause ends, plus words after which an earlier negation no longer applies.
static CLAUSE: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)(?<=[，。；！？,;!?\n])|(?<=\.\s)|(?=然后|但是|而是)|(?=\s(?:then|but)\s)").expect("clause pattern"));

fn hit(re: &Regex, text: &str) -> bool { re.is_match(text).unwrap_or(false) }

/// True when the owner's own words name a merge, push or release ("合到 main 推送", "please deploy it"). Agreement
/// ("可以", "继续", "按建议的来"), negations and plain questions ("你已经发布了？") do not count. When unsure: false,
/// because the owner can still authorize with one click.
pub fn authorizes_release(text: &str) -> bool {
    let mut starts = vec![0];
    starts.extend(CLAUSE.find_iter(text).filter_map(|m| m.ok()).map(|m| m.start()));
    starts.push(text.len());
    starts.windows(2).any(|w| {
        let clause = &text[w[0]..w[1]];
        let Ok(Some(m)) = RELEASE.find(clause) else { return false };
        !hit(&NEGATED, &clause[..m.start()]) && (!hit(&QUESTION, clause) || hit(&REQUEST, clause))
    })
}

/// Trusted words of a card the owner approved: its title and task text without the untrusted background block.
pub fn card_authorizes_release(title: &str, prompt: &str) -> bool {
    use crate::untrusted::{BEGIN, END};
    let (mut trusted, mut rest) = (format!("{title}\n"), prompt);
    while let Some((before, after)) = rest.split_once(BEGIN) {
        trusted.push_str(before);
        rest = after.split_once(END).map_or("", |(_, tail)| tail);
    }
    trusted.push_str(rest);
    authorizes_release(&trusted)
}

/// Makes `git push` fail in a session the owner has not authorized to release. The empty prefix matches every push URL
/// and rewrites it to a transport git does not have; fetching keeps working. A remote with its own `pushurl` skips
/// that rewrite, so `repos` are checked for one and it is cleared. This stops an unasked push, not an agent that works
/// around it on purpose.
pub fn push_lock_env(root: &Path, repos: &[PathBuf]) -> BTreeMap<String, String> {
    let mut pairs = vec![("url.zeno-push-locked://.pushInsteadOf".to_string(), String::new())];
    for repo in repos {
        let out = crate::merge_watch::git_out(root, repo, &["config", "--name-only", "--get-regexp", r"^remote\..*\.pushurl$"], 5.0);
        for key in out.stdout.lines().map(str::trim).filter(|k| !k.is_empty()) {
            if !pairs.iter().any(|(k, _)| k == key) { pairs.push((key.to_string(), String::new())); }
        }
    }
    let first: usize = std::env::var("GIT_CONFIG_COUNT").ok().and_then(|n| n.parse().ok()).unwrap_or(0);
    let mut env = BTreeMap::from([("GIT_CONFIG_COUNT".to_string(), (first + pairs.len()).to_string())]);
    for (i, (key, value)) in pairs.into_iter().enumerate() {
        env.insert(format!("GIT_CONFIG_KEY_{}", first + i), key);
        env.insert(format!("GIT_CONFIG_VALUE_{}", first + i), value);
    }
    env
}

/// First line of the note added to every follow-up; the owner never sees the note.
fn reminder_head(loc: Locale) -> &'static str { prompts::text(loc, "session.handoff.reminder.head") }

/// The follow-up as the agent gets it. A resumed session only has the rules of its first turn, so the boundary and the
/// `zeno-next` contract are repeated here. `external`: a plugin's session, where nothing locks `git push`.
pub fn with_reminder(loc: Locale, message: &str, release_ok: bool, plan_only: bool, external: bool) -> String {
    let lock = if external { "" } else { prompts::text(loc, "session.handoff.reminder.push_lock") };
    let gate = prompts::tr(loc, match (plan_only, release_ok) {
        (true, _) => "session.handoff.reminder.plan",
        (false, true) => "session.handoff.reminder.open",
        (false, false) => "session.handoff.reminder.locked",
    }, &[("push_lock", lock)]);
    format!("{}\n\n{}\n{gate}\n{}", message.trim_end(), reminder_head(loc), prompts::text(loc, "session.handoff.reminder.next"))
}

/// Removes the note again from the messages an external runner returns.
pub fn without_reminder(text: &str) -> &str {
    [Locale::ZhCn, Locale::En].iter().filter_map(|l| text.find(reminder_head(*l))).min().map_or(text, |i| text[..i].trim_end())
}

// ---------------------------------------------------------------------------
// Hit rate
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct DomainStats {
    /// Predictions the owner answered.
    pub answered: usize,
    /// … with exactly the predicted line, clicked or typed.
    pub hits: usize,
}

/// `domain → hits / answered`, counted from the session transcripts. Messages Zeno sent are no answer.
pub fn stats(root: &Path) -> Result<BTreeMap<String, DomainStats>> {
    let mut out: BTreeMap<String, DomainStats> = BTreeMap::new();
    for (meta, msgs) in crate::session_store::runner::transcripts(root, |m| !m.is_chat() && m.domain.is_some())? {
        let Some(domain) = meta.domain else { continue };
        for pair in msgs.windows(2) {
            let (Some(next), true) = (pair[0].next.as_ref().filter(|n| !n.text.is_empty()), pair[1].role == "user") else { continue };
            if !matches!(pair[1].via.as_deref(), Some(VIA_OWNER | VIA_SUGGESTED)) { continue; }
            let st = out.entry(domain.clone()).or_default();
            st.answered += 1;
            st.hits += usize::from(same_text(&next.text, &pair[1].text));
        }
    }
    Ok(out)
}

/// `GET /api/sessions/next_stats`.
pub fn stats_api(root: &Path) -> Result<(u16, Value)> {
    Ok((200, json!({"ok": true, "domains": stats(root)?})))
}

#[cfg(test)]
mod tests;
