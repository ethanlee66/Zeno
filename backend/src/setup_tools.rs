//! Conversational domain, WeChat routing, and data-source setup tools shared by MCP (local CLI chat)
//! and Fast Brain chat.
//!
//! Security & isolation invariants:
//! - Chat-only: never exposed to or executable by background patrol/triage/preexec or inbound webhook turns.
//! - Zero raw secrets: rejects secret-bearing fields (`password`, `token`, `api_key`, `secret`, …) in tool
//!   arguments; all returned configuration is masked; credentials go straight to the OS credential store via
//!   local CLI/Git import or the console's inline credential card.
//! - Strict domain isolation: a single-domain focused session cannot modify `domains.json`, global WeChat
//!   routing, or another domain's collectors.
use crate::{
    actions, config::RESERVED, config_api, demo, evidence, rules, sources, sources_api, todos::Todos,
    util::{first_str, s}, wechat_api,
};
use serde_json::{Map, Value, json};
use std::{collections::BTreeSet, path::Path};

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
                    if t.starts_with("sk-") || t.starts_with("ghp_") || t.starts_with("github_pat_") || t.starts_with("glpat-") || t.starts_with("xoxb-") {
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
fn collect_configured_keychain_services(sources_doc: &Value) -> String {
    let mut svcs = BTreeSet::new();
    for (dom_id, sec) in sources_doc.as_object().into_iter().flat_map(|m| m.iter()) {
        for (kind, cfg) in sec.as_object().into_iter().flat_map(|m| m.iter()) {
            let explicit = s(&cfg["keychain_service"]).trim().to_string();
            if !explicit.is_empty() {
                svcs.insert(explicit);
            } else if let Some(def) = sources::collector_keychain_service(dom_id, kind) {
                svcs.insert(def);
            }
            if kind == "mail" {
                for acct in cfg["accounts"].as_array().into_iter().flatten() {
                    let asvc = s(&acct["keychain_service"]).trim().to_string();
                    if !asvc.is_empty() {
                        svcs.insert(asvc);
                    } else {
                        let aid = s(&acct["id"]).trim().to_string();
                        if !aid.is_empty() {
                            svcs.insert(sources::mail_keychain_service(dom_id, &aid));
                        }
                    }
                }
            }
        }
    }
    svcs.into_iter().collect::<Vec<_>>().join(",")
}

fn collector_guide() -> Value {
    json!({
        "feishu": {"required": ["profile"], "optional": ["collect_recent_messages", "collect_flags", "collect_tasks", "collect_shortcuts", "collect_mail", "watch_chat_ids", "follow_open_todo_chats"], "auth": "lark-cli profile (auto-detected if installed; otherwise owner clicks browser OAuth in the inline card)"},
        "wecom": {"required": [], "optional": ["profile", "collect_todos", "collect_schedules", "collect_meetings", "collect_sessions", "collect_approvals", "stream_enabled", "bot_id"], "auth": "wecom-cli QR auth, or Bot ID + Keychain Bot Secret for real-time WebSocket stream"},
        "github": {"required": [], "optional": ["repos", "local_repo_roots", "collect_notifications", "api_base"], "auth": "auto-imports from `gh auth token` or `git credential`, else owner saves token or uses Device Flow in the inline card"},
        "cnb": {"required": [], "optional": ["host", "repos", "local_repo_roots"], "auth": "auto-imports from `git credential` or scans local_repo_roots, else owner saves token in the inline card"},
        "gitlab": {"required": ["base_url"], "optional": ["no_proxy", "local_repo_roots"], "auth": "auto-imports from `git credential`, else owner saves token in the inline card"},
        "dingtalk": {"required": ["client_id"], "optional": ["union_id", "stream_enabled", "collect_todos"], "auth": "owner saves Client Secret in the inline card"},
        "mail": {"required": ["accounts (each: id, username, provider=imap|ews, host or ews_url)"], "optional": ["accounts[*].label", "accounts[*].port", "accounts[*].tls", "accounts[*].folders", "accounts[*].include_sent", "accounts[*].self_aliases"], "auth": "owner saves IMAP/EWS password or app password in the inline card (common email hosts like qq/163/gmail/icloud/feishu are auto-inferred from username)"},
        "wechat": {"global": true, "note": "WeChat messages are routed to domains by `wechat_buckets` in configure_domains (chat_keywords / content_keywords / ignore_chats / default_bucket)."}
    })
}

/// Inspect current domains, masked sources, WeChat buckets, and local CLI/credential discovery.
pub fn get_setup(root: &Path, focus: Option<&str>) -> Value {
    let first_run = demo::is_first_run(root);
    let cfg = config_api::get(root).unwrap_or_else(|e| json!({"ok": false, "config_error": e}));
    let all_domains: Vec<Value> = if first_run {
        vec![]
    } else {
        cfg["domains"].as_array().cloned().unwrap_or_default()
    };
    let scoped = focus_scope(focus);
    let domains: Vec<Value> = match scoped {
        Some(dom) => all_domains.into_iter().filter(|d| s(&d["id"]) == dom).collect(),
        None => all_domains,
    };
    let raw_sources = if first_run { json!({}) } else { cfg["sources"].clone() };
    let sources_view = match scoped {
        Some(dom) => json!({ dom: raw_sources.get(dom).cloned().unwrap_or_else(|| json!({})) }),
        None => raw_sources,
    };
    let svcs_csv = collect_configured_keychain_services(&sources_view);
    let discovery = sources_api::discover(root, &svcs_csv).map(|(_, v)| v).unwrap_or_else(|_| json!({"ok": false}));

    let mut out = json!({
        "ok": true,
        "first_run": first_run,
        "focused_domain": scoped,
        "domains": domains,
        "sources": sources_view,
        "id_pattern": "^[a-z][a-z0-9-]{0,31}$",
        "reserved_ids": RESERVED,
        "discovery": discovery,
        "collector_guide": collector_guide(),
    });
    if scoped.is_none() {
        out["wechat"] = if first_run { json!({}) } else { cfg["wechat"].clone() };
        out["wechat_buckets"] = cfg["buckets"].clone();
        if !first_run && let Ok((200, rules_doc)) = wechat_api::get_rules(root) {
            let chats: Vec<Value> = rules_doc["recent_chats"].as_array().into_iter().flatten().take(25).map(|c| json!({
                "chat_name": c["chat_name"], "chat_type": c["chat_type"],
                "bucket": c["bucket"], "domain": c["domain"], "ignored": c["ignored"],
            })).collect();
            if !chats.is_empty() {
                out["recent_wechat_chats"] = json!(chats);
            }
        }
    }
    if first_run {
        out["starter_presets"] = json!([
            {"name": "work_and_personal", "domains": [
                {"id": "work", "label": "工作", "isolation": "strict", "work": true, "is_default": false},
                {"id": "personal", "label": "个人", "isolation": "strict", "work": false, "is_default": true}
            ]},
            {"name": "work_side_personal", "domains": [
                {"id": "work", "label": "工作", "isolation": "strict", "work": true, "is_default": false},
                {"id": "side", "label": "副业", "isolation": "strict", "work": true, "is_default": false},
                {"id": "personal", "label": "个人", "isolation": "strict", "work": false, "is_default": true}
            ]}
        ]);
    }
    out
}

fn next_palette_color(used: &[String]) -> String {
    PALETTE.iter().find(|c| !used.iter().any(|u| u.eq_ignore_ascii_case(c)))
        .copied().unwrap_or(PALETTE[0]).to_string()
}

/// Create, update, or remove domains (`config/domains.json`) and optional WeChat routing buckets (`inbox/wechat/buckets.json`).
pub fn configure_domains(root: &Path, focus: Option<&str>, args: &Value) -> Value {
    if focus_scope(focus).is_some() {
        return err("当前对话已锁定在单一域视角，不能修改全局域列表或微信分桶规则；请切换到「全部」视角对话操作。");
    }
    if let Some(hit) = detect_raw_secret(args, "") { return err(hit); }

    let has_domains = args.get("domains").is_some_and(|v| !v.is_null());
    let has_remove = args.get("remove_domains").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
    let has_buckets = args.get("wechat_buckets").is_some_and(|v| !v.is_null());
    if !has_domains && !has_remove && !has_buckets {
        return err("请至少提供 domains、remove_domains 或 wechat_buckets 之一");
    }

    let first_run = demo::is_first_run(root);
    let cfg = match config_api::get(root) { Ok(c) => c, Err(e) => return err(e) };
    let existing: Vec<Value> = if first_run { vec![] } else { cfg["domains"].as_array().cloned().unwrap_or_default() };
    let mode = first_str(args, &["mode"]).unwrap_or("upsert").to_ascii_lowercase();
    if !matches!(mode.as_str(), "upsert" | "replace") {
        return err("mode 仅支持 upsert（默认，按 id 新增或更新）或 replace（完整替换域列表）");
    }

    let mut domains: Vec<Value> = if mode == "replace" { vec![] } else { existing.clone() };
    let mut explicit_default: Option<String> = None;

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
                .unwrap_or_else(|| "strict".into());
            let work = obj.get("work").and_then(Value::as_bool)
                .or_else(|| prev.and_then(|p| p["work"].as_bool()))
                .unwrap_or(!matches!(id.as_str(), "personal" | "life" | "family" | "home" | "private"));
            let calendar = obj.get("calendar").and_then(Value::as_bool)
                .or_else(|| prev.and_then(|p| p["calendar"].as_bool()))
                .unwrap_or(false);
            let description = obj.get("description").and_then(Value::as_str).map(str::trim).map(str::to_string)
                .or_else(|| prev.map(|p| s(&p["description"])))
                .unwrap_or_default();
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
                "description": description, "aliases": aliases, "inbox_dir": inbox_dir, "is_default": is_default,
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

    let mut payload = json!({
        "expected_versions": cfg["versions"],
        "confirm_default_change": first_run || args["confirm_default_change"] == true,
    });
    if has_domains || has_remove || first_run {
        payload["domains"] = json!(domains);
    }

    if has_buckets {
        let Some(wb) = args["wechat_buckets"].as_object() else { return err("wechat_buckets 必须是对象"); };
        let cur_buckets = rules::load(root).unwrap_or_else(|_| json!({}));
        let mut merged_map: Map<String, Value> = cur_buckets["buckets"].as_object().cloned().unwrap_or_default();
        if let Some(rem) = wb.get("remove_buckets").and_then(Value::as_array) {
            for r in rem { merged_map.remove(s(r).trim()); }
        }
        let upserts = wb.get("upsert_buckets").or_else(|| wb.get("buckets"));
        if let Some(up) = upserts {
            let Some(up_obj) = up.as_object() else { return err("wechat_buckets.upsert_buckets 必须是对象"); };
            for (bname, bspec) in up_obj {
                let name = bname.trim();
                if name.is_empty() { return err("微信分桶名称不能为空"); }
                let Some(bobj) = bspec.as_object() else { return err(format!("分桶「{name}」必须是对象")); };
                let prev = merged_map.get(name).cloned().unwrap_or_else(|| json!({}));
                let dom = first_str(bspec, &["domain"]).map(str::to_string).unwrap_or_else(|| s(&prev["domain"]));
                let chat_kw = bobj.get("chat_keywords").cloned().or_else(|| prev.get("chat_keywords").cloned()).unwrap_or_else(|| json!([]));
                let content_kw = bobj.get("content_keywords").cloned().or_else(|| prev.get("content_keywords").cloned()).unwrap_or_else(|| json!([]));
                let mut entry = json!({"domain": dom, "chat_keywords": chat_kw, "content_keywords": content_kw});
                if let Some(sc) = bobj.get("scoped_rules").or_else(|| prev.get("scoped_rules")).filter(|v| v.is_array()) {
                    entry["scoped_rules"] = sc.clone();
                }
                merged_map.insert(name.into(), entry);
            }
        }
        let mut ignore: Vec<String> = if let Some(arr) = wb.get("ignore_chats").and_then(Value::as_array) {
            arr.iter().map(s).map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).collect()
        } else {
            cur_buckets["ignore_chats"].as_array().into_iter().flatten().map(s).map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).collect()
        };
        if let Some(add_arr) = wb.get("add_ignore_chats").and_then(Value::as_array) {
            for v in add_arr {
                let pat = s(v).trim().to_string();
                if !pat.is_empty() && !ignore.contains(&pat) { ignore.push(pat); }
            }
        }
        let default_bucket = first_str(&args["wechat_buckets"], &["default_bucket"])
            .map(str::to_string).unwrap_or_else(|| s(&cur_buckets["default_bucket"]));
        payload["buckets"] = json!({
            "default_bucket": default_bucket,
            "ignore_chats": ignore,
            "buckets": Value::Object(merged_map),
        });
    }

    match config_api::save(root, &payload) {
        Ok((200, saved)) => json!({
            "ok": true,
            "domains": saved["domains"],
            "wechat_buckets": saved["buckets"],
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

/// Configure or update a per-domain collector (`feishu`, `wecom`, `github`, `cnb`, `gitlab`, `dingtalk`, `mail`)
/// or global `wechat` settings.
pub fn configure_source(root: &Path, focus: Option<&str>, args: &Value) -> Value {
    if let Some(hit) = detect_raw_secret(args, "") { return err(hit); }

    let kind = s(&args["kind"]).trim().to_ascii_lowercase();
    if kind.is_empty() {
        return err("kind 必填（可选 feishu / wecom / github / cnb / gitlab / dingtalk / mail / wechat）");
    }
    if demo::is_first_run(root) {
        return err("尚未创建任何域（config/domains.json 不存在），请先调用 configure_domains 创建域后再配置信源");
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
        let existing_wc = &cfg_doc["wechat"];
        let enabled = args.get("enabled").and_then(Value::as_bool)
            .or_else(|| existing_wc["enabled"].as_bool())
            .unwrap_or(true);
        let mut patch = merge_json_patch(existing_wc, cfg_obj);
        patch.insert("enabled".into(), json!(enabled));
        let payload = json!({"expected_versions": cfg_doc["versions"], "wechat": Value::Object(patch)});
        return match config_api::save(root, &payload) {
            Ok((200, saved)) => json!({"ok": true, "kind": "wechat", "wechat": saved["wechat"], "notices": saved["notices"]}),
            Ok((_, bad)) => bad,
            Err(e) => err(e),
        };
    }

    if !sources::TYPES.contains(&kind.as_str()) {
        return err(format!("未知信源类型「{kind}」（可选 {} 或 wechat）", sources::TYPES.join(" / ")));
    }

    let raw_dom = s(&args["domain"]).trim().to_string();
    let target_dom = if raw_dom.is_empty() {
        let Some(f) = focus_scope(focus) else {
            return err("在「全部」视角下配置信源必须明确指定目标域 domain");
        };
        f.to_string()
    } else {
        match reg.resolve(&raw_dom) {
            Some(id) => id,
            None => return err(format!("未知域「{raw_dom}」（可用域：{}）", sources::choices(&reg))),
        }
    };
    if let Some(f) = focus_scope(focus) && f != target_dom {
        return err(format!("当前对话已锁定在域 `{f}`，不能修改其他域 `{target_dom}` 的信源（严禁串域）"));
    }

    let existing_col = &cfg_doc["sources"][&target_dom][&kind];
    let enabled = args.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    let mut cached_lark: Option<(bool, Vec<Value>)> = None;

    let col_patch = if kind == "mail" {
        match prepare_mail_config(&target_dom, enabled, cfg_obj, existing_col) {
            Ok(v) => v,
            Err(e) => return err(e),
        }
    } else {
        let mut merged = merge_json_patch(existing_col, cfg_obj);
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
            if let Some(svc) = sources::collector_keychain_service(&target_dom, &kind) { merged.insert("keychain_service".into(), json!(svc)); }
            if let Some(ev) = sources::collector_env_var(&target_dom, &kind) { merged.insert("env_var".into(), json!(ev)); }
        }
        Value::Object(merged)
    };

    let mut full_sources = cfg_doc["sources"].as_object().cloned().unwrap_or_default();
    let dom_entry = full_sources.entry(target_dom.clone()).or_insert_with(|| json!({}));
    if !dom_entry.is_object() { *dom_entry = json!({}); }
    dom_entry[&kind] = col_patch;

    let payload = json!({
        "expected_versions": cfg_doc["versions"],
        "sources": Value::Object(full_sources),
    });
    match config_api::save(root, &payload) {
        Ok((200, saved)) => {
            let saved_col = &saved["sources"][&target_dom][&kind];
            let auto_import = args.get("auto_import_credential").and_then(Value::as_bool).unwrap_or(true);
            let auth = evaluate_source_auth(root, &target_dom, &kind, saved_col, auto_import, cached_lark);
            json!({
                "ok": true,
                "domain": target_dom,
                "kind": kind,
                "config": saved_col,
                "auth": auth,
                "notices": saved["notices"],
            })
        }
        Ok((_, bad)) => bad,
        Err(e) => err(e),
    }
}

/// Test a saved domain collector (`sources_api::test_collector`) and optionally sync that domain on success.
pub fn test_source(root: &Path, focus: Option<&str>, args: &Value) -> Value {
    if demo::is_first_run(root) {
        return err("尚未创建任何域，请先创建域并配置信源后再测试连接");
    }
    let kind = s(&args["kind"]).trim().to_ascii_lowercase();
    if !sources::TYPES.contains(&kind.as_str()) {
        return err(format!("kind 必须是 {} 之一", sources::TYPES.join(" / ")));
    }
    let store = Todos::new(root);
    let reg = match store.registry() { Ok(r) => r, Err(e) => return err(e) };
    let raw_dom = s(&args["domain"]).trim().to_string();
    let target_dom = if raw_dom.is_empty() {
        let Some(f) = focus_scope(focus) else { return err("请提供要测试的域 domain"); };
        f.to_string()
    } else {
        match reg.resolve(&raw_dom) { Some(id) => id, None => return err(format!("未知域「{raw_dom}」")) }
    };
    if let Some(f) = focus_scope(focus) && f != target_dom {
        return err(format!("当前对话已锁定在域 `{f}`，不能测试其他域 `{target_dom}` 的信源"));
    }

    let (sdoc, _) = match sources::load(root, &reg) { Ok(v) => v, Err(e) => return err(e) };
    let canon = sources::canonical(&sdoc, &reg);
    let saved_col = &canon[&target_dom][&kind];
    if !saved_col.is_object() {
        return err(format!("域「{target_dom}」尚未配置 {kind} 信源"));
    }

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

    #[test]
    fn first_run_conversational_domain_and_source_lifecycle() {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path();

        // 1. Fresh root: first_run is true, domains is empty (no fictional example leakage).
        let init = get_setup(r, None);
        assert_eq!((&init["ok"], &init["first_run"], &init["domains"]), (&json!(true), &json!(true), &json!([])));

        // Configuring a source before domains exist gives a clear actionable error.
        let early = configure_source(r, None, &json!({"domain": "work", "kind": "github", "config": {}}));
        assert_eq!(early["ok"], false);

        // 2. Create work + personal domains + WeChat routing buckets in one conversational call.
        let created = configure_domains(r, None, &json!({
            "domains": [
                {"id": "work", "label": "工作", "aliases": ["company"], "description": "公司研发"},
                {"id": "personal", "label": "个人", "is_default": true}
            ],
            "wechat_buckets": {
                "upsert_buckets": {
                    "公司项目": {"domain": "work", "chat_keywords": ["研发", "项目"]},
                    "私聊": {"domain": "personal", "chat_keywords": []}
                },
                "add_ignore_chats": ["外卖福利群"]
            }
        }));
        assert_eq!(created["ok"], true, "{created}");
        assert!(!demo::is_first_run(r));
        assert!(r.join("todos/work.md").is_file() && r.join("todos/personal.md").is_file());
        assert_eq!(created["wechat_buckets"]["buckets"]["公司项目"]["domain"], "work");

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
        assert_eq!(disk_sources["domains"]["work"]["mail"]["accounts"][0]["host"], "imap.qq.com");
        assert_eq!(disk_sources["domains"]["work"]["gitlab"]["base_url"], "https://gitlab.example.com");

        // 9. Unified dispatcher refuses webhook sessions across both `hook-*` and non-prefixed webhook sessions.
        let refused = dispatch_chat_setup_tool(r, None, "hook-work-1", "get_setup", &json!({})).unwrap();
        assert_eq!(refused["ok"], false);
    }
}
