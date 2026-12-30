//! Per-domain personas and lightweight `/persona` role switching (`config/personas.json`).
use crate::{base::{http::Http, util::{self, Result}}, data::todos::Todos};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Persona {
    pub id: String, pub label: String,
    #[serde(default)] pub description: String, #[serde(default)] pub domains: Vec<String>,
    #[serde(default)] pub prompt_fragment: String, #[serde(default)] pub preferred_engine: String,
    #[serde(default)] pub preferred_model: String, #[serde(default)] pub preferred_effort: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PersonasConfig {
    #[serde(default = "default_persona_id")] pub default_persona: String,
    #[serde(default)] pub personas: Vec<Persona>,
}
fn default_persona_id() -> String { "zeno".into() }

pub fn valid_persona_id(id: &str) -> bool {
    let t = id.trim();
    (2..=32).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

pub fn builtin_defaults(root: &Path) -> PersonasConfig {
    let (mut work, mut personal) = (vec![], vec![]);
    if let Ok(reg) = Todos::new(root).registry() {
        for d in reg.domains { if d.work { work.push(d.id); } else { personal.push(d.id); } }
    }
    let loc = crate::base::runtime::locale(root);
    let t = |key: &str, part: &str| crate::base::prompts::text(loc, &format!("persona.{key}.{part}")).to_string();
    let mk = |id: &str, key: &str, domains: Vec<String>| Persona {
        id: id.into(), label: t(key, "label"), description: t(key, "desc"), domains, prompt_fragment: t(key, "prompt"), ..Default::default()
    };
    PersonasConfig {
        default_persona: "zeno".into(),
        personas: vec![
            mk("zeno", "zeno", vec!["all".into()]),
            mk("eng", "eng", work),
            mk("concierge", "concierge", personal),
        ],
    }
}

pub fn load_config(root: &Path) -> PersonasConfig {
    util::read_typed::<PersonasConfig>(&root.join("config/personas.json"))
        .ok().flatten().filter(|c| !c.personas.is_empty()).unwrap_or_else(|| builtin_defaults(root))
}

pub fn parse_message_override(root: &Path, message: &str) -> (Option<Persona>, String) {
    let trimmed = message.trim();
    if let Some((head, rest)) = trimmed.strip_prefix('/').and_then(|s| s.split_once(char::is_whitespace)) {
        let (cand, rest) = (head.trim().to_lowercase(), rest.trim());
        if !cand.is_empty() && !rest.is_empty() {
            let list = load_config(root).personas;
            if let Some(p) = list.iter().find(|p| p.id == cand)
                .or_else(|| (cand == "chief").then(|| list.iter().find(|p| p.id == "zeno")).flatten())
            {
                return (Some(p.clone()), rest.into());
            }
        }
    }
    (None, trimmed.into())
}

pub fn resolve(root: &Path, domain: &str, explicit_id: Option<&str>) -> Option<Persona> {
    let cfg = load_config(root);
    let explicit = explicit_id.map(str::trim).filter(|s| !s.is_empty()).and_then(|id| cfg.personas.iter().find(|p| p.id == id));
    let by_dom = (domain != "all").then(|| cfg.personas.iter().find(|p| p.domains.iter().any(|d| d == domain))).flatten();
    explicit.or(by_dom).or_else(|| cfg.personas.iter().find(|p| p.id == cfg.default_persona)).or_else(|| cfg.personas.first()).cloned()
}

pub fn get_config_api(root: &Path) -> Result<Http> {
    Ok((200, json!({"ok": true, "custom": root.join("config/personas.json").is_file(), "config": load_config(root)})))
}

pub fn save_config_api(root: &Path, body: &Value) -> Result<Http> {
    let raw = if body["config"].is_object() { &body["config"] } else { body };
    if !raw.is_object() { return Ok(crate::base::http::error(400, "personas 配置必须为 JSON 对象")); }
    let mut cfg: PersonasConfig = serde_json::from_value(raw.clone()).map_err(|e| format!("personas 配置解析失败: {e}"))?;
    if cfg.personas.is_empty() { return Ok(crate::base::http::error(400, "至少需要保留一个角色人格")); }
    let mut seen = std::collections::HashSet::new();
    for p in &mut cfg.personas {
        p.id = p.id.trim().to_lowercase();
        if !valid_persona_id(&p.id) { return Ok(crate::base::http::error(400, format!("角色 id `{}` 格式无效（2-32位小写字母/数字/-/_）", p.id))); }
        if !seen.insert(p.id.clone()) { return Ok(crate::base::http::error(400, format!("重复的角色 id: {}", p.id))); }
        p.label = p.label.trim().to_string();
        if p.label.is_empty() { p.label = p.id.clone(); }
        p.prompt_fragment = p.prompt_fragment.trim().to_string();
    }
    cfg.default_persona = cfg.default_persona.trim().to_lowercase();
    if !cfg.personas.iter().any(|p| p.id == cfg.default_persona) { cfg.default_persona = cfg.personas[0].id.clone(); }
    let path = root.join("config/personas.json");
    if path.is_file() { if let Ok(b) = util::read(&path) { let _ = util::backup(root, "personas", &b); } }
    util::write_typed(&path, &cfg)?;
    Ok((200, json!({"ok": true, "custom": true, "config": cfg})))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resolves_by_domain_and_slash_override() {
        let root = util::test_root();
        let (ov, msg) = parse_message_override(root.path(), "/eng 查一下网关超时");
        assert_eq!((ov.unwrap().id.as_str(), msg.as_str()), ("eng", "查一下网关超时"));
        let (none, raw) = parse_message_override(root.path(), "/unknown 保持原样");
        assert!(none.is_none() && raw == "/unknown 保持原样");
        assert_eq!((resolve(root.path(), "personal", None).unwrap().id.as_str(), resolve(root.path(), "all", None).unwrap().id.as_str()), ("concierge", "zeno"));
        assert_eq!(parse_message_override(root.path(), "/zeno 今日重点").0.unwrap().id.as_str(), "zeno");
        assert_eq!(parse_message_override(root.path(), "/chief 今日重点").0.unwrap().id.as_str(), "zeno");
    }

    #[test]
    fn zh_prompt_snapshots() {
        let tmp = crate::base::prompts::snapshot_root();
        crate::base::prompts::assert_zh_snapshot("personas", &serde_json::to_string_pretty(&builtin_defaults(tmp.path())).unwrap(), None);
    }

    #[test]
    fn en_prompts() {
        let tmp = crate::base::prompts::en_root();
        let cfg = builtin_defaults(tmp.path());
        crate::base::prompts::assert_en("personas", &serde_json::to_string(&cfg).unwrap());
        assert_eq!(cfg.personas.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["zeno", "eng", "concierge"]);
    }
}
