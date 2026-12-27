//! Conversational domain, WeChat routing, and data-source setup tools shared by MCP (local CLI chat)
//! and Fast Brain chat.
//!
//! Security & isolation invariants:
//! - Chat-only: never exposed to or executable by background patrol/triage or inbound webhook turns.
//! - Zero raw secrets: rejects secret-bearing fields (`password`, `token`, `api_key`, `secret`, …) in tool
//!   arguments; all returned configuration is masked; credentials go straight to the OS credential store via
//!   local CLI/Git import or the console's inline credential card.
//! - Strict domain isolation: a single-domain focused session cannot modify `domains.json`, global WeChat
//!   routing, or another domain's collectors.
use crate::{
    actions, config::RESERVED, config_api, demo, evidence, sources, sources_api, todos::Todos,
    util::{first_str, s}, wechat_api,
};
use serde_json::{Map, Value, json};
use std::{collections::{BTreeSet, HashMap, HashSet}, path::Path};

const PALETTE: &[&str] = &["#2563eb", "#d97706", "#059669", "#7c3aed", "#dc2626", "#0891b2"];

fn err(msg: impl Into<String>) -> Value {
    json!({"ok": false, "error": msg.into()})
}

fn focus_scope(focus: Option<&str>) -> Option<&str> {
    focus.map(str::trim).filter(|d| !d.is_empty() && *d != "all")
}

/// True when `session` belongs to an inbound webhook turn (either `hook-*` prefix or persisted session metadata).
pub fn is_webhook_chat_session(root: &Path, session: &str) -> bool {
    let sid = session.trim();
    sid.starts_with("hook-")
        || (!sid.is_empty() && evidence::chat_session_meta(root, sid).is_some_and(|m| m.webhook))
}

/// Shared chat-only setup tool dispatcher used by both Fast Brain (`chat.rs`) and MCP (`mcp/tools.rs`).
/// Returns `None` when `name` is not one of the four setup tools.
pub fn dispatch_chat_setup_tool(
    root: &Path,
    focus: Option<&str>,
    session: &str,
    name: &str,
    args: &Value,
) -> Option<Value> {
    let bare = name.strip_prefix("zeno_").unwrap_or(name);
    if !matches!(bare, "get_setup" | "configure_domains" | "configure_source" | "test_source") {
        return None;
    }
    if is_webhook_chat_session(root, session) {
        return Some(err("外部 Webhook 触发的会话不能读取或修改域与信源配置"));
    }
    let scoped = focus_scope(focus);
    Some(match bare {
        "get_setup" => get_setup(root, scoped),
        "configure_domains" => configure_domains(root, scoped, args),
        "configure_source" => configure_source(root, scoped, args),
        "test_source" => test_source(root, scoped, args),
        _ => unreachable!(),
    })
}

fn is_secret_field_name(low: &str) -> bool {
    !matches!(low, "keychain_service" | "env_var")
        && (sources::secret(low) || matches!(low, "passwd" | "pwd" | "api_key" | "apikey"))
}

/// Recursively checks that no raw secret key or pasted credential slipped into `val`.
fn detect_raw_secret(val: &Value, path: &str) -> Option<String> {
    match val {
        Value::Object(map) => {
            for (k, v) in map {
                let low = k.trim().to_ascii_lowercase();
                let cur = if path.is_empty() { k.clone() } else { format!("{path}.{k}") };
                if is_secret_field_name(&low) && !v.is_null() && s(v).trim() != "" && s(v).trim() != "••••" {
                    return Some(format!(
                        "安全拦截：字段 `{cur}` 不能传入明文密钥或密码。请不要在对话中索要或传递任何密码/Token；保存配置后，主人可在回复下方的安全凭据卡片中直接写入系统凭据库。"
                    ));
                }
                if matches!(low.as_str(), "keychain_service" | "env_var") {
                    let raw = s(v);
                    let t = raw.trim();
                    if ["sk-", "ghp_", "github_pat_", "glpat-", "xoxb-", "xoxp-", "xoxe", "xapp-"].iter().any(|p| t.starts_with(p)) {
                        return Some(format!(
                            "安全拦截：`{cur}` 只能填写凭据服务名或环境变量名（如 zeno-work-github-token），不能填写密钥本身。"
                        ));
                    }
                }
                if let Some(hit) = detect_raw_secret(v, &cur) {
                    return Some(hit);
                }
            }
            None
        }
        Value::Array(arr) => {
            for (i, item) in arr.iter().enumerate() {
                let cur = format!("{path}[{i}]");
                if let Some(hit) = detect_raw_secret(item, &cur) {
                    return Some(hit);
                }
            }
            None
        }
        _ => None,
    }
}

/// Shallow object merge that preserves unmentioned fields from `base`, drops explicit `null` keys, and ignores `"••••"` masks.
fn merge_json_patch(base: &Value, patch: &Map<String, Value>) -> Map<String, Value> {
    let mut merged = base.as_object().cloned().unwrap_or_default();
    for (k, v) in patch {
        if v.is_null() {
            merged.remove(k);
        } else if v.as_str() != Some("••••") {
            merged.insert(k.clone(), v.clone());
        }
    }
    merged
}

fn infer_imap_host(email: &str) -> Option<&'static str> {
    let domain = email.trim().rsplit_once('@')?.1.trim().to_ascii_lowercase();
    Some(match domain.as_str() {
        "qq.com" | "foxmail.com" => "imap.qq.com",
        "exmail.qq.com" => "imap.exmail.qq.com",
        "163.com" => "imap.163.com",
        "126.com" => "imap.126.com",
        "yeah.net" => "imap.yeah.net",
        "gmail.com" | "googlemail.com" => "imap.gmail.com",
        "icloud.com" | "me.com" | "mac.com" => "imap.mail.me.com",
        "feishu.cn" | "larksuite.com" => "imap.feishu.cn",
        "aliyun.com" => "imap.aliyun.com",
        "sina.com" => "imap.sina.com",
        "outlook.com" | "hotmail.com" | "live.com" => "outlook.office365.com",
        _ => return None,
    })
}

/// Collects only Keychain service names referenced by (or canonical for) actually configured collectors,
/// avoiding `N_domains × 5` speculative `security` subprocess lookups on unconfigured collectors.
fn collector_guide() -> Value {
    json!({
        "feishu": {"required": ["profile"], "optional": ["collect_recent_messages", "collect_flags", "collect_tasks", "collect_shortcuts", "collect_mail", "watch_chat_ids", "follow_open_todo_chats"], "auth": "lark-cli profile (auto-detected if installed; otherwise owner clicks browser OAuth in the inline card)"},
        "wecom": {"required": [], "optional": ["profile", "collect_todos", "collect_schedules", "collect_meetings", "collect_sessions", "collect_approvals", "stream_enabled", "bot_id"], "auth": "wecom-cli QR auth, or Bot ID + Keychain Bot Secret for real-time WebSocket stream"},
        "github": {"required": [], "optional": ["repos", "local_repo_roots", "collect_notifications", "api_base"], "auth": "main connection: auto-imports from `gh auth token` or `git credential`, else owner saves token or uses Device Flow in the inline card; extra connections never use this machine's gh / Git login"},
        "cnb": {"required": [], "optional": ["host", "repos", "local_repo_roots"], "auth": "auto-imports from `git credential` or scans local_repo_roots, else owner saves token in the inline card"},
        "gitlab": {"required": ["base_url"], "optional": ["no_proxy", "local_repo_roots"], "auth": "auto-imports from `git credential`, else owner saves token in the inline card"},
        "dingtalk": {"required": ["client_id"], "optional": ["union_id", "stream_enabled", "collect_todos"], "auth": "owner saves Client Secret in the inline card"},
        "slack": {"required": [], "optional": ["watch_channels", "exclude_channels", "lookback_hours_initial"], "auth": "owner opens the `setup_url` that configure_source returns, creates and installs the app in their own Slack workspace, then pastes the User OAuth Token (xoxp-…) in the inline card, never in the chat"},
        "mail": {"required": ["accounts (each: id, username, provider=imap|ews, host or ews_url)"], "optional": ["accounts[*].label", "accounts[*].port", "accounts[*].tls", "accounts[*].folders", "accounts[*].include_sent", "accounts[*].self_aliases"], "auth": "owner saves IMAP/EWS password or app password in the inline card (common email hosts like qq/163/gmail/icloud/feishu are auto-inferred from username)"},
        "wechat": {"global": true, "note": "WeChat chats are routed to workspaces by `wechat_routing` in configure_domains (chat_keywords / content_keywords / scoped_rules); unmatched chats land in the default workspace."},
        "multi_instance": {"kinds": sources::MULTI_INSTANCE, "note": "Only these kinds can have more than one connection per workspace (configure_source with new_connection=true); feishu / wecom have one per workspace, mail adds mailboxes to `accounts`."}
    })
}

/// The tool-facing `wechat` section: a collector plugin shows only as on / off (its options are the owner's).
fn tool_wechat(cfg: &Value) -> Value {
    let mut out = cfg.clone();
    if out["plugin"].is_object() { out["plugin"] = json!({"enabled": crate::sync::plugin::enabled(cfg)}); }
    out
}

/// Whether the owner switched on a WeChat source that lists chats.
fn wechat_chats_enabled(cfg: &Value) -> bool { cfg["enabled"] == true && crate::sync::plugin::enabled(cfg) }

/// The tool-facing WeChat routing list: rules in priority order, without the stored bucket names.
fn tool_routing(view: &Value) -> Value {
    json!(view.as_array().into_iter().flatten().map(|e| json!({
        "workspace": e["workspace"], "chat_keywords": e["chat_keywords"], "content_keywords": e["content_keywords"], "scoped_rules": e["scoped_rules"],
    })).collect::<Vec<_>>())
}

/// Inspect current domains, masked connections, WeChat routing, and local CLI/credential discovery.
pub fn get_setup(root: &Path, focus: Option<&str>) -> Value {
    let cfg = config_api::get(root).unwrap_or_else(|e| json!({"ok": false, "config_error": e}));
    // A root without config/domains.json runs on the built-in single `personal` pool (domains_source = builtin).
    let builtin = cfg["domains_source"] == "builtin";
    let all_domains: Vec<Value> = cfg["domains"].as_array().cloned().unwrap_or_default();
    let scoped = focus_scope(focus);
    let domains: Vec<Value> = match scoped {
        Some(dom) => all_domains.into_iter().filter(|d| s(&d["id"]) == dom).collect(),
        None => all_domains,
    };
    // Probe the Keychain service of every configured collector (explicit name, else the default one).
    let mut svcs = BTreeSet::new();
    if let Ok(reg) = crate::todos::Todos::new(root).registry() && let Ok((_, cols)) = sources::load(root, &reg) {
        let dom = scoped.map(|d| reg.resolve(d));
        for col in cols.iter().filter(|c| dom.as_ref().is_none_or(|d| d.as_deref() == Some(c.domain.as_str()))) {
            let explicit = s(&col.config["keychain_service"]).trim().to_string();
            if let Some(svc) = Some(explicit).filter(|v| !v.is_empty()).or_else(|| col.default_keychain_service()) { svcs.insert(svc); }
        }
    }
    let svcs_csv = svcs.into_iter().collect::<Vec<_>>().join(",");
    let connections: Vec<Value> = cfg["connections"].as_array().into_iter().flatten()
        .filter(|c| scoped.is_none_or(|d| s(&c["workspace"]) == d)).cloned().collect();
    let discovery = sources_api::discover(root, &svcs_csv).map(|(_, v)| v).unwrap_or_else(|_| json!({"ok": false}));

    let mut out = json!({
        "ok": true,
        "first_run": demo::is_first_run(root),
        "domains_source": cfg["domains_source"],
        "focused_domain": scoped,
        "domains": domains,
        "connections": connections,
        "id_pattern": "^[a-z][a-z0-9-]{0,31}$",
        "reserved_ids": RESERVED,
        "discovery": discovery,
        "collector_guide": collector_guide(),
    });
    if scoped.is_none() {
        out["wechat"] = tool_wechat(&cfg["wechat"]);
        out["wechat_routing"] = tool_routing(&cfg["wechat_routing"]);
        if wechat_chats_enabled(&cfg["wechat"]) && let Ok((200, rules_doc)) = wechat_api::get_rules(root) {
            // The routing page shows denied chats to the owner; an agent must not learn their names.
            let chats: Vec<Value> = rules_doc["recent_chats"].as_array().into_iter().flatten()
                .filter(|c| c["denied"] != true || c["mention_only"] == true).take(25).map(|c| json!({
                "chat_name": c["chat_name"], "chat_type": c["chat_type"], "domain": c["domain"], "ignored": c["ignored"],
            })).collect();
            if !chats.is_empty() {
                out["recent_wechat_chats"] = json!(chats);
            }
        }
    }
    if builtin {
        // Only for an owner who asks for isolation: the shared `personal` pool stays normal, sensitive identities strict.
        out["starter_presets"] = json!([
            {"name": "work_and_personal", "domains": [
                {"id": "work", "label": "工作", "isolation": "strict", "work": true, "is_default": false},
                {"id": "personal", "label": "个人", "isolation": "normal", "work": false, "is_default": true}
            ]},
            {"name": "work_side_personal", "domains": [
                {"id": "work", "label": "工作", "isolation": "strict", "work": true, "is_default": false},
                {"id": "side", "label": "副业", "isolation": "strict", "work": true, "is_default": false},
                {"id": "personal", "label": "个人", "isolation": "normal", "work": false, "is_default": true}
            ]}
        ]);
    }
    out
}

fn next_palette_color(used: &[String]) -> String {
    PALETTE.iter().find(|c| !used.iter().any(|u| u.eq_ignore_ascii_case(c)))
        .copied().unwrap_or(PALETTE[0]).to_string()
}

/// Merges the tool's `wechat_routing` rules into the stored routing list: each workspace named in `input` gets exactly
/// those rules (paired in order with its stored entries so their hidden names survive; the entry that receives
/// unmatched chats stays, emptied, when unpaired; an all-empty entry clears the workspace); workspaces not named keep
/// theirs.
fn merge_tool_routing(current: &Value, input: &[Value], reg: &crate::config::Domains) -> Result<Vec<Value>, String> {
    let mut groups: Vec<(String, Vec<Value>)> = vec![];
    for (i, e) in input.iter().enumerate() {
        if !e.is_object() { return Err(format!("wechat_routing[{i}] 必须是对象")); }
        let raw = s(&e["workspace"]).trim().to_string();
        let ws = if raw.is_empty() { reg.default_domain().id.clone() } else {
            reg.resolve(&raw).ok_or_else(|| format!("wechat_routing[{i}].workspace：未知工作区「{raw}」（可用：{}）", sources::choices(reg)))?
        };
        let rule = json!({"workspace": ws, "chat_keywords": e["chat_keywords"], "content_keywords": e["content_keywords"], "scoped_rules": e["scoped_rules"]});
        // An entry without any keyword only names the workspace: it clears that workspace's rules.
        let empty = ["chat_keywords", "content_keywords", "scoped_rules"].iter().all(|k| e[*k].as_array().is_none_or(Vec::is_empty));
        let slot = match groups.iter().position(|(w, _)| *w == ws) { Some(i) => i, None => { groups.push((ws, vec![])); groups.len() - 1 } };
        if !empty { groups[slot].1.push(rule); }
    }
    let cur: Vec<Value> = current.as_array().cloned().unwrap_or_default();
    let mut used: HashMap<String, usize> = HashMap::new();
    let mut out = vec![];
    for (idx, entry) in cur.iter().enumerate() {
        let ws = s(&entry["workspace"]);
        let Some((_, group)) = groups.iter().find(|(w, _)| *w == ws) else { out.push(entry.clone()); continue };
        let k = used.entry(ws.clone()).or_default();
        if let Some(rule) = group.get(*k) {
            let mut e = rule.clone();
            e["bucket"] = entry["bucket"].clone();
            e["is_default"] = entry["is_default"].clone();
            out.push(e);
        } else if entry["is_default"] == true {
            out.push(json!({"bucket": entry["bucket"], "workspace": ws, "chat_keywords": [], "content_keywords": [], "is_default": true}));
        }
        *k += 1;
        if !cur[idx + 1..].iter().any(|e| s(&e["workspace"]) == ws) { out.extend(group.iter().skip(*k).cloned()); }
    }
    for (ws, group) in &groups {
        if !cur.iter().any(|e| s(&e["workspace"]) == *ws) { out.extend(group.iter().cloned()); }
    }
    Ok(out)
}

/// Create, update, or remove domains (`config/domains.json`) and optional WeChat routing rules (stored in
/// `inbox/wechat/buckets.json`).
pub fn configure_domains(root: &Path, focus: Option<&str>, args: &Value) -> Value {
    if focus_scope(focus).is_some() {
        return err("当前对话已锁定在单一域视角，不能修改全局域列表或微信分流规则；请切换到「全部」视角对话操作。");
    }
    if let Some(hit) = detect_raw_secret(args, "") { return err(hit); }

    let has_domains = args.get("domains").is_some_and(|v| !v.is_null());
    let has_remove = args.get("remove_domains").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
    if args.get("wechat_buckets").is_some() {
        return err("wechat_buckets 参数已移除：请改用 wechat_routing（每项 {workspace, chat_keywords, content_keywords, scoped_rules}）");
    }
    let has_routing = args.get("wechat_routing").is_some_and(|v| !v.is_null());
    if !has_domains && !has_remove && !has_routing {
        return err("请至少提供 domains、remove_domains 或 wechat_routing 之一");
    }

    let cfg = match config_api::get(root) { Ok(c) => c, Err(e) => return err(e) };
    // Starts from the effective registry (the built-in `personal` pool when domains.json is absent), so adding a
    // domain on a fresh root keeps `personal` as the default.
    let existing: Vec<Value> = cfg["domains"].as_array().cloned().unwrap_or_default();
    let mode = first_str(args, &["mode"]).unwrap_or("upsert").to_ascii_lowercase();
    if !matches!(mode.as_str(), "upsert" | "replace") {
        return err("mode 仅支持 upsert（默认，按 id 新增或更新）或 replace（完整替换域列表）");
    }

    let mut domains: Vec<Value> = if mode == "replace" { vec![] } else { existing.clone() };
    let mut explicit_default: Option<String> = None;
    // Domains whose isolation was neither passed nor inherited: settled once the default domain is known.
    let mut implicit_isolation: Vec<String> = vec![];

    if has_domains {
        let Some(input_list) = args["domains"].as_array() else { return err("domains 必须是对象数组"); };
        let mut used_colors: Vec<String> = domains.iter().map(|d| s(&d["color"])).filter(|c| !c.is_empty()).collect();
        for (idx, item) in input_list.iter().enumerate() {
            let Some(obj) = item.as_object() else { return err(format!("domains[{idx}] 必须是对象")); };
            let id = s(&item["id"]).trim().to_ascii_lowercase();
            if id.is_empty() { return err(format!("domains[{idx}].id 必填（小写字母开头，仅含小写字母、数字与连字符）")); }
            if obj.get("is_default") == Some(&json!(true)) {
                if explicit_default.is_some() && explicit_default.as_deref() != Some(id.as_str()) {
                    return err("domains 中最多只能有一个域设置 is_default=true");
                }
                explicit_default = Some(id.clone());
            }
            let prev = existing.iter().find(|d| s(&d["id"]) == id);
            let label = first_str(item, &["label"]).map(str::to_string)
                .or_else(|| prev.map(|p| s(&p["label"])).filter(|v| !v.is_empty()))
                .unwrap_or_else(|| id.clone());
            let short_label = first_str(item, &["short_label"]).map(str::to_string)
                .or_else(|| prev.and_then(|p| {
                    let ps = s(&p["short_label"]);
                    (!ps.is_empty() && ps != s(&p["label"])).then_some(ps)
                }))
                .unwrap_or_else(|| label.clone());
            let brief_tag = first_str(item, &["brief_tag"]).map(str::to_string)
                .or_else(|| prev.and_then(|p| {
                    let pb = s(&p["brief_tag"]);
                    (!pb.is_empty() && pb != s(&p["short_label"])).then_some(pb)
                }))
                .unwrap_or_else(|| short_label.clone());
            let color = first_str(item, &["color"]).map(str::to_string)
                .or_else(|| prev.map(|p| s(&p["color"])).filter(|v| !v.is_empty()))
                .unwrap_or_else(|| { let c = next_palette_color(&used_colors); used_colors.push(c.clone()); c });
            let isolation = first_str(item, &["isolation"]).map(|v| v.to_ascii_lowercase())
                .or_else(|| prev.map(|p| s(&p["isolation"])).filter(|v| !v.is_empty()))
                .unwrap_or_else(|| { implicit_isolation.push(id.clone()); "strict".into() });
            let work = obj.get("work").and_then(Value::as_bool)
                .or_else(|| prev.and_then(|p| p["work"].as_bool()))
                .unwrap_or(!matches!(id.as_str(), "personal" | "life" | "family" | "home" | "private"));
            let calendar = obj.get("calendar").and_then(Value::as_bool)
                .or_else(|| prev.and_then(|p| p["calendar"].as_bool()))
                .unwrap_or(false);
            let description = obj.get("description").and_then(Value::as_str).map(str::trim).map(str::to_string)
                .or_else(|| prev.map(|p| s(&p["description"])))
                .unwrap_or_default();
            let reply_style = obj.get("reply_style").filter(|v| !v.is_null()).cloned()
                .or_else(|| prev.map(|p| p["reply_style"].clone()))
                .unwrap_or(Value::Null);
            let aliases = obj.get("aliases").filter(|v| v.is_array()).cloned()
                .or_else(|| prev.and_then(|p| p.get("aliases")).filter(|v| v.is_array()).cloned())
                .unwrap_or_else(|| json!([]));
            let inbox_dir = prev.map(|p| s(&p["inbox_dir"])).filter(|v| !v.is_empty())
                .or_else(|| first_str(item, &["inbox_dir"]).map(str::to_string))
                .unwrap_or_else(|| format!("inbox/{id}"));
            let is_default = obj.get("is_default").and_then(Value::as_bool)
                .or_else(|| prev.and_then(|p| p["is_default"].as_bool()))
                .unwrap_or(false);

            let built = json!({
                "id": id, "label": label, "short_label": short_label, "brief_tag": brief_tag,
                "color": color, "isolation": isolation, "work": work, "calendar": calendar,
                "description": description, "reply_style": reply_style, "aliases": aliases, "inbox_dir": inbox_dir, "is_default": is_default,
            });
            if let Some(slot) = domains.iter_mut().find(|d| s(&d["id"]) == id) { *slot = built; }
            else { domains.push(built); }
        }
    }

    if has_remove {
        let remove_ids: Vec<String> = args["remove_domains"].as_array().into_iter().flatten()
            .map(|v| s(v).trim().to_ascii_lowercase()).filter(|v| !v.is_empty()).collect();
        domains.retain(|d| !remove_ids.contains(&s(&d["id"])));
    }

    if domains.is_empty() {
        return err("至少需要保留一个域；若尚未创建域，请先在 domains 中传入要创建的域列表");
    }

    // Reconcile `is_default` so exactly one domain is marked default.
    if let Some(def_id) = &explicit_default {
        for d in &mut domains { d["is_default"] = json!(s(&d["id"]) == *def_id); }
    } else {
        let def_count = domains.iter().filter(|d| d["is_default"] == true).count();
        if def_count == 0 {
            let pick = domains.iter().position(|d| s(&d["id"]) == "personal").unwrap_or(0);
            domains[pick]["is_default"] = json!(true);
        } else if def_count > 1 {
            let mut seen = false;
            for d in &mut domains {
                if d["is_default"] == true {
                    if seen { d["is_default"] = json!(false); } else { seen = true; }
                }
            }
        }
    }

    // A newly added domain is an isolated workspace (strict) unless it is the default pool (normal).
    for d in &mut domains {
        if implicit_isolation.contains(&s(&d["id"])) {
            d["isolation"] = json!(if d["is_default"] == true { "normal" } else { "strict" });
        }
    }

    let mut payload = json!({
        "expected_versions": cfg["versions"],
        "confirm_default_change": args["confirm_default_change"] == true,
    });
    if has_domains || has_remove {
        payload["domains"] = json!(domains);
    }

    if has_routing {
        let Some(input) = args["wechat_routing"].as_array() else { return err("wechat_routing 必须是数组"); };
        // Workspaces created in this same call are valid routing targets.
        let reg = match crate::config::Domains::parse(&json!({"domains": domains})) { Ok(r) => r, Err(e) => return err(e.to_string()) };
        match merge_tool_routing(&cfg["wechat_routing"], input, &reg) {
            Ok(list) => payload["wechat_routing"] = json!(list),
            Err(e) => return err(e),
        }
    }

    match config_api::save(root, &payload) {
        Ok((200, saved)) => json!({
            "ok": true,
            "domains": saved["domains"],
            "wechat_routing": tool_routing(&saved["wechat_routing"]),
            "notices": saved["notices"],
        }),
        Ok((_, bad)) => bad,
        Err(e) => err(e),
    }
}

fn next_free_mail_account_id(accounts: &[Value]) -> String {
    if accounts.is_empty() {
        return "main".into();
    }
    for n in 1..=999 {
        let cand = format!("acct-{n}");
        if !accounts.iter().any(|a| s(&a["id"]) == cand) {
            return cand;
        }
    }
    format!("acct-{}", accounts.len() + 1)
}

fn prepare_mail_config(domain: &str, enabled: bool, incoming: &Map<String, Value>, existing_mail: &Value) -> std::result::Result<Value, String> {
    let replace = incoming.get("replace_accounts") == Some(&json!(true));
    let mut accounts: Vec<Value> = if replace {
        vec![]
    } else {
        existing_mail["accounts"].as_array().cloned().unwrap_or_default()
    };
    if let Some(rem) = incoming.get("remove_accounts").and_then(Value::as_array) {
        let rem_ids: Vec<String> = rem.iter().map(|v| s(v).trim().to_string()).collect();
        accounts.retain(|a| !rem_ids.contains(&s(&a["id"])));
    }
    if let Some(in_accts) = incoming.get("accounts") {
        let list = in_accts.as_array().ok_or_else(|| "mail.config.accounts 必须是对象数组".to_string())?;
        for (i, raw) in list.iter().enumerate() {
            let obj = raw.as_object().ok_or_else(|| format!("accounts[{i}] 必须是对象"))?;
            let in_user = obj.get("username").and_then(Value::as_str).map(str::trim).unwrap_or("");
            let id = match first_str(raw, &["id"]).map(|v| v.trim().to_ascii_lowercase()) {
                Some(explicit) => {
                    if !sources::valid_account_id(&explicit) {
                        return Err(format!("邮箱账号 id「{explicit}」无效：仅限小写字母、数字、_、-，以字母或数字开头，最长 32 位"));
                    }
                    explicit
                }
                None => accounts.iter()
                    .find(|a| !in_user.is_empty() && s(&a["username"]).trim().eq_ignore_ascii_case(in_user))
                    .map(|a| s(&a["id"]))
                    .filter(|id| !id.is_empty())
                    .unwrap_or_else(|| next_free_mail_account_id(&accounts)),
            };
            let prev = accounts.iter().find(|a| s(&a["id"]) == id).cloned().unwrap_or_else(|| json!({}));
            let mut merged = merge_json_patch(&prev, obj);
            merged.insert("id".into(), json!(id));
            if !merged.contains_key("enabled") { merged.insert("enabled".into(), json!(true)); }
            let provider = merged.get("provider").and_then(Value::as_str).map(str::trim).filter(|v| !v.is_empty()).unwrap_or("imap").to_ascii_lowercase();
            merged.insert("provider".into(), json!(provider));
            let username = merged.get("username").and_then(Value::as_str).map(str::trim).unwrap_or("").to_string();
            if provider == "imap" {
                let has_host = merged.get("host").and_then(Value::as_str).is_some_and(|h| !h.trim().is_empty());
                if !has_host && let Some(inferred) = infer_imap_host(&username) {
                    merged.insert("host".into(), json!(inferred));
                }
                if !merged.contains_key("port") { merged.insert("port".into(), json!(993)); }
                match merged.get("tls") {
                    Some(Value::Bool(true)) | None => { merged.insert("tls".into(), json!("implicit")); }
                    Some(Value::Bool(false)) => { merged.insert("tls".into(), json!("starttls")); }
                    _ => {}
                }
            }
            let has_kc = merged.get("keychain_service").and_then(Value::as_str).is_some_and(|v| !v.trim().is_empty());
            let has_env = merged.get("env_var").and_then(Value::as_str).is_some_and(|v| !v.trim().is_empty());
            if !has_kc && !has_env {
                merged.insert("keychain_service".into(), json!(sources::mail_keychain_service(domain, &id)));
            }
            let built = Value::Object(merged);
            if let Some(slot) = accounts.iter_mut().find(|a| s(&a["id"]) == id) { *slot = built; }
            else { accounts.push(built); }
        }
    }
    if enabled && accounts.is_empty() {
        return Err("启用邮件信源时请至少在 config.accounts 中提供一个邮箱账号（含 username 及 IMAP host 或 EWS ews_url）".into());
    }
    Ok(json!({"enabled": enabled, "accounts": accounts}))
}

fn evaluate_source_auth(
    root: &Path,
    domain: &str,
    kind: &str,
    saved_cfg: &Value,
    auto_import: bool,
    cached_lark: Option<(bool, Vec<Value>)>,
) -> Value {
    if saved_cfg["enabled"] != true {
        return json!({"ready": true, "method": "disabled", "message": "该信源已保存为停用状态"});
    }
    let kc_service = s(&saved_cfg["keychain_service"]).trim().to_string();
    let kc_ready = |svc: &str| -> bool {
        !svc.is_empty() && sources_api::keychain_status(root, svc).is_ok_and(|(c, v)| c == 200 && v["configured"] == true)
    };
    let env_ready = |var: &str| -> bool {
        !var.trim().is_empty() && std::env::var(var.trim()).is_ok_and(|v| !v.trim().is_empty())
    };

    match kind {
        "feishu" => {
            let profile = first_str(saved_cfg, &["profile"]).unwrap_or("default");
            let (installed, profiles) = cached_lark.unwrap_or_else(|| sources_api::probe_lark_cli(root));
            let authed = profiles.iter().any(|p| s(&p["name"]) == profile && p["authenticated"] == true);
            if installed && authed {
                json!({"ready": true, "method": "lark_cli", "profile": profile, "message": format!("飞书 lark-cli（profile: {profile}）已就绪，可直接测试连接或同步")})
            } else if !installed {
                json!({"ready": false, "method": "lark_cli", "profile": profile, "needs_owner_action": true, "message": "本机尚未检测到 lark-cli，请先安装 lark-cli 后在下方卡片中扫码授权"})
            } else {
                json!({"ready": false, "method": "lark_cli", "profile": profile, "needs_owner_action": true, "message": format!("配置已保存；请主人在回复下方的飞书授权卡片中点击扫码完成 profile「{profile}」登录")})
            }
        }
        "wecom" => {
            let stream_on = saved_cfg["stream_enabled"] == true;
            let profile = first_str(saved_cfg, &["profile"]).unwrap_or("default");
            let (_, profiles) = sources_api::probe_wecom_cli(root);
            let cli_authed = profiles.iter().any(|p| s(&p["name"]) == profile && p["authenticated"] == true);
            let secret_ok = !stream_on || kc_ready(&kc_service) || env_ready(&s(&saved_cfg["env_var"]));
            if (cli_authed || stream_on) && secret_ok {
                json!({"ready": true, "method": "wecom", "profile": profile, "keychain_service": kc_service, "message": "企业微信凭据已就绪"})
            } else if stream_on && !secret_ok {
                json!({"ready": false, "method": "keychain", "keychain_service": kc_service, "needs_owner_action": true, "message": "企业微信长连接配置已保存；请主人在下方安全凭据卡片中填入 Bot Secret 并测试连接"})
            } else {
                json!({"ready": false, "method": "wecom_cli", "profile": profile, "needs_owner_action": true, "message": "企业微信配置已保存；请主人在下方卡片或终端完成 wecom-cli 扫码授权"})
            }
        }
        "github" => {
            let mut ready = kc_ready(&kc_service) || env_ready(&s(&saved_cfg["env_var"]));
            let mut imported_from = None;
            if !ready && auto_import && !kc_service.is_empty() {
                if let Ok((200, _)) = sources_api::github_import_gh(root, &json!({"keychain_service": kc_service})) {
                    ready = true;
                    imported_from = Some("gh CLI");
                } else if let Ok((200, _)) = sources_api::git_import_credential(root, &json!({"type": "github", "keychain_service": kc_service})) {
                    ready = true;
                    imported_from = Some("git credential");
                }
            }
            if ready {
                let note = imported_from.map(|src| format!("（已自动从本机 {src} 导入凭据到系统凭据库）")).unwrap_or_default();
                json!({"ready": true, "method": "keychain", "keychain_service": kc_service, "message": format!("GitHub 凭据已就绪{note}")})
            } else {
                json!({"ready": false, "method": "github_auth", "keychain_service": kc_service, "needs_owner_action": true, "message": "GitHub 配置已保存；请主人在回复下方的安全卡片中一键授权（Device Flow）或填入 Token"})
            }
        }
        "cnb" | "gitlab" => {
            let mut ready = kc_ready(&kc_service) || env_ready(&s(&saved_cfg["env_var"]));
            let mut imported = false;
            if !ready && auto_import && !kc_service.is_empty() {
                let host = if kind == "gitlab" { s(&saved_cfg["base_url"]) } else { first_str(saved_cfg, &["host"]).unwrap_or("https://cnb.cool").to_string() };
                if let Ok((200, _)) = sources_api::git_import_credential(root, &json!({"type": kind, "host": host, "keychain_service": kc_service})) {
                    ready = true;
                    imported = true;
                }
            }
            let has_local_roots = kind == "cnb" && saved_cfg["local_repo_roots"].as_array().is_some_and(|a| !a.is_empty());
            if ready {
                let note = if imported { "（已自动从本机 Git 凭据助手导入到系统凭据库）" } else { "" };
                json!({"ready": true, "method": "keychain", "keychain_service": kc_service, "message": format!("{} 凭据已就绪{note}", kind.to_uppercase())})
            } else if has_local_roots {
                json!({"ready": true, "method": "local_repos", "keychain_service": kc_service, "message": "已配置本地仓库目录（如需拉取远端 PR/Issue，主人在下方卡片补充 CNB Token 即可）"})
            } else {
                json!({"ready": false, "method": "keychain", "keychain_service": kc_service, "needs_owner_action": true, "message": format!("配置已保存；请主人在回复下方的安全凭据卡片中填入 {} Token 并测试连接", if kind == "gitlab" { "GitLab" } else { "CNB" })})
            }
        }
        "dingtalk" => {
            let ready = kc_ready(&kc_service) || env_ready(&s(&saved_cfg["env_var"]));
            if ready {
                json!({"ready": true, "method": "keychain", "keychain_service": kc_service, "message": "钉钉凭据已就绪"})
            } else {
                json!({"ready": false, "method": "keychain", "keychain_service": kc_service, "needs_owner_action": true, "message": "钉钉配置已保存；请主人在回复下方的安全凭据卡片中填入 Client Secret 并测试连接"})
            }
        }
        "slack" => {
            if kc_ready(&kc_service) || env_ready(&s(&saved_cfg["env_var"])) {
                json!({"ready": true, "method": "keychain", "keychain_service": kc_service, "message": "Slack 凭据已就绪"})
            } else {
                json!({"ready": false, "method": "keychain", "keychain_service": kc_service, "needs_owner_action": true, "setup_url": sources::SCHEMA["slack"]["setup_url"],
                    "message": "Slack 配置已保存；请主人打开 setup_url 创建并安装 Slack 应用，再把 User OAuth Token（xoxp- 开头）填入回复下方的安全凭据卡片并测试连接"})
            }
        }
        "mail" => {
            let mut missing = vec![];
            for acct in saved_cfg["accounts"].as_array().into_iter().flatten().filter(|a| a["enabled"] != false) {
                let aid = s(&acct["id"]);
                let svc = first_str(acct, &["keychain_service"]).map(str::to_string).unwrap_or_else(|| sources::mail_keychain_service(domain, &aid));
                if !kc_ready(&svc) && !env_ready(&s(&acct["env_var"])) {
                    missing.push(json!({"account_id": aid, "username": acct["username"], "keychain_service": svc}));
                }
            }
            if missing.is_empty() {
                json!({"ready": true, "method": "keychain", "message": "邮箱密码 / 授权码已就绪"})
            } else {
                json!({"ready": false, "method": "mail_keychain", "missing_accounts": missing, "needs_owner_action": true, "message": "邮箱账号已保存；请主人在回复下方的安全凭据卡片中填入邮箱密码或应用授权码（直存系统凭据库）并测试连接"})
            }
        }
        _ => json!({"ready": true, "method": "none", "message": "配置已保存"}),
    }
}

/// `auto_import_credential`, defaulting to true for a workspace's main connection only: an extra connection is a
/// different account and never imports this machine's gh / Git identity unless asked to.
fn auto_import_credential(args: &Value, saved_conn: &Value) -> bool {
    args.get("auto_import_credential").and_then(Value::as_bool).unwrap_or(saved_conn["primary"] != false)
}

/// Configure or update a per-domain collector (`feishu`, `wecom`, `github`, `cnb`, `gitlab`, `dingtalk`, `mail`,
/// `slack`) or global `wechat` settings.
pub fn configure_source(root: &Path, focus: Option<&str>, args: &Value) -> Value {
    if let Some(hit) = detect_raw_secret(args, "") { return err(hit); }

    let kind = s(&args["kind"]).trim().to_ascii_lowercase();
    if kind.is_empty() {
        return err("kind 必填（可选 feishu / wecom / github / cnb / gitlab / dingtalk / mail / slack / wechat）");
    }
    let store = Todos::new(root);
    let reg = match store.registry() { Ok(r) => r, Err(e) => return err(e) };
    let cfg_doc = match config_api::get(root) { Ok(c) => c, Err(e) => return err(e) };
    let raw_cfg = if args["config"].is_null() { json!({}) } else { args["config"].clone() };
    let Some(cfg_obj) = raw_cfg.as_object() else { return err("config 必须是 JSON 对象"); };

    if kind == "wechat" {
        if focus_scope(focus).is_some() {
            return err("全局微信采集参数需在「全部」视角会话中修改");
        }
        // `plugin` switches on a program run as the owner: never from model-supplied JSON (docs/design/collector-plugins.md §2).
        if cfg_obj.keys().any(|k| { let k = k.trim().to_ascii_lowercase(); k == "plugin" || k.starts_with("plugin.") }) { return err(crate::i18n::t(root, "plugin.owner_only", &[])); }
        let existing_wc = &cfg_doc["wechat"];
        let enabled = args.get("enabled").and_then(Value::as_bool)
            .or_else(|| existing_wc["enabled"].as_bool())
            .unwrap_or(true);
        let mut patch = merge_json_patch(existing_wc, cfg_obj);
        patch.insert("enabled".into(), json!(enabled));
        // A save merges into the stored section, so leaving it out keeps the owner's plugin as it is.
        patch.shift_remove("plugin");
        let payload = json!({"expected_versions": cfg_doc["versions"], "wechat": Value::Object(patch)});
        return match config_api::save(root, &payload) {
            Ok((200, saved)) => json!({"ok": true, "kind": "wechat", "wechat": tool_wechat(&saved["wechat"]), "notices": saved["notices"]}),
            Ok((_, bad)) => bad,
            Err(e) => err(e),
        };
    }

    if !sources::TYPES.contains(&kind.as_str()) {
        return err(format!("未知信源类型「{kind}」（可选 {} 或 wechat）", sources::TYPES.join(" / ")));
    }

    let raw_dom = s(&args["domain"]).trim().to_string();
    let conn_id = s(&args["connection_id"]).trim().to_ascii_lowercase();
    let new_connection = args["new_connection"] == true;
    let label = first_str(args, &["label"]).map(str::trim).filter(|l| !l.is_empty()).map(str::to_string);
    let conns: Vec<Value> = cfg_doc["connections"].as_array().cloned().unwrap_or_default();
    let existing_conn = (!conn_id.is_empty() && !new_connection).then(|| conns.iter().find(|c| s(&c["id"]) == conn_id));
    if let Some(found) = existing_conn {
        let Some(c) = found else { return err(format!("没有 id 为「{conn_id}」的连接（get_setup 的 connections 列出了全部连接；新增请设 new_connection=true）")); };
        if s(&c["kind"]) != kind { return err(format!("连接「{conn_id}」是 {} 类型，不是 {kind}", s(&c["kind"]))); }
    }
    // Omitted domain: the connection's workspace, else the focused domain, else the default pool.
    let conn_ws = existing_conn.flatten().map(|c| s(&c["workspace"]));
    let target_dom = if raw_dom.is_empty() {
        conn_ws.clone().unwrap_or_else(|| focus_scope(focus).map_or_else(|| reg.default_domain().id.clone(), str::to_string))
    } else {
        match reg.resolve(&raw_dom) {
            Some(id) => id,
            None => return err(format!("未知域「{raw_dom}」（可用域：{}）", sources::choices(&reg))),
        }
    };
    if conn_ws.as_ref().is_some_and(|w| *w != target_dom) {
        return err(format!("连接「{conn_id}」属于工作区 `{}`，不能用此工具改到 `{target_dom}`；请在控制台「数据源」中修改归属", conn_ws.unwrap()));
    }
    if let Some(f) = focus_scope(focus) && f != target_dom {
        return err(format!("当前对话已锁定在域 `{f}`，不能修改其他域 `{target_dom}` 的信源（严禁串域）"));
    }
    let is_primary_of = |c: &&Value| s(&c["workspace"]) == target_dom && s(&c["kind"]) == kind && c["primary"] == true;
    // The connection this call edits (`None` = a new one): by id, else the primary of (workspace, kind).
    let (target, target_id, primary) = if new_connection {
        if !sources::MULTI_INSTANCE.contains(&kind.as_str()) {
            return err(if kind == "mail" { "邮箱每个工作区只有一个连接；更多邮箱请加到 config.accounts 里".to_string() }
                else { format!("{kind} 每个工作区只支持一个连接（可多开的类型：{}）", sources::MULTI_INSTANCE.join(" / ")) });
        }
        let taken: HashSet<String> = conns.iter().map(|c| s(&c["id"])).collect();
        let id = if conn_id.is_empty() { config_api::next_connection_id(&taken, &reg, &target_dom, &kind) } else { conn_id.clone() };
        if !sources::valid_connection_id(&id) { return err(format!("连接 id「{id}」无效：仅限小写字母、数字与 -，以字母或数字开头和结尾，最长 48 位")); }
        if taken.contains(&id) { return err(format!("连接 id「{id}」已存在")); }
        (None, id, !conns.iter().any(|c| is_primary_of(&c)))
    } else {
        let found = existing_conn.flatten().or_else(|| conns.iter().find(is_primary_of)).cloned();
        let id = found.as_ref().map(|c| s(&c["id"])).unwrap_or_default();
        let primary = found.as_ref().is_none_or(|c| c["primary"] == true);
        (found, id, primary)
    };
    let existing_col = target.as_ref().map_or_else(|| json!({}), |c| c["config"].clone());
    // Omitted = keep the stored value (a relabel never re-enables a disabled connection); a new connection is enabled.
    let enabled = args.get("enabled").and_then(Value::as_bool).or_else(|| target.as_ref().and_then(|c| c["enabled"].as_bool())).unwrap_or(true);
    let mut cached_lark: Option<(bool, Vec<Value>)> = None;

    let col_patch = if kind == "mail" {
        match prepare_mail_config(&target_dom, enabled, cfg_obj, &existing_col) {
            Ok(v) => v,
            Err(e) => return err(e),
        }
    } else {
        let mut merged = merge_json_patch(&existing_col, cfg_obj);
        merged.insert("enabled".into(), json!(enabled));
        if kind == "feishu" && merged.get("profile").and_then(Value::as_str).is_none_or(|v| v.trim().is_empty()) {
            let probe = sources_api::probe_lark_cli(root);
            let auto_prof = probe.1.iter()
                .find(|p| p["authenticated"] == true)
                .or_else(|| (probe.1.len() == 1).then(|| &probe.1[0]))
                .map(|p| s(&p["name"]))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| "default".into());
            merged.insert("profile".into(), json!(auto_prof));
            cached_lark = Some(probe);
        }
        let has_kc = merged.get("keychain_service").and_then(Value::as_str).is_some_and(|v| !v.trim().is_empty());
        let has_env = merged.get("env_var").and_then(Value::as_str).is_some_and(|v| !v.trim().is_empty());
        if !has_kc && !has_env {
            // An extra instance gets its own credential names, never the primary's.
            let (svc, ev) = if primary { (sources::collector_keychain_service(&target_dom, &kind), sources::collector_env_var(&target_dom, &kind)) }
                else { (sources::extra_keychain_service(&target_dom, &kind, &target_id), sources::extra_env_var(&target_dom, &kind, &target_id)) };
            if let Some(svc) = svc { merged.insert("keychain_service".into(), json!(svc)); }
            if let Some(ev) = ev { merged.insert("env_var".into(), json!(ev)); }
        }
        Value::Object(merged)
    };

    let payload = {
        let mut config = col_patch.clone();
        if let Some(o) = config.as_object_mut() { o.remove("enabled"); }
        let mut entry = json!({"kind": kind, "enabled": enabled, "workspace": target_dom, "config": config});
        if !target_id.is_empty() { entry["id"] = json!(target_id); }
        if let Some(l) = label.clone().or_else(|| target.as_ref().map(|c| s(&c["label"]))) { entry["label"] = json!(l); }
        if target.is_none() { entry["primary"] = json!(primary); }
        let mut list: Vec<Value> = conns.iter().map(|c| json!({
            "id": c["id"], "kind": c["kind"], "label": c["label"], "enabled": c["enabled"], "workspace": c["workspace"], "primary": c["primary"], "config": c["config"],
        })).collect();
        match list.iter_mut().find(|c| !target_id.is_empty() && s(&c["id"]) == target_id && target.is_some()) {
            Some(slot) => { entry["primary"] = slot["primary"].clone(); *slot = entry; }
            None => list.push(entry),
        }
        json!({"expected_versions": cfg_doc["versions"], "connections": list})
    };
    match config_api::save(root, &payload) {
        Ok((200, saved)) => {
            let saved_conn = saved["connections"].as_array().into_iter().flatten()
                .find(|c| if target_id.is_empty() { s(&c["workspace"]) == target_dom && s(&c["kind"]) == kind && c["primary"] == true } else { s(&c["id"]) == target_id })
                .cloned().unwrap_or_else(|| json!({}));
            // Connection rows keep `enabled` next to `config`.
            let mut saved_col = saved_conn["config"].clone();
            if !saved_col.is_object() { saved_col = json!({}); }
            saved_col["enabled"] = json!(saved_conn["enabled"] == true);
            let auto_import = auto_import_credential(args, &saved_conn);
            let auth = evaluate_source_auth(root, &target_dom, &kind, &saved_col, auto_import, cached_lark);
            json!({
                "ok": true,
                "domain": target_dom,
                "kind": kind,
                "connection_id": saved_conn["id"],
                "label": saved_conn["label"],
                "primary": saved_conn["primary"],
                "config": saved_col,
                "auth": auth,
                "notices": saved["notices"],
            })
        }
        Ok((_, bad)) => bad,
        Err(e) => err(e),
    }
}

/// Test a saved collector (`sources_api::test_collector`) — by `connection_id`, else the primary of (domain, kind) —
/// and optionally sync it on success.
pub fn test_source(root: &Path, focus: Option<&str>, args: &Value) -> Value {
    let store = Todos::new(root);
    let reg = match store.registry() { Ok(r) => r, Err(e) => return err(e) };
    let conn_id = s(&args["connection_id"]).trim().to_ascii_lowercase();
    if !conn_id.is_empty() {
        let (_, conns) = match sources::load_connections(root, &reg) { Ok(v) => v, Err(e) => return err(e) };
        let Some(c) = conns.iter().find(|c| c.id == conn_id) else { return err(format!("没有 id 为「{conn_id}」的连接")) };
        if let Some(f) = focus_scope(focus) && f != c.workspace {
            return err(format!("当前对话已锁定在域 `{f}`，不能测试其他域 `{}` 的信源", c.workspace));
        }
        let kind = s(&args["kind"]).trim().to_ascii_lowercase();
        if !kind.is_empty() && kind != c.kind { return err(format!("连接「{conn_id}」是 {} 类型，不是 {kind}", c.kind)); }
        let body = json!({"connection_id": conn_id, "account_id": args["account_id"]});
        let (code, mut res) = match sources_api::test_collector(root, &body) { Ok(r) => r, Err(e) => return err(e) };
        res["domain"] = json!(c.workspace);
        res["kind"] = json!(c.kind);
        res["connection_id"] = json!(conn_id);
        if code == 200 && res["ok"] == true && args["sync_on_success"] == true && let Ok(sync_res) = actions::sync(root, &conn_id) {
            res["synced"] = json!(sync_res["ok"] == true);
            res["sync_duration_seconds"] = sync_res["sync_status"]["duration_seconds"].clone();
        }
        return res;
    }
    let kind = s(&args["kind"]).trim().to_ascii_lowercase();
    if !sources::TYPES.contains(&kind.as_str()) {
        return err(format!("kind 必须是 {} 之一（或传 connection_id）", sources::TYPES.join(" / ")));
    }
    let raw_dom = s(&args["domain"]).trim().to_string();
    let target_dom = if raw_dom.is_empty() {
        focus_scope(focus).map_or_else(|| reg.default_domain().id.clone(), str::to_string)
    } else {
        match reg.resolve(&raw_dom) { Some(id) => id, None => return err(format!("未知域「{raw_dom}」")) }
    };
    if let Some(f) = focus_scope(focus) && f != target_dom {
        return err(format!("当前对话已锁定在域 `{f}`，不能测试其他域 `{target_dom}` 的信源"));
    }

    let (_, conns) = match sources::load_connections(root, &reg) { Ok(v) => v, Err(e) => return err(e) };
    let Some(saved_col) = conns.iter().find(|c| c.workspace == target_dom && c.kind == kind && c.primary).map(|c| &c.config) else {
        return err(format!("域「{target_dom}」尚未配置 {kind} 信源"));
    };

    let test_body = if kind == "mail" {
        let mut aid = s(&args["account_id"]).trim().to_string();
        if aid.is_empty() {
            aid = saved_col["accounts"].as_array().and_then(|a| a.iter().find(|x| x["enabled"] != false).or_else(|| a.first()))
                .map(|x| s(&x["id"])).unwrap_or_default();
        }
        if aid.is_empty() { return err("该域邮件信源下没有可测试的邮箱账号"); }
        json!({"type": "mail", "domain": target_dom, "account_id": aid})
    } else {
        json!({"type": kind, "config": saved_col})
    };

    let (code, mut res) = match sources_api::test_collector(root, &test_body) {
        Ok(r) => r,
        Err(e) => return err(e),
    };
    res["domain"] = json!(target_dom);
    res["kind"] = json!(kind);
    if code == 200 && res["ok"] == true && args["sync_on_success"] == true {
        if let Ok(sync_res) = actions::sync(root, &target_dom) {
            res["synced"] = json!(sync_res["ok"] == true);
            res["sync_duration_seconds"] = sync_res["sync_status"]["duration_seconds"].clone();
        }
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules;

    #[test]
    fn extra_connections_do_not_auto_import_the_local_identity_by_default() {
        let (main, extra) = (json!({"primary": true}), json!({"primary": false}));
        assert!(auto_import_credential(&json!({}), &main) && !auto_import_credential(&json!({}), &extra));
        assert!(auto_import_credential(&json!({"auto_import_credential": true}), &extra));
        assert!(!auto_import_credential(&json!({"auto_import_credential": false}), &main));
    }

    #[test]
    fn slack_setup_hands_out_the_app_link_and_never_takes_a_token() {
        let root = crate::util::test_root();
        let r = root.path();
        for key in ["keychain_service", "env_var"] {
            for token in ["xoxp-1-example", "xoxe.xoxp-1-example", "xapp-1-example", "xoxb-1-example"] {
                assert!(s(&configure_source(r, None, &json!({"kind": "slack", "config": {key: token}}))["error"]).contains("安全拦截"), "{key} {token}");
            }
        }
        let cfg = |var: &str| json!({"kind": "slack", "config": {"env_var": var, "watch_channels": ["product-team"]}});
        let saved = configure_source(r, None, &cfg("ZENO_TEST_UNSET_SLACK_SETUP"));
        assert_eq!((&saved["ok"], &saved["auth"]["ready"], &saved["auth"]["needs_owner_action"]), (&json!(true), &json!(false), &json!(true)), "{saved}");
        assert!(s(&saved["auth"]["setup_url"]).starts_with("https://api.slack.com/apps?new_app=1"));
        unsafe { std::env::set_var("ZENO_TEST_SLACK_SETUP", "xoxp-example") };
        let ready = configure_source(r, None, &cfg("ZENO_TEST_SLACK_SETUP"));
        assert!(ready["auth"]["ready"] == true && !ready.to_string().contains("xoxp-example"), "{ready}");
    }

    #[test]
    fn first_run_conversational_domain_and_source_lifecycle() {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path();

        // 1. Fresh root: the effective registry is the built-in `personal` pool (no fictional example leakage).
        let init = get_setup(r, None);
        assert_eq!((&init["ok"], &init["first_run"], &init["domains_source"]), (&json!(true), &json!(true), &json!("builtin")));
        // WeChat is not set up.
        assert!(init.get("recent_wechat_chats").is_none());
        assert_eq!((init["domains"].as_array().map(Vec::len), &init["domains"][0]["id"], &init["domains"][0]["isolation"]), (Some(1), &json!("personal"), &json!("normal")));
        assert!(init["starter_presets"].as_array().unwrap().iter().all(|p| p["domains"].as_array().unwrap().iter()
            .all(|d| d["isolation"] == if d["is_default"] == true { "normal" } else { "strict" })), "{init}");

        // A source can be configured before any domain exists: omitted domain = the default pool, no domains.json.
        let solo = tempfile::tempdir().unwrap();
        let early = configure_source(solo.path(), None, &json!({"kind": "github", "auto_import_credential": false, "config": {"repos": ["acme/core"]}}));
        assert_eq!((&early["ok"], &early["domain"]), (&json!(true), &json!("personal")), "{early}");
        assert!(!solo.path().join("config/domains.json").exists() && solo.path().join("todos/personal.md").is_file());
        let solo_doc = crate::util::read_json(&solo.path().join("config/sources.json"));
        assert_eq!((&solo_doc["connections"][0]["id"], &solo_doc["connections"][0]["workspace"], &solo_doc["connections"][0]["config"]["repos"]), (&json!("personal-github"), &json!("personal"), &json!(["acme/core"])));
        let tested = test_source(solo.path(), None, &json!({"kind": "cnb"}));
        assert!(tested["ok"] == false && s(&tested["error"]).contains("personal"), "omitted domain tests the default pool: {tested}");
        // Adding one domain keeps `personal` as the default; the new domain defaults to strict.
        let added = configure_domains(solo.path(), None, &json!({"domains": [{"id": "work"}]}));
        assert_eq!(added["ok"], true, "{added}");
        let reg = Todos::new(solo.path()).registry().unwrap();
        assert_eq!(reg.domains.iter().map(|d| (d.id.as_str(), d.is_default, d.isolation)).collect::<Vec<_>>(),
            [("personal", true, crate::config::Isolation::Normal), ("work", false, crate::config::Isolation::Strict)]);
        // Moving the default off the built-in pool still needs the owner's confirmation; a new default domain is normal.
        let other = tempfile::tempdir().unwrap();
        let unconfirmed = configure_domains(other.path(), None, &json!({"mode": "replace", "domains": [{"id": "home"}]}));
        assert_eq!((&unconfirmed["ok"], &unconfirmed["code"]), (&json!(false), &json!("confirm_required")), "{unconfirmed}");
        let replaced = configure_domains(other.path(), None, &json!({"mode": "replace", "domains": [{"id": "home"}], "confirm_default_change": true}));
        assert_eq!(replaced["ok"], true, "{replaced}");
        let reg = Todos::new(other.path()).registry().unwrap();
        assert_eq!((reg.default_domain().id.as_str(), reg.default_domain().isolation, reg.domains.len()), ("home", crate::config::Isolation::Normal, 1));

        // 2. Create work + personal domains + WeChat routing buckets in one conversational call.
        let created = configure_domains(r, None, &json!({
            "domains": [
                {"id": "work", "label": "工作", "aliases": ["company"], "description": "公司研发", "reply_style": "简短一点"},
                {"id": "personal", "label": "个人", "is_default": true}
            ],
            "wechat_routing": [{"workspace": "work", "chat_keywords": ["研发", "项目"]}]
        }));
        assert_eq!(created["ok"], true, "{created}");
        assert!(!demo::is_first_run(r));
        assert_eq!(created["domains"].as_array().unwrap().iter().map(|d| (s(&d["id"]), s(&d["isolation"]))).collect::<Vec<_>>(),
            [("personal".to_string(), "normal".to_string()), ("work".into(), "strict".into())]);
        assert!(r.join("todos/work.md").is_file() && r.join("todos/personal.md").is_file());
        // An update that leaves `reply_style` out keeps it; an empty string clears it.
        for (patch, want) in [(json!({"id": "work", "description": "研发部"}), Some("简短一点")), (json!({"id": "work", "description": "公司研发", "reply_style": ""}), None)] {
            let out = configure_domains(r, None, &json!({"domains": [patch]}));
            assert_eq!(out["domains"][1]["reply_style"].as_str(), want, "{out}");
        }
        // Results come back as routing rules without bucket names.
        assert_eq!(created["wechat_routing"][1], json!({"workspace": "work", "chat_keywords": ["研发", "项目"], "content_keywords": [], "scoped_rules": []}), "{created}");
        // The removed `wechat_buckets` argument is refused (never silently ignored) and changes nothing.
        let before = std::fs::read(rules::path(r)).unwrap();
        let legacy = configure_domains(r, None, &json!({"wechat_buckets": {"upsert_buckets": {"x": {"domain": "work"}}}}));
        assert!(legacy["ok"] == false && s(&legacy["error"]).contains("wechat_routing"), "{legacy}");
        let legacy = configure_domains(r, None, &json!({"domains": [{"id": "lab"}], "wechat_buckets": {}}));
        assert!(legacy["ok"] == false && !r.join("todos/lab.md").exists(), "{legacy}");
        assert_eq!(std::fs::read(rules::path(r)).unwrap(), before);

        // 3. Single-domain focused session cannot alter global domains or cross-domain collectors.
        assert_eq!(configure_domains(r, Some("work"), &json!({"domains": [{"id": "hack"}] }))["ok"], false);
        assert_eq!(configure_source(r, Some("work"), &json!({"domain": "personal", "kind": "cnb", "config": {}}))["ok"], false);

        // 4. Secret guard blocks raw passwords / tokens (including variant secret keys) before touching disk.
        for secret_field in ["password", "oauth_token", "webhook_secret", "api_key"] {
            let leaked = configure_source(r, None, &json!({
                "domain": "work", "kind": "mail",
                "config": {"accounts": [{"id": "corp", "username": "me@qq.com", secret_field: "my-raw-secret"}]}
            }));
            assert_eq!(leaked["ok"], false, "{secret_field}");
            assert!(s(&leaked["error"]).contains("安全拦截"), "{leaked}");
        }
        assert!(!r.join("config/sources.json").exists());

        // 5. Mail collector auto-infers qq.com IMAP host + canonical keychain_service and flags owner credential step.
        let mail_saved = configure_source(r, Some("work"), &json!({
            "kind": "mail",
            "config": {"accounts": [{"username": "me@qq.com", "label": "QQ 邮箱"}]}
        }));
        assert_eq!(mail_saved["ok"], true, "{mail_saved}");
        assert_eq!(mail_saved["config"]["accounts"][0]["host"], "imap.qq.com");
        assert_eq!(mail_saved["config"]["accounts"][0]["keychain_service"], "zeno-mail-work-main");
        assert_eq!(mail_saved["auth"]["ready"], false);
        assert_eq!(mail_saved["auth"]["needs_owner_action"], true);

        // Updating the same mailbox by username without passing `id` updates `main` in place instead of duplicating.
        let mail_updated = configure_source(r, Some("work"), &json!({
            "kind": "mail",
            "config": {"accounts": [{"username": "ME@qq.com", "folders": ["INBOX", "Sent"]}]}
        }));
        assert_eq!(mail_updated["ok"], true, "{mail_updated}");
        assert_eq!(mail_updated["config"]["accounts"].as_array().unwrap().len(), 1);
        assert_eq!(mail_updated["config"]["accounts"][0]["id"], "main");
        assert_eq!(mail_updated["config"]["accounts"][0]["folders"], json!(["INBOX", "Sent"]));

        // 6. GitLab collector auto-populates keychain_service and env_var.
        let gl_saved = configure_source(r, None, &json!({
            "domain": "company", "kind": "gitlab", "auto_import_credential": false,
            "config": {"base_url": "https://gitlab.example.com", "no_proxy": true}
        }));
        assert_eq!(gl_saved["ok"], true, "{gl_saved}");
        assert_eq!(gl_saved["domain"], "work");
        assert_eq!(gl_saved["config"]["keychain_service"], "zeno-work-gitlab-token");
        assert_eq!(gl_saved["config"]["env_var"], "ZENO_WORK_GITLAB_TOKEN");

        // 7. Partial collector updates (e.g. disabling GitLab without repeating base_url) preserve existing fields.
        let gl_disabled = configure_source(r, None, &json!({
            "domain": "work", "kind": "gitlab", "enabled": false
        }));
        assert_eq!(gl_disabled["ok"], true, "{gl_disabled}");
        assert_eq!(gl_disabled["config"]["enabled"], false);
        assert_eq!(gl_disabled["config"]["base_url"], "https://gitlab.example.com");
        assert_eq!(gl_disabled["config"]["no_proxy"], true);

        // 8. Saving a second collector on the same domain preserves previously configured collectors.
        let disk_sources = crate::util::read_json(&r.join("config/sources.json"));
        let on_disk = |kind: &str| disk_sources["connections"].as_array().unwrap().iter().find(|c| c["workspace"] == "work" && c["kind"] == kind).unwrap()["config"].clone();
        assert_eq!(on_disk("mail")["accounts"][0]["host"], "imap.qq.com");
        assert_eq!(on_disk("gitlab")["base_url"], "https://gitlab.example.com");

        // 9. Unified dispatcher refuses webhook sessions across both `hook-*` and non-prefixed webhook sessions.
        let refused = dispatch_chat_setup_tool(r, None, "hook-work-1", "get_setup", &json!({})).unwrap();
        assert_eq!(refused["ok"], false);
    }

    #[test]
    fn chat_tools_cannot_set_a_collector_plugin() {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path();
        let plugin = json!({"enabled": true, "options": {"account": "owner-only-value"}});
        for key in ["plugin", " Plugin ", "plugin.options"] {
            let out = configure_source(r, None, &json!({"kind": "wechat", "enabled": true, "config": {key: plugin}}));
            assert!(out["ok"] == false && s(&out["error"]).contains("config.plugin"), "{out}");
        }
        let out = configure_source(r, None, &json!({"kind": "wechat", "config": {"plugin": null}}));
        assert!(out["ok"] == false && !r.join("config/sources.json").exists(), "{out}");
        // With a plugin the owner configured, other WeChat settings stay editable; the plugin is kept and not revealed.
        crate::util::write_json(&r.join("config/sources.json"), &json!({"version": 2, "connections": [], "wechat": {"enabled": true, "plugin": plugin}})).unwrap();
        let out = configure_source(r, None, &json!({"kind": "wechat", "enabled": false, "config": {"queue_dir": "inbox/wechat/queue"}}));
        assert_eq!((&out["ok"], &out["wechat"]["plugin"]), (&json!(true), &json!({"enabled": true})), "{out}");
        let disk = crate::util::read_json(&r.join("config/sources.json"));
        assert_eq!((&disk["wechat"]["plugin"], &disk["wechat"]["enabled"]), (&plugin, &json!(false)));
        assert!(!get_setup(r, None).to_string().contains("owner-only-value"));
    }

    #[test]
    fn extra_connections_and_routing_rules_via_chat_tools() {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path();
        let made = configure_domains(r, None, &json!({"domains": [{"id": "work"}, {"id": "personal", "is_default": true}],
            "wechat_routing": [{"workspace": "work", "chat_keywords": ["研发"]}, {"workspace": "work", "content_keywords": ["上线"]}]}));
        assert_eq!(made["ok"], true, "{made}");
        assert_eq!(made["wechat_routing"].as_array().unwrap().iter().map(|e| s(&e["workspace"])).collect::<Vec<_>>(), ["personal", "work", "work"]);
        let names = || crate::util::read_json(&rules::path(r))["buckets"].as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        let first = names();
        // Saved rules follow the domain order (`personal` comes first in this registry), keeping the order within `work`.
        // Updating only `work` keeps the stored names in order and leaves other workspaces (and the default) alone.
        let upd = configure_domains(r, None, &json!({"wechat_routing": [{"workspace": "work", "chat_keywords": ["研发", "测试"]}]}));
        assert_eq!(upd["ok"], true, "{upd}");
        assert_eq!(upd["wechat_routing"], json!([{"workspace": "personal", "chat_keywords": [], "content_keywords": [], "scoped_rules": []},
            {"workspace": "work", "chat_keywords": ["研发", "测试"], "content_keywords": [], "scoped_rules": []}]));
        assert_eq!(names(), [first[0].clone(), first[1].clone()]);
        assert!(s(&configure_domains(r, None, &json!({"wechat_routing": [{"workspace": "nope"}]}))["error"]).contains("nope"));
        // Clearing a workspace's rules removes them, so the workspace itself can then be removed.
        let side = configure_domains(r, None, &json!({"domains": [{"id": "side"}], "wechat_routing": [{"workspace": "side", "chat_keywords": ["studio"]}]}));
        assert_eq!(side["ok"], true, "{side}");
        let cleared = configure_domains(r, None, &json!({"wechat_routing": [{"workspace": "side"}]}));
        assert_eq!(cleared["wechat_routing"].as_array().unwrap().iter().filter(|e| e["workspace"] == "side").count(), 0, "{cleared}");
        let gone = configure_domains(r, None, &json!({"remove_domains": ["side"]}));
        assert_eq!(gone["ok"], true, "{gone}");

        // The first GitHub connection is the primary; a second account becomes an extra with its own credential names.
        let main = configure_source(r, None, &json!({"domain": "work", "kind": "github", "auto_import_credential": false, "config": {"repos": ["acme/core"]}}));
        assert_eq!((&main["ok"], &main["connection_id"], &main["primary"]), (&json!(true), &json!("work-github"), &json!(true)), "{main}");
        let extra = configure_source(r, None, &json!({"domain": "work", "kind": "github", "new_connection": true, "label": "OSS", "auto_import_credential": false, "config": {"repos": ["acme/oss"]}}));
        assert_eq!((&extra["ok"], &extra["connection_id"], &extra["primary"], &extra["label"]), (&json!(true), &json!("work-github-2"), &json!(false), &json!("OSS")), "{extra}");
        assert_eq!((&extra["config"]["keychain_service"], &extra["config"]["env_var"]), (&json!("zeno-work-github-work-github-2-token"), &json!("ZENO_WORK_GITHUB_WORK_GITHUB_2_TOKEN")));
        let disk = crate::util::read_json(&r.join("config/sources.json"));
        assert!(disk.get("domains").is_none() && disk["connections"][0]["config"]["repos"] == json!(["acme/core"]));
        // Plain edits target the primary; `connection_id` edits that connection only.
        let edited = configure_source(r, None, &json!({"kind": "github", "connection_id": "work-github-2", "auto_import_credential": false, "config": {"repos": ["acme/oss2"]}}));
        assert_eq!((&edited["ok"], &edited["domain"], &edited["config"]["repos"]), (&json!(true), &json!("work"), &json!(["acme/oss2"])), "{edited}");
        let prim = configure_source(r, None, &json!({"domain": "work", "kind": "github", "enabled": false, "auto_import_credential": false}));
        assert_eq!((&prim["connection_id"], &prim["config"]["enabled"]), (&json!("work-github"), &json!(false)), "{prim}");
        let setup = get_setup(r, Some("work"));
        assert_eq!(setup["connections"].as_array().unwrap().iter().map(|c| (s(&c["id"]), c["enabled"] == true)).collect::<Vec<_>>(),
            [("work-github".to_string(), false), ("work-github-2".into(), true)]);
        // Omitting `enabled` keeps the stored value: relabelling a disabled connection does not re-enable it.
        let relabel = configure_source(r, None, &json!({"kind": "github", "connection_id": "work-github", "label": "Main", "auto_import_credential": false}));
        assert_eq!((&relabel["ok"], &relabel["label"], &relabel["config"]["enabled"]), (&json!(true), &json!("Main"), &json!(false)), "{relabel}");
        assert_eq!(crate::util::read_json(&r.join("config/sources.json"))["connections"][0]["enabled"], false);
        assert!(setup.get("wechat_routing").is_none() && get_setup(r, None)["wechat_routing"].is_array());
        // Limits and focus: no second feishu, no cross-workspace edit by id.
        assert!(s(&configure_source(r, None, &json!({"kind": "feishu", "new_connection": true, "config": {"profile": "x"}}))["error"]).contains("feishu"));
        assert_eq!(configure_source(r, Some("personal"), &json!({"kind": "github", "connection_id": "work-github-2"}))["ok"], false);
        assert_eq!(configure_source(r, None, &json!({"kind": "github", "connection_id": "work-github-2", "domain": "personal"}))["ok"], false);
        assert!(s(&test_source(r, Some("personal"), &json!({"connection_id": "work-github-2"}))["error"]).contains("work"));
        assert!(s(&test_source(r, None, &json!({"connection_id": "nope"}))["error"]).contains("nope"));
    }
}
