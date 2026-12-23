//! Per-todo artifacts agents attach (`state/artifacts/<domain>/<todo_id>.json`).
use crate::{brain::providers, todos::{Todo, Todos}, util::{self, Lock, Result}};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub const KINDS: &[&str] = &["reply_draft", "code_analysis", "checklist", "summary", "verification_report", "task_delivery"];
const MAX_RUNS_PER_TODO: usize = 20;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArtifactRun {
    pub run_id: String,
    pub kind: String,
    pub title: String,
    pub markdown: String,
    pub created_at: String,
    pub provider: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArtifactDoc {
    pub todo_id: String,
    pub domain: String,
    pub status: String,
    pub updated_at: String,
    #[serde(default)]
    pub active_run_id: Option<String>,
    #[serde(default)]
    pub trigger_source: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub runs: Vec<ArtifactRun>,
}

pub fn valid_todo_id(id: &str) -> bool {
    let t = id.trim();
    !t.is_empty() && t.len() <= 64 && t != "." && t != ".."
        && t.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn artifact_path(root: &Path, domain: &str, todo_id: &str) -> PathBuf {
    root.join("state/artifacts").join(domain).join(format!("{todo_id}.json"))
}

fn read_doc(root: &Path, domain: &str, todo_id: &str) -> Result<Option<ArtifactDoc>> {
    let p = artifact_path(root, domain, todo_id);
    if !p.is_file() || std::fs::metadata(&p).map_or(true, |m| m.len() == 0) { return Ok(None); }
    util::read_typed(&p)
}

fn write_doc(root: &Path, doc: &mut ArtifactDoc) -> Result<()> {
    doc.runs = util::retained_tail(std::mem::take(&mut doc.runs), MAX_RUNS_PER_TODO);
    util::write_typed(&artifact_path(root, &doc.domain, &doc.todo_id), doc)
}

fn resolve_todo(root: &Path, domain: &str, todo_id: &str, must_exist: bool) -> Result<(String, String, Option<Todo>)> {
    let store = Todos::new(root);
    let domain = store.lookup(domain)?.ok_or_else(|| format!("unknown domain: {domain}"))?;
    let tid = todo_id.trim().to_string();
    if !valid_todo_id(&tid) { return Err("todo_id 格式无效".into()); }
    let todo = if must_exist {
        Some(store.get(&domain, &tid)?.ok_or_else(|| format!("todo_id {tid} 不属于域 {domain} 或不存在"))?)
    } else { None };
    Ok((domain, tid, todo))
}

pub fn get(root: &Path, domain: &str, todo_id: &str) -> Result<Option<ArtifactDoc>> {
    let (domain, tid, _) = resolve_todo(root, domain, todo_id, false)?;
    read_doc(root, &domain, &tid)
}

pub fn list(root: &Path, domain: Option<&str>, todo_id: Option<&str>) -> Result<Value> {
    let reg = Todos::new(root).registry()?;
    let todo_filter = todo_id.map(str::trim).filter(|s| !s.is_empty());
    if let Some(tid) = todo_filter {
        if !valid_todo_id(tid) { return Err("todo_id 格式无效".into()); }
    }
    let domains: Vec<String> = match domain.map(str::trim).filter(|s| !s.is_empty() && *s != "all") {
        Some(raw) => vec![reg.resolve(raw).ok_or_else(|| format!("unknown domain: {raw}"))?],
        None => reg.domains.iter().map(|d| d.id.clone()).collect(),
    };
    if domains.len() == 1 {
        if let Some(tid) = todo_filter {
            return Ok(json!({"ok": true, "domain": domains[0], "todo_id": tid, "artifact": read_doc(root, &domains[0], tid)?}));
        }
    }
    let mut items: Vec<ArtifactDoc> = domains.into_iter()
        .flat_map(|dom| util::load_json_dir::<ArtifactDoc>(&root.join("state/artifacts").join(dom)))
        .filter(|d| todo_filter.is_none_or(|t| t == d.todo_id))
        .collect();
    items.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(json!({"ok": true, "artifacts": items}))
}

pub fn summary_map(root: &Path) -> Result<Value> {
    let reg = Todos::new(root).registry()?;
    let mut map = json!({});
    for d in &reg.domains {
        let mut dom_map = json!({});
        for doc in util::load_json_dir::<ArtifactDoc>(&root.join("state/artifacts").join(&d.id)) {
            let latest = doc.runs.last();
            dom_map[&doc.todo_id] = json!({
                "status": doc.status, "updated_at": doc.updated_at, "runs_count": doc.runs.len(),
                "latest_title": latest.map_or("", |r| r.title.as_str()),
                "latest_kind": latest.map_or("", |r| r.kind.as_str()),
                "last_error": doc.last_error,
            });
        }
        map[&d.id] = dom_map;
    }
    Ok(map)
}

pub fn attach(
    root: &Path, domain: &str, todo_id: &str, kind: &str, title: &str, markdown: &str, provider: &str,
) -> Result<Value> {
    let (domain, todo_id, _) = resolve_todo(root, domain, todo_id, true)?;
    let kind_norm = match kind.trim().to_lowercase() {
        k if k.is_empty() => "summary".into(),
        k if KINDS.contains(&k.as_str()) => k,
        k => return Err(format!("kind 无效：{k}（可选 {}）", KINDS.join(" / "))),
    };
    let clean_title = util::clean(title.trim());
    if clean_title.is_empty() { return Err("title 不能为空".into()); }
    let clean_md = providers::redact_secrets(markdown);
    if clean_md.is_empty() { return Err("markdown 不能为空".into()); }

    let now = util::iso_now();
    let run_id = format!("run_{}", util::sha256(format!("{domain}|{todo_id}|{now}|{clean_title}"), 10));
    let run = ArtifactRun {
        run_id: run_id.clone(), kind: kind_norm, title: clean_title, markdown: clean_md,
        created_at: now.clone(),
        provider: match provider.trim() { "" => "agent".into(), p => p.into() },
    };
    let _lock = Lock::acquire(root, &format!("artifact-{domain}-{todo_id}.lock"))?;
    let mut doc = read_doc(root, &domain, &todo_id)?.unwrap_or(ArtifactDoc {
        todo_id: todo_id.clone(), domain: domain.clone(), status: "ready".into(),
        updated_at: now.clone(), active_run_id: None, trigger_source: None, last_error: None, runs: vec![],
    });
    doc.status = "ready".into();
    doc.updated_at = now;
    doc.active_run_id = None;
    doc.last_error = None;
    doc.runs.push(run);
    write_doc(root, &mut doc)?;
    Ok(json!({"ok": true, "domain": domain, "todo_id": todo_id, "run_id": run_id, "artifact": doc}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::s;

    #[test]
    fn attached_artifacts_stay_in_their_domain() {
        let root = util::test_root();
        let tid = s(&Todos::new(root.path()).add("personal", "active", "P1", "**Draft reply**", &json!({})).unwrap()["todo"]["id"]);
        let attached = attach(root.path(), "personal", &tid, "checklist", "排查清单", "- 第一步确认时间。\n- 第二步核对依赖。", "test-agent").unwrap();
        assert_eq!(attached["ok"], true);
        assert_eq!(summary_map(root.path()).unwrap()["personal"][&tid]["runs_count"], 1);
        assert!(get(root.path(), "work", &tid).ok().flatten().is_none());
    }
}
