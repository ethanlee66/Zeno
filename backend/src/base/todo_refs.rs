//! External work-item reference and URL parsing helpers for Markdown todos.
use crate::base::util::{first, matches};

const EXTERNAL_REF_TOKEN: &str = r"(?i)(?<![A-Za-z0-9_/:])(cnb:(?:pr|issue):[A-Za-z0-9_.\-]+(?:/[A-Za-z0-9_.\-]+)*#[0-9]+|gitlab:mr:(?:[A-Za-z0-9_.\-]+(?:/[A-Za-z0-9_.\-]+)*)?![0-9]+|gitlab:issue:(?:[A-Za-z0-9_.\-]+(?:/[A-Za-z0-9_.\-]+)*)?#[0-9]+|gitlab:todo:[0-9]+|github:(?:pr|issue):[A-Za-z0-9_.\-]+/[A-Za-z0-9_.\-]+#[0-9]+|feishu:task:[A-Za-z0-9_\-]{4,128}|wecom:(?:todo|approval):[A-Za-z0-9_\-]{2,128}|dingtalk:todo:[A-Za-z0-9_\-]{2,128}|commit:(?:[A-Za-z0-9_.\-]+(?:/[A-Za-z0-9_.\-]+)*@)?[0-9a-fA-F]{7,40}|deploy:[A-Za-z0-9][A-Za-z0-9_.\-:/]{0,119})(?![A-Za-z0-9_])";
const EXTERNAL_REF_URL: &str = r"https?://[A-Za-z0-9\-._~:/?#@!$&*+,;=%]+";
const WORK_ITEM_PREFIXES: &[&str] = &[
    "cnb:pr:", "cnb:issue:", "gitlab:mr:", "gitlab:issue:", "gitlab:todo:",
    "github:pr:", "github:issue:", "feishu:task:", "dingtalk:todo:",
];

fn all_digits(s: &str) -> bool { !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) }
fn id_chars(s: &str, min: usize, max: usize) -> bool { (min..=max).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')) }
pub(crate) fn push_ci_unique(out: &mut Vec<String>, val: String) { if !out.iter().any(|e| e.eq_ignore_ascii_case(&val)) { out.push(val); } }
fn pr_or_issue(seg: &str) -> Option<&'static str> { match seg { "pulls" | "pull" => Some("pr"), "issues" | "issue" => Some("issue"), _ => None } }
fn clean_repo_path(raw: &str) -> Option<String> {
    let p = raw.trim().trim_matches('/');
    let p = p.strip_suffix(".git").unwrap_or(p).trim_matches('/');
    let ok = !p.is_empty() && p.split('/').all(|s| !s.is_empty() && s != "." && s != ".." && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-')));
    ok.then(|| p.to_string())
}

fn url_to_external_ref(raw_url: &str) -> Option<String> {
    let trimmed = raw_url.trim().trim_end_matches(['.', ',', ';', ':', '!', '?']);
    if !trimmed.starts_with("https://") && !trimmed.starts_with("http://") { return None; }
    let url = reqwest::Url::parse(trimmed).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    let segs: Vec<&str> = url.path().trim_matches('/').split('/').filter(|s| !s.is_empty()).collect();
    if host == "cnb.cool" || host.ends_with(".cnb.cool") {
        let dash = segs.iter().position(|&s| s == "-")?;
        let (kind, num) = (pr_or_issue(segs.get(dash + 1)?)?, segs.get(dash + 2).copied().filter(|n| all_digits(n))?);
        return (dash >= 1).then(|| clean_repo_path(&segs[..dash].join("/"))).flatten().map(|r| format!("cnb:{kind}:{r}#{num}"));
    }
    if host == "github.com" || host == "www.github.com" {
        let (kind, num) = (pr_or_issue(segs.get(2)?)?, segs.get(3).copied().filter(|n| all_digits(n))?);
        let repo = clean_repo_path(&format!("{}/{}", segs[0], segs[1]))?;
        return repo.contains('/').then(|| format!("github:{kind}:{repo}#{num}"));
    }
    for (seg, kind, sep, need_hint) in [("merge_requests", "mr", '!', false), ("issues", "issue", '#', true)] {
        if let Some(pos) = segs.iter().position(|&s| s == seg) {
            if pos >= 1 && (!need_hint || (pos >= 2 && segs[pos - 1] == "-") || host.contains("gitlab")) && segs.get(pos + 1).is_some_and(|n| all_digits(n)) {
                let end = if segs[pos - 1] == "-" { pos - 1 } else { pos };
                if end >= 1 { return Some(format!("gitlab:{kind}:{}{sep}{}", clean_repo_path(&segs[..end].join("/"))?, segs[pos + 1])); }
            }
        }
    }
    None
}

fn normalize_matched_token(token: &str) -> Option<String> {
    let lower = token.to_ascii_lowercase();
    for (prefix, sep, allow_empty, need_slash) in [
        ("cnb:pr:", '#', false, false), ("cnb:issue:", '#', false, false),
        ("github:pr:", '#', false, true), ("github:issue:", '#', false, true),
        ("gitlab:mr:", '!', true, false), ("gitlab:issue:", '#', true, false),
    ] {
        if lower.starts_with(prefix) {
            let (repo_raw, num) = token[prefix.len()..].rsplit_once(sep)?;
            if !all_digits(num) { return None; }
            if repo_raw.is_empty() { return allow_empty.then(|| format!("{prefix}{sep}{num}")); }
            let repo = clean_repo_path(repo_raw)?;
            return (!need_slash || repo.contains('/')).then(|| format!("{prefix}{repo}{sep}{num}"));
        }
    }
    if lower.starts_with("gitlab:todo:") {
        let id = &token["gitlab:todo:".len()..];
        return all_digits(id).then(|| format!("gitlab:todo:{id}"));
    }
    for (prefix, min) in [("feishu:task:", 4), ("wecom:todo:", 2), ("wecom:approval:", 2), ("dingtalk:todo:", 2)] {
        if lower.starts_with(prefix) {
            let id = &token[prefix.len()..];
            return id_chars(id, min, 128).then(|| format!("{prefix}{id}"));
        }
    }
    if lower.starts_with("commit:") {
        let rest = &token["commit:".len()..];
        let (repo, sha_raw) = match rest.rsplit_once('@') { Some((r, s)) => (Some(clean_repo_path(r)?), s), None => (None, rest) };
        let sha_l = sha_raw.to_ascii_lowercase();
        let ok = (7..=40).contains(&sha_l.len()) && sha_l.bytes().all(|b| b.is_ascii_hexdigit());
        return ok.then(|| repo.map_or_else(|| format!("commit:{sha_l}"), |r| format!("commit:{r}@{sha_l}")));
    }
    if lower.starts_with("deploy:") {
        let id = token["deploy:".len()..].trim_end_matches(['.', ',', ';', ':']);
        let ok = !id.is_empty() && id.len() <= 120 && id.as_bytes()[0].is_ascii_alphanumeric()
            && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b':' | b'/'));
        return ok.then(|| format!("deploy:{id}"));
    }
    None
}

pub fn normalize_external_ref(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('`').trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) { return None; }
    if trimmed.starts_with("https://") || trimmed.starts_with("http://") { return url_to_external_ref(trimmed); }
    let trimmed = trimmed.trim_end_matches(['.', ',', ';', ':']);
    let m = first(EXTERNAL_REF_TOKEN, trimmed)?;
    if m.start != 0 || m.end != trimmed.len() { return None; }
    normalize_matched_token(&m.groups[1])
}

pub fn external_refs(text: &str) -> Vec<String> {
    if !text.contains(':') { return vec![]; }
    let tok_iter = matches(EXTERNAL_REF_TOKEN, text).into_iter()
        .filter_map(|m| normalize_matched_token(&m.groups[1]).map(|n| (m.start, n)));
    let url_iter = if text.contains("http") {
        matches(EXTERNAL_REF_URL, text).into_iter().filter_map(|m| url_to_external_ref(&m.groups[0]).map(|n| (m.start, n))).collect()
    } else { vec![] };
    let mut found: Vec<(usize, String)> = tok_iter.chain(url_iter).collect();
    found.sort_by_key(|(pos, _)| *pos);
    let mut out = vec![];
    for (_, norm) in found { push_ci_unique(&mut out, norm); }
    out
}

pub fn plain_urls(text: &str) -> Vec<String> {
    if !text.contains("http") { return vec![]; }
    let mut out = vec![];
    for m in matches(EXTERNAL_REF_URL, text) {
        let u = m.groups[0].trim().trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']']).to_string();
        if u.len() > 10 && url_to_external_ref(&u).is_none() && !out.contains(&u) {
            out.push(u);
        }
    }
    out
}

pub fn is_work_item_ref(norm_ref: &str) -> bool {
    let l = norm_ref.to_ascii_lowercase();
    WORK_ITEM_PREFIXES.iter().any(|p| l.starts_with(p))
}

pub fn format_external_refs_child(refs: &[String]) -> Option<String> {
    (!refs.is_empty()).then(|| format!("关联：{}", refs.iter().map(|r| format!("`{r}`")).collect::<Vec<_>>().join(" · ")))
}
