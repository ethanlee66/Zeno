//! Interactive collector helpers: local CLI discovery, Keychain token storage, connection tests,
//! and Feishu chat listing. Never returns raw secrets in any response.
use crate::{
    http::{Http, error},
    brain::fast,
    runtime,
    sync::{dingtalk, feishu, git, mail, slack, wecom, wecom_ws},
    util::{self, Result, s},
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{BufRead, BufReader},
    path::Path,
    process::Stdio,
    sync::{Arc, LazyLock, Mutex, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant},
};

const BUILTIN_GITHUB_CLIENT_ID: Option<&str> = match option_env!("ZENO_GITHUB_CLIENT_ID") { Some(v) => Some(v), None => crate::legacy::BUILD_GITHUB_CLIENT_ID };

#[derive(Clone, Debug)]
struct CliInitSession {
    status: String,
    profile: String,
    verification_url: String,
    error: String,
    created_at: Instant,
}
static CLI_INIT_SESSIONS: LazyLock<Mutex<HashMap<String, CliInitSession>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn trim_or(v: &Value, default: &str) -> String {
    let t = s(v);
    let t = t.trim();
    if t.is_empty() { default.into() } else { t.into() }
}
fn parse_json_either(a: &str, b: &str) -> Option<Value> {
    serde_json::from_str(a.trim()).or_else(|_| serde_json::from_str(b.trim())).ok()
}
fn push_unique(list: &mut Vec<String>, item: String, cap: usize) {
    if !list.contains(&item) && list.len() < cap { list.push(item); }
}

fn extract_first_url(text: &str) -> Option<String> {
    let mut clean = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for nc in chars.by_ref() { if nc.is_ascii_alphabetic() { break; } }
            continue;
        }
        clean.push(c);
    }
    let rest = &clean[clean.find("https://")?..];
    let end = rest.find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ')' | ']' | '>' | ',')).unwrap_or(rest.len());
    let cand = rest[..end].trim_end_matches('.');
    (cand.len() > "https://".len()).then(|| cand.into())
}

fn lark_cmd(profile: &str, args: &[&str]) -> Vec<String> {
    let mut cmd = runtime::strings(&["lark-cli"]);
    cmd.extend(feishu::profile_args(profile));
    cmd.extend(args.iter().map(|a| (*a).into()));
    cmd
}

fn lark_auth_status(root: &Path, profile: &str) -> (bool, String, String) {
    let out = runtime::run(root, &lark_cmd(profile, &["auth", "status", "--json"]), 4.0, None, None);
    let Ok(doc) = serde_json::from_str::<Value>(out.stdout.trim()) else { return (false, String::new(), String::new()); };
    let user = &doc["identities"]["user"];
    let st = s(&user["tokenStatus"]);
    (user["available"] == true && !matches!(st.as_str(), "expired" | "missing" | "invalid"), s(&user["userName"]), st)
}

fn lark_profiles(root: &Path, installed: bool) -> Vec<Value> {
    let Ok(Some(doc)) = util::read_json_opt(&util::home_dir().join(".lark-cli/config.json")) else { return vec![]; };
    let (mut out, mut seen) = (vec![], HashSet::new());
    for app in doc["apps"].as_array().into_iter().flatten() {
        let name = trim_or(&app["name"], "default");
        if seen.insert(name.clone()) {
            let (authenticated, user_name, token_status) = if installed { lark_auth_status(root, &name) } else { (false, String::new(), String::new()) };
            out.push(json!({"name": name, "brand": s(&app["brand"]), "authenticated": authenticated, "user_name": user_name, "token_status": token_status}));
        }
    }
    out
}

/// Whether the `lark-cli` app of this profile is on Lark, the overseas edition of Feishu.
pub(crate) fn is_lark(profile: &str) -> bool {
    let doc = util::read_json(&util::home_dir().join(".lark-cli/config.json"));
    let apps = doc["apps"].as_array().map_or(&[][..], Vec::as_slice);
    let named = |app: &&Value| trim_or(&app["name"], "default") == if profile.trim().is_empty() { "default" } else { profile.trim() };
    apps.iter().find(named).or_else(|| apps.first().filter(|_| apps.len() == 1)).is_some_and(|app| s(&app["brand"]).eq_ignore_ascii_case("lark"))
}

fn git_credential_fill(root: &Path, raw_host: &str) -> Option<String> {
    let t = raw_host.trim();
    if t.is_empty() { return None; }
    let full = if t.contains("://") { t.into() } else { format!("https://{t}") };
    let url = reqwest::Url::parse(&full).ok()?;
    let host_port = &url[url::Position::BeforeHost..url::Position::AfterPort];
    if host_port.is_empty() { return None; }
    let input = format!("protocol={}\nhost={host_port}\n\n", url.scheme());
    let out = runtime::run(
        root, &runtime::strings(&["git", "-c", "credential.interactive=never", "-c", "core.askPass=", "credential", "fill"]),
        4.0, None, Some(&input),
    );
    (out.code == 0).then(|| out.stdout.lines().find_map(|l| l.strip_prefix("password=").map(str::trim).filter(|v| !v.is_empty()).map(str::to_string)))?
}

fn parse_git_remote(raw_url: &str) -> Option<(String, String)> {
    let t = raw_url.trim();
    let (host, raw_path) = if let Some(rest) = t.strip_prefix("git@") {
        let (h, p) = rest.split_once(':')?;
        (format!("https://{h}"), p.to_string())
    } else {
        let url = reqwest::Url::parse(t).ok()?;
        (url.origin().ascii_serialization(), url.path().to_string())
    };
    let repo = raw_path.trim_matches('/').trim_end_matches(".git").to_string();
    (!host.is_empty() && !repo.is_empty()).then_some((host, repo))
}

fn discover_git_remotes(root: &Path) -> Value {
    let mut scan_roots = vec![];
    let sdoc = util::read_json(&root.join("config/sources.json"));
    for e in crate::sources::raw_entries(&sdoc) {
        for r in git::roots(&e.config) { push_unique(&mut scan_roots, r, usize::MAX); }
    }
    if let Ok(by_domain) = crate::projects::list_all_by_domain(root) {
        for item in by_domain.values().flatten() {
            let p = item.path.trim();
            if !p.is_empty() { push_unique(&mut scan_roots, p.into(), usize::MAX); }
        }
    }
    let (mut gitlab_hosts, mut cnb_repos, mut github_repos, mut visited) = (vec![], vec![], vec![], HashSet::new());
    for raw in scan_roots {
        let base = Path::new(&raw);
        let dirs = if base.join(".git").exists() { vec![base.to_path_buf()] } else {
            fs::read_dir(base).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.join(".git").exists()).take(40).collect()
        };
        for repo_dir in dirs {
            if !visited.insert(repo_dir.clone()) { continue; }
            let Ok(text) = fs::read_to_string(repo_dir.join(".git/config")) else { continue };
            for line in text.lines().map(str::trim) {
                let Some(url) = line.strip_prefix("url =").or_else(|| line.strip_prefix("url=")) else { continue };
                let Some((host, repo)) = parse_git_remote(url) else { continue };
                let low = host.to_lowercase();
                if low.contains("github.com") { push_unique(&mut github_repos, repo, 30); }
                else if low.contains("cnb.cool") { push_unique(&mut cnb_repos, repo, 30); }
                else { push_unique(&mut gitlab_hosts, host, 10); }
            }
        }
    }
    json!({"gitlab_hosts": gitlab_hosts, "cnb_repos": cnb_repos, "github_repos": github_repos})
}

fn has_keychain_entry(root: &Path, service: &str) -> bool {
    crate::platform::credential_store_supported() && fast::is_valid_keychain_service(service) && util::keychain_get(root, service).is_ok()
}

pub fn probe_lark_cli(root: &Path) -> (bool, Vec<Value>) {
    let installed = runtime::run(root, &runtime::strings(&["lark-cli", "--version"]), 3.0, None, None).code == 0;
    let profiles = lark_profiles(root, installed);
    (installed, profiles)
}

pub fn probe_wecom_cli(root: &Path) -> (bool, Vec<Value>) {
    let installed = runtime::run(root, &runtime::strings(&["wecom-cli", "--version"]), 3.0, None, None).code == 0;
    let profiles = wecom::discover_profiles(root, installed);
    (installed, profiles)
}

pub fn discover(root: &Path, services_csv: &str) -> Result<Http> {
    let keychain_supported = crate::platform::credential_store_supported();
    let (lark, wecom_res, gh, git_creds, git_remotes, keychain) = std::thread::scope(|scope| {
        let t_lark = scope.spawn(|| probe_lark_cli(root));
        let t_wecom = scope.spawn(|| probe_wecom_cli(root));
        let t_gh = scope.spawn(|| runtime::run(root, &runtime::strings(&["gh", "auth", "status"]), 3.0, None, None));
        let t_cnb = scope.spawn(|| git_credential_fill(root, "https://cnb.cool").is_some());
        let t_gh_cred = scope.spawn(|| git_credential_fill(root, "https://github.com").is_some());
        let t_remotes = scope.spawn(|| discover_git_remotes(root));
        let mut kc = json!({});
        if keychain_supported {
            for svc in services_csv.split(',').map(str::trim).filter(|s| fast::is_valid_keychain_service(s)) {
                kc[svc] = json!(has_keychain_entry(root, svc));
            }
        }
        (
            t_lark.join().unwrap_or_else(|_| (false, vec![])),
            t_wecom.join().unwrap_or_else(|_| (false, vec![])),
            t_gh.join().unwrap_or(runtime::Output { code: 127, stdout: String::new(), stderr: String::new() }),
            (t_cnb.join().unwrap_or(false), t_gh_cred.join().unwrap_or(false)),
            t_remotes.join().unwrap_or_else(|_| json!([])),
            kc,
        )
    });
    Ok((200, json!({
        "ok": true, "macos": cfg!(target_os = "macos"), "keychain_supported": keychain_supported,
        "lark_cli": {"installed": lark.0, "profiles": lark.1},
        "wecom_cli": {"installed": wecom_res.0, "profiles": wecom_res.1},
        "gh": {"installed": gh.code != 127, "authenticated": gh.code == 0},
        "github_device_flow_ready": default_github_client_id().is_some(),
        "git_credentials": {"cnb": git_creds.0, "github": git_creds.1},
        "git_remotes": git_remotes,
        "keychain": keychain,
    })))
}

pub fn keychain_status(root: &Path, service: &str) -> Result<Http> {
    let svc = service.trim();
    if !fast::is_valid_keychain_service(svc) {
        return Ok(error(400, "keychain_service 格式无效（仅允许字母、数字、.、_、-，最多 64 位）"));
    }
    Ok((200, json!({"ok": true, "keychain_service": svc, "configured": has_keychain_entry(root, svc)})))
}

pub fn save_keychain(root: &Path, body: &Value) -> Result<Http> {
    let service = s(&body["keychain_service"]).trim().to_string();
    match fast::save_keychain_key(root, &service, &s(&body["token"]), body["clear"] == true) {
        Ok(()) => Ok((200, json!({"ok": true, "keychain_service": service, "configured": has_keychain_entry(root, &service)}))),
        Err(err) => Ok(error(400, err)),
    }
}

pub fn feishu_chats(root: &Path, body: &Value) -> Result<Http> {
    let profile = s(&body["profile"]).trim().to_string();
    if profile.is_empty() { return Ok(error(400, "请先填写或选择 lark-cli profile")); }
    let args = runtime::strings(&["im", "+chat-list", "--sort", "active_time", "--page-size", "50", "--json"]);
    match feishu::call(root, &profile, &args, 20) {
        Ok(data) => {
            let chats: Vec<Value> = data["items"].as_array().or_else(|| data["chats"].as_array())
                .into_iter().flatten().filter_map(|item| {
                    let id = s(&item["chat_id"]).trim().to_string();
                    (!id.is_empty()).then(|| json!({"chat_id": id, "name": trim_or(&item["name"], &id), "chat_type": s(&item["chat_mode"]).trim()}))
                }).collect();
            Ok((200, json!({"ok": true, "chats": chats})))
        }
        Err(err) => Ok(error(400, format!("拉取飞书群列表失败：{err}"))),
    }
}

fn cnb_api_base(cfg: &Value, host: &str) -> String {
    let a = s(&cfg["api_base"]).trim().trim_end_matches('/').to_string();
    if !a.is_empty() { a }
    else if let Some(rest) = host.trim_end_matches('/').strip_prefix("https://") { format!("https://api.{rest}") }
    else { "https://api.cnb.cool".into() }
}

/// Shared `/user` probe for GitHub, GitLab, and CNB. Returns `(ok, status, username, err)`.
fn probe_git_user(root: &Path, cfg: &Value, kind: &str, host: &str, tok: &str) -> Result<(bool, u16, String, String)> {
    let client = git::Http::new(root, cfg)?;
    let (url, headers, field) = match kind {
        "github" => (format!("{}/user", git::github_api_base(cfg)), git::github_headers(tok).to_vec(), "login"),
        "gitlab" => (format!("{}/api/v4/user", host.trim_end_matches('/')), vec![("PRIVATE-TOKEN", tok.to_string())], "username"),
        "cnb" => (format!("{}/user", cnb_api_base(cfg, host)), vec![("Authorization", format!("Bearer {tok}"))], "username"),
        _ => return Ok((false, 0, String::new(), format!("unsupported kind: {kind}"))),
    };
    let (status, user, err) = client.get(&url, &headers, 1);
    let ok = status == 200 && user.is_object();
    Ok((ok, status, if ok { s(&user[field]) } else { String::new() }, err))
}

fn ok_connected(label: &str, user: &str) -> Http {
    let msg = if user.is_empty() { format!("{label} 连接成功") } else { format!("{label} 连接成功（@{user}）") };
    (200, json!({"ok": true, "message": msg}))
}

/// `{connection_id, account_id?}` → the test body for that stored connection (`Err` = a 400 message).
fn stored_connection_test(root: &Path, body: &Value) -> Result<std::result::Result<Value, String>> {
    let id = s(&body["connection_id"]).trim().to_string();
    let reg = crate::todos::Todos::new(root).registry()?;
    let (_, conns) = crate::sources::load_connections(root, &reg)?;
    let Some(c) = conns.into_iter().find(|c| c.id == id) else { return Ok(Err(format!("没有已保存的连接「{id}」（新连接请先保存）"))) };
    if c.kind != "mail" { return Ok(Ok(json!({"type": c.kind, "config": c.config, "primary": c.primary}))); }
    let mut account = s(&body["account_id"]).trim().to_string();
    if account.is_empty() {
        account = c.config["accounts"].as_array().and_then(|a| a.iter().find(|x| x["enabled"] != false).or_else(|| a.first())).map(|x| s(&x["id"])).unwrap_or_default();
    }
    if account.is_empty() { return Ok(Err(format!("连接「{id}」下没有可测试的邮箱账号"))); }
    Ok(Ok(json!({"type": "mail", "domain": c.workspace, "account_id": account})))
}

pub fn test_collector(root: &Path, body: &Value) -> Result<Http> {
    if body["connection_id"].as_str().is_some_and(|id| !id.trim().is_empty()) {
        return match stored_connection_test(root, body)? {
            Ok(test) => test_collector(root, &test),
            Err(msg) => Ok(error(400, msg)),
        };
    }
    let kind = s(&body["type"]).trim().to_string();
    // Mail tests one account: `account` / `account_id` (+ `domain`).
    if kind == "mail" { return test_mail(root, body); }
    let cfg = &body["config"];
    if !cfg.is_object() { return Ok(error(400, "config 必须是对象")); }
    // `primary: false` (an extra connection, stored or draft): only its own stored credential counts, never this
    // machine's gh login / Git credential helper.
    let machine_identity = body["primary"] != false;
    match kind.as_str() {
        "feishu" => {
            let profile = s(&cfg["profile"]).trim().to_string();
            if profile.is_empty() { return Ok(error(400, "请先填写 lark-cli profile")); }
            match feishu::call(root, &profile, &runtime::strings(&["im", "+chat-list", "--page-size", "1", "--json"]), 15) {
                Ok(_) => Ok((200, json!({"ok": true, "message": format!("飞书连接成功（profile: {profile}）")}))),
                Err(err) => Ok(error(400, format!("飞书连接失败：{err}"))),
            }
        }
        "wecom" => {
            let profile = wecom::profile_name(cfg);
            let stream_on = cfg["stream_enabled"] == true;
            let info = wecom::auth_status(root, cfg);
            let mut parts: Vec<String> = vec![];
            if info.installed {
                if info.authenticated {
                    let bot_note = if info.bot_id.is_empty() { String::new() } else { format!("，bot: {}", info.bot_id) };
                    parts.push(format!("wecom-cli 已授权（profile: {profile}{bot_note}）"));
                } else if !stream_on {
                    return Ok(error(400, format!("wecom-cli 尚未完成授权（profile: {profile}，状态: {}），请点击上方「扫码授权」或在终端运行 `wecom-cli auth init`", info.status)));
                } else {
                    parts.push(format!("wecom-cli 未授权（profile: {profile}）"));
                }
            } else if !stream_on {
                return Ok(error(400, "未检测到 wecom-cli，请先运行 `npm install -g @wecom/cli` 后再测试"));
            }
            if stream_on {
                let bot_id = s(&cfg["bot_id"]).trim().to_string();
                if bot_id.is_empty() { return Ok(error(400, "已启用智能机器人长连接，请先填写 Bot ID")); }
                let Some(secret) = git::token(root, cfg) else {
                    return Ok(error(400, "已启用智能机器人长连接，但未检测到 Bot Secret（请先存入钥匙串或配置环境变量）"));
                };
                match wecom_ws::probe(cfg, &bot_id, &secret) {
                    Ok(_) => parts.push("智能机器人 WebSocket 长连接鉴权通过".into()),
                    Err((err, _)) => return Ok(error(400, format!("智能机器人长连接校验失败：{err}"))),
                }
            }
            Ok((200, json!({"ok": true, "message": format!("企业微信连接成功（{}）", parts.join("；"))})))
        }
        "gitlab" => {
            let base = s(&cfg["base_url"]).trim().trim_end_matches('/').to_string();
            if base.is_empty() { return Ok(error(400, "请先填写 GitLab 地址")); }
            let Some(tok) = git::token(root, cfg) else { return Ok(error(400, "未检测到 GitLab Token（请先存入钥匙串或配置环境变量）")); };
            let (ok, status, user, err) = probe_git_user(root, cfg, "gitlab", &base, &tok)?;
            if ok { return Ok(ok_connected("GitLab", &user)); }
            let hint = if status == 0 && cfg["no_proxy"] != true { "（如为公司内网 GitLab，请展开「高级设置」勾选「绕过代理」后重试）" } else { "" };
            Ok(error(400, format!("GitLab 连接失败：{err}{hint}")))
        }
        "cnb" => {
            let host = trim_or(&cfg["host"], "https://cnb.cool").trim_end_matches('/').to_string();
            if let Some(tok) = git::token(root, cfg) {
                let (ok, _, user, err) = probe_git_user(root, cfg, "cnb", &host, &tok)?;
                return Ok(if ok { ok_connected("CNB", &user) } else { error(400, format!("CNB 连接失败：{err}")) });
            }
            let n = git::scan(root, &git::roots(cfg), 72).len();
            if n > 0 { Ok((200, json!({"ok": true, "message": format!("未配置 CNB Token，已扫描到 {n} 个本地活跃仓库")}))) }
            else { Ok(error(400, "未检测到 CNB Token（请存入钥匙串、配置环境变量或指定本地仓库）")) }
        }
        "github" => {
            let Some(tok) = git::github_token(root, cfg, machine_identity) else {
                if !machine_identity {
                    return Ok(error(400, "该连接尚未配置凭据：额外连接不会使用本机的 gh 登录，请为它单独授权（Device Flow）或写入 Token"));
                }
                return Ok(error(400, "未检测到 GitHub Token（可点击一键导入 gh 凭据、Device Flow 授权或写入钥匙串）"));
            };
            let (ok, _, user, err) = probe_git_user(root, cfg, "github", "", &tok)?;
            Ok(if ok { ok_connected("GitHub", &user) } else { error(400, format!("GitHub 连接失败：{err}")) })
        }
        "dingtalk" => {
            let client_id = s(&cfg["client_id"]).trim().to_string();
            if client_id.is_empty() { return Ok(error(400, "请先填写钉钉 Client ID (AppKey)")); }
            let Some(secret) = git::token(root, cfg) else { return Ok(error(400, "未检测到钉钉 Client Secret（请存入系统凭据库或配置环境变量）")); };
            if let Err(err) = dingtalk::fetch_access_token(root, cfg, &client_id, &secret) { return Ok(error(400, format!("钉钉认证失败：{err}"))); }
            let msg = if cfg.get("stream_enabled").and_then(Value::as_bool).unwrap_or(true) {
                match dingtalk::probe_stream_gateway(root, cfg, &client_id, &secret) {
                    Ok(_) => "钉钉连接成功（Token 与 Stream 网关校验通过）".into(),
                    Err(err) => format!("钉钉 Token 校验通过，但 Stream 网关未就绪：{err}"),
                }
            } else { "钉钉 Token 校验成功".into() };
            Ok((200, json!({"ok": true, "message": msg})))
        }
        "slack" => {
            let Some(tok) = git::token(root, cfg) else { return Ok(error(400, "未检测到 Slack User OAuth Token（请存入系统凭据库或配置环境变量）")); };
            if slack::wrong_token_kind(&tok) { return Ok(error(400, SLACK_WRONG_TOKEN)); }
            Ok(slack_result(slack::identify(&slack::api::Client::new(root, cfg, &tok)?)))
        }
        _ => Ok(error(400, format!("不支持的数据源类型: {kind}"))),
    }
}

const SLACK_WRONG_TOKEN: &str = "这不是用户 Token：请在 Slack 应用的「OAuth & Permissions」页复制 User OAuth Token（以 xoxp- 开头），不要用 Bot Token（xoxb-）";

fn slack_result(check: std::result::Result<slack::Identity, slack::CheckError>) -> Http {
    use slack::CheckError as E;
    let id = match check {
        Ok(id) => id,
        Err(E::Auth(e)) if e == slack::BOT_TOKEN_ERROR => return error(400, SLACK_WRONG_TOKEN),
        Err(E::Auth(e)) => return error(400, format!("Slack 认证失败：{e}（请检查 Token，或重新安装 Slack 应用后复制新的 User OAuth Token）")),
        Err(E::Limited(secs)) => return error(400, format!("Slack 请求过于频繁，请 {secs} 秒后重试")),
        Err(E::Network(e)) => return error(400, format!("无法连接 Slack：{e}")),
        Err(E::Other(e)) => return error(400, format!("Slack 连接失败：{e}")),
    };
    let required = id.missing_required();
    if !required.is_empty() {
        return error(400, format!("Slack Token 缺少权限：{}。请在 Slack 应用的「OAuth & Permissions」里补上这些 User Token Scopes，重新安装应用后再测试", required.join("、")));
    }
    let note = if id.missing.is_empty() { String::new() } else { format!("；缺少 {}，频道里 @你的消息会晚一些才被发现", slack::SEARCH_SCOPE) };
    (200, json!({"ok": true, "message": format!("Slack 连接成功（{} · @{}{note}）", id.team, id.user)}))
}

/// Minimum gap between two connection tests of the same mailbox (server + login), so repeated clicks with a wrong
/// password cannot trip the provider's lockout.
const MAIL_TEST_INTERVAL: Duration = Duration::from_secs(10);
static MAIL_TESTS: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Records a test attempt for `key` unless one ran within `MAIL_TEST_INTERVAL`; `Err(seconds to wait)` otherwise.
fn mail_rate_check(map: &mut HashMap<String, Instant>, key: &str, now: Instant) -> std::result::Result<(), u64> {
    map.retain(|_, t| now.saturating_duration_since(*t) < MAIL_TEST_INTERVAL);
    if let Some(t) = map.get(key) {
        let left = MAIL_TEST_INTERVAL.saturating_sub(now.saturating_duration_since(*t));
        return Err(left.as_secs().max(1));
    }
    map.insert(key.to_string(), now);
    Ok(())
}

/// Rate-limit key: the mailbox itself (provider + endpoint + login), independent of the account id or domain.
fn mail_rate_key(acct: &Value) -> String {
    let endpoint = Some(s(&acct["ews_url"])).filter(|u| !u.trim().is_empty()).unwrap_or_else(|| s(&acct["host"]));
    format!("{}|{}|{}", trim_or(&acct["provider"], "imap"), endpoint.trim(), s(&acct["username"]).trim()).to_lowercase()
}

/// Resolves the account to test: `account` (a draft object, optionally with `domain` for the default Keychain
/// service), or `domain` + `account_id` (a saved account from `sources.json`).
fn mail_test_account(root: &Path, body: &Value) -> std::result::Result<Value, String> {
    let domain_raw = s(&body["domain"]).trim().to_string();
    let account_id = s(&body["account_id"]).trim().to_string();
    let mut acct = if body["account"].is_object() { body["account"].clone() }
    else if !account_id.is_empty() {
        if domain_raw.is_empty() { return Err("按账号 ID 测试时需要提供 domain".into()); }
        let reg = crate::todos::Todos::new(root).registry()?;
        let dom = reg.resolve(&domain_raw).ok_or_else(|| format!("未知域「{domain_raw}」"))?;
        let (_, conns) = crate::sources::load_connections(root, &reg)?;
        let section = conns.into_iter().find(|c| c.workspace == dom && c.kind == "mail").map(|c| c.config).unwrap_or_default();
        section["accounts"].as_array().into_iter().flatten().find(|a| s(&a["id"]) == account_id).cloned()
            .ok_or_else(|| format!("域「{dom}」中没有已保存的邮箱账号「{account_id}」（新账号请先保存，或直接提交 account 对象）"))?
    }
    else { return Err("请提供 account 对象或 domain + account_id".into()) };
    if !acct.is_object() { return Err("account 必须是对象".into()); }
    // Only stored secrets (Keychain / environment) are used; a password in the request body is ignored.
    let mut wrap = json!({"accounts": [acct]});
    crate::sources::strip_mail_secrets(&mut wrap);
    acct = wrap["accounts"][0].take();
    if acct["id"].is_null() || s(&acct["id"]).trim().is_empty() { acct["id"] = json!("test"); }
    if s(&acct["keychain_service"]).trim().is_empty() && s(&acct["env_var"]).trim().is_empty() && !domain_raw.is_empty() {
        acct["keychain_service"] = json!(crate::sources::mail_keychain_service(&domain_raw, &s(&acct["id"])));
    }
    // Testing a disabled account is allowed; validate it as if it were enabled.
    acct["enabled"] = json!(true);
    Ok(acct)
}

/// Maps a provider error to `(code, friendly Chinese message)`. The raw error never contains the secret.
fn mail_error(acct: &Value, raw: &str) -> (&'static str, String) {
    let ews = s(&acct["provider"]).trim().eq_ignore_ascii_case("ews");
    let low = raw.to_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|n| low.contains(n));
    if ews && low.contains("did not return an ntlm challenge") {
        return ("ntlm_unavailable", "服务器未提供 NTLM 认证；若服务器只开放 Basic，可在「认证方式」改为 basic（仅限 https）".into());
    }
    if has(&["authentication failed", "login no", "authenticate no"]) {
        if has(&["web browser", "weblogin", "application-specific", "app password", "app-specific", "consent", "not enabled", "disabled", "unsafe", "授权码", "please log in via", "not allowed"]) {
            return ("access_disabled", "邮箱拒绝了本次登录：需先在网页邮箱设置中开启 IMAP 服务，并使用应用专用密码 / 授权码登录".into());
        }
        if ews {
            let basic = s(&acct["auth"]).trim().eq_ignore_ascii_case("basic");
            return ("auth_failed", if basic { "认证失败：账号或密码错误，或服务器只允许 NTLM（可把认证方式改为 ntlm）".into() }
                else { "认证失败：域账号或密码错误（登录账号可填 you@example.com 或 DOMAIN\\user）".into() });
        }
        return ("auth_failed", "认证失败：密码/授权码错误，或该邮箱未开启 IMAP；企业 Exchange 可改用 EWS".into());
    }
    if has(&["authenticated but not connected"]) {
        return ("access_disabled", "已登录但邮箱未开放 IMAP 访问（常见于 Microsoft 365 / Outlook）；请联系管理员开启或改用 EWS".into());
    }
    if has(&["logindisabled"]) { return ("tls_error", "服务器在未加密连接上禁用了登录，请把加密方式改为 implicit（993）或 starttls".into()); }
    if has(&["does not offer starttls"]) { return ("tls_error", "服务器不支持 STARTTLS，请把加密方式改为 implicit 并使用 993 端口".into()); }
    if has(&["cannot resolve", "invalid host name"]) { return ("dns_error", "无法解析服务器地址，请检查主机名是否正确".into()); }
    if has(&["tls", "certificate", "handshake", "unexpected imap greeting", "unexpected http status line"]) {
        return ("tls_error", "TLS 握手失败：请确认端口与加密方式匹配（993 + implicit / 143 + starttls），或服务器证书不受信任".into());
    }
    if has(&["cannot connect", "timed out", "connection refused", "connection reset", "closed by server", "read failed", "write failed"]) {
        return ("connect_error", "无法连接到邮件服务器：请检查地址与端口，或确认网络 / VPN / 防火墙未拦截".into());
    }
    if ews && low.contains("ews http 404") { return ("not_found", "EWS 地址不存在（HTTP 404），请检查 EWS 地址".into()); }
    if ews && low.contains("ews http 403") { return ("access_disabled", "EWS 拒绝访问（HTTP 403）：该账号可能未开放 EWS，请联系管理员".into()); }
    ("error", format!("邮箱连接失败：{}", util::clip(raw, 200)))
}

/// Connection test for one mail account. IMAP: login + LIST; EWS: authenticate + GetFolder (Inbox / Sent Items
/// totals). No message is fetched. Tests of the same mailbox are limited to one per `MAIL_TEST_INTERVAL`.
fn test_mail(root: &Path, body: &Value) -> Result<Http> {
    let fail = |status: u16, code: &str, msg: String| (status, json!({"ok": false, "code": code, "error": msg}));
    let acct = match mail_test_account(root, body) { Ok(a) => a, Err(e) => return Ok(fail(400, "invalid", e)) };
    if let Err((msg, field)) = crate::sources::validate_mail(&json!({"enabled": true, "accounts": [&acct]})) {
        return Ok((400, json!({"ok": false, "code": "invalid", "error": msg, "field": field.strip_prefix("accounts[0].").unwrap_or(&field)})));
    }
    let kind = match mail::ProviderKind::parse(&s(&acct["provider"])) { Ok(k) => k, Err(e) => return Ok(fail(400, "invalid", e)) };
    let Some(secret) = git::token(root, &acct) else {
        return Ok(fail(400, "credential_missing", "未检测到邮箱密码 / 授权码（请先在账号中保存到钥匙串，或配置环境变量）".into()));
    };
    let limited = MAIL_TESTS.lock().map_or(Ok(()), |mut m| mail_rate_check(&mut m, &mail_rate_key(&acct), Instant::now()));
    if let Err(wait) = limited {
        return Ok((429, json!({"ok": false, "code": "rate_limited", "retry_after": wait,
            "error": format!("同一邮箱 10 秒内只能测试一次（避免多次登录失败导致账号被锁定），请 {wait} 秒后再试")})));
    }
    let outcome = if kind == mail::ProviderKind::Ews {
        mail::ews::connect(&acct, &secret).map(|mut p| {
            let (inbox, sent) = (p.inbox.total, p.sent.as_ref().map(|f| f.total));
            mail::MailProvider::close(&mut p);
            let sent_msg = sent.map_or_else(|| "未找到「已发送」文件夹".to_string(), |n| format!("已发送 {n} 封"));
            json!({"ok": true, "code": "ok", "message": format!("Exchange (EWS) 连接成功（收件箱 {inbox} 封，{sent_msg}）"), "inbox_total": inbox, "sent_total": sent})
        })
    } else {
        mail::imap::connect(&acct, &secret).and_then(|mut sess| { let out = sess.list(); sess.logout(); out }).map(|folders| {
            let sent = mail::imap::default_folders(&folders, true).into_iter().find(|f| f.is_sent).map(|f| f.name);
            let sent_msg = sent.as_deref().map_or_else(|| "未识别到「已发送」文件夹，可在采集文件夹中手动指定".to_string(), |n| format!("已发送：{n}"));
            json!({"ok": true, "code": "ok", "message": format!("邮箱连接成功（{} 个文件夹，{sent_msg}）", folders.len()), "folders_count": folders.len(), "sent_folder": sent})
        })
    };
    Ok(match outcome {
        Ok(v) => (200, v),
        Err(e) => {
            let (code, msg) = mail_error(&acct, &e);
            (400, json!({"ok": false, "code": code, "error": msg, "detail": util::clip(&e, 200)}))
        }
    })
}

/// `GET /api/sources/mail/status?domain=`: per-account sync status of the domain's saved mail collectors, plus
/// whether each account's Keychain item exists. No message content.
pub fn mail_status(root: &Path, domain: &str) -> Result<Http> {
    let reg = crate::todos::Todos::new(root).registry()?;
    let Some(dom) = reg.resolve(domain) else { return Ok(error(400, format!("未知域「{}」", domain.trim()))); };
    let cols = match crate::sources::load(root, &reg) { Ok((_, c)) => c, Err(e) => return Ok(error(400, e)) };
    let mut accounts = json!({});
    for col in cols.iter().filter(|c| c.domain == dom && c.kind == "mail") {
        let Some(acct) = &col.account else { continue };
        let mut summary = mail::status_summary(root, col);
        let svc = s(&col.config["keychain_service"]).trim().to_string();
        summary["keychain_configured"] = if svc.is_empty() { Value::Null } else { json!(has_keychain_entry(root, &svc)) };
        accounts[acct] = summary;
    }
    Ok((200, json!({"ok": true, "domain": dom, "accounts": accounts})))
}

pub fn github_import_gh(root: &Path, body: &Value) -> Result<Http> {
    let service = s(&body["keychain_service"]).trim().to_string();
    if !fast::is_valid_keychain_service(&service) {
        return Ok(error(400, "keychain_service 格式无效（仅允许字母、数字、.、_、-，最多 64 位）"));
    }
    let out = runtime::run(root, &runtime::strings(&["gh", "auth", "token"]), 5.0, None, None);
    let tok = out.stdout.trim();
    if out.code != 0 || tok.is_empty() {
        return Ok(error(400, "未检测到已登录的 gh CLI 凭据，请先执行 gh auth login 或使用 Device Flow 授权"));
    }
    fast::save_keychain_key(root, &service, tok, false)?;
    let (_, _, username, _) = probe_git_user(root, &json!({}), "github", "", tok)?;
    Ok((200, json!({"ok": true, "keychain_service": service, "configured": true, "username": username})))
}

fn default_github_client_id() -> Option<String> {
    crate::legacy::env_compat("GITHUB_CLIENT_ID").map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
        .or_else(|| BUILTIN_GITHUB_CLIENT_ID.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
}
fn resolve_github_client_id(body: &Value) -> Result<String> {
    let raw = s(&body["client_id"]).trim().to_string();
    if !raw.is_empty() { return Ok(raw); }
    default_github_client_id().ok_or_else(|| "请填写 GitHub OAuth App Client ID（或设置环境变量 ZENO_GITHUB_CLIENT_ID）".into())
}
fn github_oauth_post(root: &Path, url: &str, form: &[(&str, &str)]) -> Result<(u16, Value)> {
    let builder = reqwest::blocking::Client::builder().timeout(Duration::from_secs(12));
    let resp = runtime::configure_http_proxy(builder, root, false)?.build().map_err(|e| e.to_string())?
        .post(url).header("Accept", "application/json").header("User-Agent", "zeno-sync/1.0").form(form)
        .send().map_err(|e| e.to_string())?;
    let status = resp.status().as_u16();
    Ok((status, resp.json().map_err(|e| e.to_string())?))
}

pub fn github_device_start(root: &Path, body: &Value) -> Result<Http> {
    let client_id = match resolve_github_client_id(body) { Ok(id) => id, Err(e) => return Ok(crate::http::error_code(400, "client_id_required", e)) };
    let (status, data) = github_oauth_post(root, "https://github.com/login/device/code", &[("client_id", client_id.as_str()), ("scope", "repo read:user notifications")])?;
    if !(200..300).contains(&status) || !data.get("device_code").is_some_and(util::present) {
        let msg = s(&data["error_description"]);
        return Ok(error(400, if msg.is_empty() { format!("GitHub Device Flow 启动失败（HTTP {status}）") } else { msg }));
    }
    Ok((200, json!({
        "ok": true, "client_id": client_id, "device_code": data["device_code"], "user_code": data["user_code"],
        "verification_uri": data["verification_uri"], "expires_in": data["expires_in"], "interval": data["interval"],
    })))
}

pub fn github_device_poll(root: &Path, body: &Value) -> Result<Http> {
    let client_id = match resolve_github_client_id(body) { Ok(id) => id, Err(e) => return Ok(crate::http::error_code(400, "client_id_required", e)) };
    let (device_code, service) = (s(&body["device_code"]).trim().to_string(), s(&body["keychain_service"]).trim().to_string());
    if device_code.is_empty() { return Ok(error(400, "缺少 device_code")); }
    if !fast::is_valid_keychain_service(&service) { return Ok(error(400, "keychain_service 格式无效")); }
    let (_, data) = github_oauth_post(root, "https://github.com/login/oauth/access_token", &[
        ("client_id", client_id.as_str()), ("device_code", device_code.as_str()), ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
    ])?;
    let tok = s(&data["access_token"]).trim().to_string();
    if !tok.is_empty() {
        fast::save_keychain_key(root, &service, &tok, false)?;
        return Ok((200, json!({"ok": true, "status": "authorized", "keychain_service": service, "configured": true})));
    }
    let err_code = s(&data["error"]);
    if matches!(err_code.as_str(), "authorization_pending" | "slow_down") {
        return Ok((200, json!({"ok": true, "status": "pending", "interval": data["interval"]})));
    }
    let desc = s(&data["error_description"]);
    Ok(error(400, if desc.is_empty() { format!("GitHub 授权失败: {err_code}") } else { desc }))
}

pub fn feishu_auth_start(root: &Path, body: &Value) -> Result<Http> {
    let profile = trim_or(&body["profile"], "default");
    let out = runtime::run(root, &lark_cmd(&profile, &["auth", "login", "--domain", "im,task,mail", "--no-wait", "--json"]), 15.0, None, None);
    let Some(doc) = parse_json_either(&out.stdout, &out.stderr) else {
        let msg = if !out.stderr.trim().is_empty() { out.stderr.trim().chars().take(200).collect() } else { format!("lark-cli auth login 失败 (rc={})", out.code) };
        return Ok(error(400, msg));
    };
    let payload = if doc["data"].is_object() { &doc["data"] } else { &doc };
    let url = util::first_str(payload, &["verification_url", "verification_uri_complete", "verification_uri"]).unwrap_or_default();
    let device_code = s(&payload["device_code"]).trim().to_string();
    if url.is_empty() || device_code.is_empty() {
        let err_msg = s(&doc["error"]["message"]);
        return Ok(error(400, if err_msg.is_empty() { "未能获取飞书授权链接，请确认该 profile 已通过 lark-cli config init 初始化".into() } else { err_msg }));
    }
    Ok((200, json!({"ok": true, "profile": profile, "verification_url": url, "device_code": device_code, "user_code": s(&payload["user_code"]).trim()})))
}

pub fn feishu_auth_complete(root: &Path, body: &Value) -> Result<Http> {
    let (profile, device_code) = (trim_or(&body["profile"], "default"), s(&body["device_code"]).trim().to_string());
    if device_code.is_empty() { return Ok(error(400, "缺少 device_code")); }
    let out = runtime::run(root, &lark_cmd(&profile, &["auth", "login", "--device-code", &device_code, "--json"]), 120.0, None, None);
    if out.code != 0 {
        let msg = parse_json_either(&out.stderr, &out.stdout).map(|d| s(&d["error"]["message"])).filter(|m| !m.is_empty())
            .unwrap_or_else(|| "飞书授权未完成或已超时，请重试".into());
        return Ok(error(400, msg));
    }
    let (authenticated, user_name, _) = lark_auth_status(root, &profile);
    Ok((200, json!({"ok": true, "profile": profile, "authenticated": authenticated, "user_name": user_name})))
}

fn update_cli_init_session(sid: &str, f: impl FnOnce(&mut CliInitSession)) {
    if let Ok(mut g) = CLI_INIT_SESSIONS.lock() && let Some(sess) = g.get_mut(sid) { f(sess); }
}

struct CliInitSpec<'a> {
    prefix: &'a str,
    bin: &'a str,
    args: Vec<String>,
    extra_env: Vec<(String, String)>,
    profile: String,
    wait_secs: u64,
    spawn_err: &'a str,
    exit_label: &'a str,
    timeout_err: &'a str,
    url_wait_err: &'a str,
}

/// Shared background initializer for interactive OAuth/QR CLIs (`lark-cli` & `wecom-cli`).
/// Captures the first printed `https://` link; kills the child immediately if the initial URL wait expires so no
/// orphan CLI process lingers in the background.
fn start_cli_init(root: &Path, spec: CliInitSpec<'_>) -> Result<Http> {
    if let Ok(mut g) = CLI_INIT_SESSIONS.lock() { g.retain(|_, v| v.created_at.elapsed() < Duration::from_secs(600)); }
    let mut env_map = runtime::environment(root);
    for (k, v) in spec.extra_env { runtime::env_set(&mut env_map, k, v); }
    let mut cmd = crate::platform::command(spec.bin, runtime::env_get(&env_map, "PATH"));
    crate::platform::configure_child(&mut cmd);
    cmd.args(&spec.args).envs(env_map).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Ok(error(400, format!("{}{e}", spec.spawn_err))),
    };
    // Kill the whole tree on cancel / timeout: with an npm `.cmd` shim `child` is only cmd.exe.
    let mut group = crate::platform::ChildGroup::track_child(&child);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let sid = format!("{}_{nanos}", spec.prefix);
    CLI_INIT_SESSIONS.lock().unwrap().insert(sid.clone(), CliInitSession {
        status: "starting".into(), profile: spec.profile, verification_url: String::new(), error: String::new(), created_at: Instant::now(),
    });
    let pipes: [Option<Box<dyn std::io::Read + Send>>; 2] = [
        child.stdout.take().map(|r| Box::new(r) as Box<dyn std::io::Read + Send>),
        child.stderr.take().map(|r| Box::new(r) as Box<dyn std::io::Read + Send>),
    ];
    for pipe in pipes.into_iter().flatten() {
        let sid_c = sid.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(std::result::Result::ok) {
                if let Some(url) = extract_first_url(&line) {
                    update_cli_init_session(&sid_c, |sess| if sess.verification_url.is_empty() {
                        sess.verification_url = url;
                        if sess.status == "starting" { sess.status = "pending".into(); }
                    });
                }
            }
        });
    }
    let abort = Arc::new(AtomicBool::new(false));
    let (sid_w, abort_w, exit_label, bin_name, timeout_err) = (
        sid.clone(), Arc::clone(&abort), spec.exit_label.to_string(), spec.bin.to_string(), spec.timeout_err.to_string(),
    );
    std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(180);
        let outcome = loop {
            // Once reaped the pid / process group may be reused, so the group is disarmed before it drops.
            if abort_w.load(Ordering::Relaxed) {
                group.kill_force();
                let _ = child.wait();
                group.disarm();
                break Err(timeout_err.clone());
            }
            match child.try_wait() {
                Ok(Some(st)) => {
                    group.disarm();
                    break if st.success() { Ok(()) } else { Err(format!("{exit_label} 退出失败 (rc={:?})", st.code())) };
                }
                Ok(None) if Instant::now() >= deadline => { group.kill_force(); let _ = child.wait(); group.disarm(); break Err(timeout_err); }
                Ok(None) => std::thread::sleep(Duration::from_millis(250)),
                Err(e) => break Err(format!("等待 {bin_name} 失败：{e}")),
            }
        };
        update_cli_init_session(&sid_w, |sess| match outcome {
            Ok(()) => sess.status = "done".into(),
            Err(msg) => { sess.status = "error".into(); sess.error = msg; }
        });
    });
    let wait_until = Instant::now() + Duration::from_secs(spec.wait_secs);
    loop {
        if let Some(sess) = CLI_INIT_SESSIONS.lock().unwrap().get(&sid).cloned() {
            if !sess.verification_url.is_empty() {
                return Ok((200, json!({"ok": true, "session_id": sid, "profile": sess.profile, "verification_url": sess.verification_url})));
            }
            if sess.status == "error" { return Ok(error(400, if sess.error.is_empty() { format!("{} 启动失败", spec.exit_label) } else { sess.error })); }
            if sess.status == "done" {
                return Ok((200, json!({"ok": true, "session_id": sid, "profile": sess.profile, "verification_url": "", "done": true})));
            }
        }
        if Instant::now() >= wait_until {
            abort.store(true, Ordering::Relaxed);
            return Ok(error(400, spec.url_wait_err));
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

fn cli_init_status(session_id: &str) -> Result<Http> {
    let sid = session_id.trim();
    if sid.is_empty() { return Ok(error(400, "缺少 session_id")); }
    let Some(sess) = CLI_INIT_SESSIONS.lock().unwrap().get(sid).cloned() else { return Ok(error(404, "初始化会话不存在或已过期")); };
    Ok((200, json!({"ok": true, "session_id": sid, "status": sess.status, "profile": sess.profile, "verification_url": sess.verification_url, "error": sess.error})))
}

pub fn feishu_init_start(root: &Path, body: &Value) -> Result<Http> {
    let raw_name = s(&body["name"]).trim().to_string();
    let profile = if raw_name.is_empty() { "default".into() } else { raw_name.clone() };
    let brand = if s(&body["brand"]).trim().eq_ignore_ascii_case("lark") { "lark" } else { "feishu" };
    let mut args = runtime::strings(&["config", "init", "--new", "--brand", brand]);
    if !raw_name.is_empty() && raw_name != "default" { args.extend(["--name".into(), raw_name]); }
    start_cli_init(root, CliInitSpec {
        prefix: "fi", bin: "lark-cli", args, extra_env: vec![], profile, wait_secs: 12,
        spawn_err: "无法启动 lark-cli config init（请先安装 lark-cli）：",
        exit_label: "lark-cli config init",
        timeout_err: "初始化超时（3 分钟未完成浏览器扫码），请重新发起",
        url_wait_err: "等待 lark-cli 输出初始化链接超时，请在终端运行 `lark-cli config init --new` 检查环境",
    })
}

pub fn feishu_init_status(session_id: &str) -> Result<Http> { cli_init_status(session_id) }

/// Starts `wecom-cli auth init` in the background with optional per-profile `WECOM_CLI_CONFIG_DIR` isolation.
pub fn wecom_init_start(root: &Path, body: &Value) -> Result<Http> {
    let raw_name = s(&body["profile"]).trim().to_string();
    let profile = if raw_name.is_empty() { "default".into() } else { raw_name };
    let cfg = json!({"profile": profile, "config_dir": s(&body["config_dir"])});
    let extra_env: Vec<(String, String)> = wecom::cli_extra_env(&cfg).into_iter().inspect(|(_, v)| {
        let _ = fs::create_dir_all(v);
    }).collect();
    start_cli_init(root, CliInitSpec {
        prefix: "wi", bin: "wecom-cli", args: runtime::strings(&["auth", "init"]), extra_env, profile, wait_secs: 10,
        spawn_err: "无法启动 wecom-cli auth init（请先安装 @wecom/cli）：",
        exit_label: "wecom-cli auth init",
        timeout_err: "企业微信扫码授权超时（3 分钟），请重新发起或在终端执行 `wecom-cli auth init`",
        url_wait_err: "未捕获到浏览器授权链接（wecom-cli 可能仅在交互终端展示二维码），请在终端运行 `wecom-cli auth init` 完成扫码后点击「重新检测」",
    })
}

pub fn wecom_init_status(session_id: &str) -> Result<Http> { cli_init_status(session_id) }

pub fn git_import_credential(root: &Path, body: &Value) -> Result<Http> {
    let (kind, service) = (s(&body["type"]).trim().to_lowercase(), s(&body["keychain_service"]).trim().to_string());
    if !fast::is_valid_keychain_service(&service) { return Ok(error(400, "keychain_service 格式无效")); }
    let host = match kind.as_str() {
        "cnb" => trim_or(&body["host"], "https://cnb.cool"),
        "github" => "https://github.com".into(),
        "gitlab" => {
            let h = s(&body["host"]).trim().to_string();
            if h.is_empty() { return Ok(error(400, "请先填写 GitLab 地址")); }
            h
        }
        _ => return Ok(error(400, format!("不支持的类型: {kind}"))),
    };
    let Some(password) = git_credential_fill(root, &host) else {
        return Ok(error(400, format!("未在本机 Git 凭据助手中找到 {host} 的登录凭据，请手动粘贴 Token")));
    };
    fast::save_keychain_key(root, &service, &password, false)?;
    let username = probe_git_user(root, &json!({}), &kind, &host, &password).map(|(_, _, u, _)| u).unwrap_or_default();
    Ok((200, json!({"ok": true, "keychain_service": service, "configured": true, "username": username})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keychain_status_rejects_invalid_service() {
        let tmp = tempfile::tempdir().unwrap();
        let (code, body) = keychain_status(tmp.path(), "bad service!").unwrap();
        assert_eq!((code, body["ok"].as_bool()), (400, Some(false)));
    }

    #[test]
    fn test_collector_validates_required_fields() {
        let tmp = tempfile::tempdir().unwrap();
        let (c, b) = test_collector(tmp.path(), &json!({"type": "feishu", "config": {"profile": ""}})).unwrap();
        assert!(c == 400 && s(&b["error"]).contains("profile"));
        let (c, b) = test_collector(tmp.path(), &json!({"type": "gitlab", "config": {"base_url": ""}})).unwrap();
        assert!(c == 400 && s(&b["error"]).contains("GitLab"));
        // Mail: validation and provider checks happen before any credential lookup or network access.
        let (c, b) = test_collector(tmp.path(), &json!({"type": "mail", "account": {"host": "", "username": "you@example.com", "env_var": "X"}})).unwrap();
        assert!(c == 400 && s(&b["error"]).contains("host"), "{b}");
        let (c, b) = test_collector(tmp.path(), &json!({"type": "mail", "account": {"provider": "graph", "host": "h", "username": "u", "env_var": "X"}})).unwrap();
        assert!(c == 400 && s(&b["error"]).contains("尚未支持"), "{b}");
        let (c, b) = test_collector(tmp.path(), &json!({"type": "mail", "account": {"host": "imap.example.com", "username": "u", "env_var": "ZENO_TEST_UNSET_MAIL_SECRET"}})).unwrap();
        assert!(c == 400 && s(&b["error"]).contains("授权码"), "{b}");
        let (c, b) = test_collector(tmp.path(), &json!({"type": "mail", "account": {"provider": "ews", "ews_url": "http://mail.example.com/EWS/Exchange.asmx", "username": "u", "env_var": "X"}})).unwrap();
        assert!(c == 400 && s(&b["error"]).contains("ews_url"), "{b}");
        let (c, b) = test_collector(tmp.path(), &json!({"type": "mail", "account": {"provider": "ews", "host": "mail.example.com", "username": "u", "env_var": "ZENO_TEST_UNSET_MAIL_SECRET"}})).unwrap();
        assert!(c == 400 && s(&b["error"]).contains("授权码"), "{b}");
        // The former `config` shape (one account as the collector config) is not a mail test request.
        let (c, b) = test_collector(tmp.path(), &json!({"type": "mail", "config": {"host": "imap.example.com", "username": "u", "env_var": "X"}})).unwrap();
        assert!(c == 400 && s(&b["error"]).contains("account"), "{b}");
    }

    #[test]
    fn slack_test_reports_who_and_what_is_missing() {
        let id = |missing: Vec<&'static str>| slack::Identity { team_id: "T1".into(), team: "Acme".into(), user_id: "U1".into(), user: "alice".into(), url: String::new(), missing };
        let (c, b) = slack_result(Ok(id(vec![])));
        assert_eq!((c, s(&b["message"]).as_str()), (200, "Slack 连接成功（Acme · @alice）"));
        let (c, b) = slack_result(Ok(id(vec!["search:read"])));
        assert!(c == 200 && s(&b["message"]).contains("缺少 search:read"), "{b}");
        let (c, b) = slack_result(Ok(id(vec!["im:history", "search:read"])));
        assert!(c == 400 && s(&b["error"]).contains("im:history") && !s(&b["error"]).contains("search:read"), "{b}");
        assert!(s(&slack_result(Err(slack::CheckError::Auth("token_revoked".into()))).1["error"]).contains("token_revoked"));
        // Without a token, or with a bot token, nothing is sent.
        let tmp = tempfile::tempdir().unwrap();
        let (c, b) = test_collector(tmp.path(), &json!({"type": "slack", "config": {"env_var": "ZENO_TEST_UNSET_SLACK_TOKEN"}})).unwrap();
        assert!(c == 400 && s(&b["error"]).contains("User OAuth Token"), "{b}");
        unsafe { std::env::set_var("ZENO_TEST_SLACK_BOT_TOKEN", "xoxb-example") };
        let (c, b) = test_collector(tmp.path(), &json!({"type": "slack", "config": {"env_var": "ZENO_TEST_SLACK_BOT_TOKEN", "api_base": "http://127.0.0.1:1"}})).unwrap();
        assert!(c == 400 && s(&b["error"]).contains("xoxp-") && !b.to_string().contains("xoxb-example"), "{b}");
    }

    #[test]
    fn test_by_connection_id_uses_the_stored_connection() {
        let root = util::test_root();
        let r = root.path();
        util::write_json(&r.join("config/sources.json"), &json!({"version": 2, "connections": [
            {"id": "gl-2", "kind": "gitlab", "workspace": "personal", "primary": false, "config": {"base_url": ""}},
            {"id": "m", "kind": "mail", "workspace": "personal", "config": {"accounts": []}},
        ]})).unwrap();
        let (c, b) = test_collector(r, &json!({"connection_id": "gl-2"})).unwrap();
        assert!(c == 400 && s(&b["error"]).contains("GitLab 地址"), "{b}");
        let (c, b) = test_collector(r, &json!({"connection_id": "m"})).unwrap();
        assert!(c == 400 && s(&b["error"]).contains("邮箱账号"), "{b}");
        let (c, b) = test_collector(r, &json!({"connection_id": "nope", "type": "github"})).unwrap();
        assert!(c == 400 && s(&b["error"]).contains("nope"), "{b}");
    }

    #[test]
    fn extra_connections_never_fall_back_to_the_local_gh_login() {
        // No stored credential and `primary: false`: reported as unconfigured before any `gh` call or network access.
        let root = util::test_root();
        let r = root.path();
        util::write_json(&r.join("config/sources.json"), &json!({"version": 2, "connections": [
            {"id": "gh-2", "kind": "github", "workspace": "personal", "primary": false, "enabled": true, "config": {"env_var": "ZENO_TEST_UNSET_GH_EXTRA"}},
        ]})).unwrap();
        let (c, b) = test_collector(r, &json!({"connection_id": "gh-2"})).unwrap();
        assert!(c == 400 && s(&b["error"]).contains("额外连接不会使用本机的 gh 登录"), "{b}");
        let (c, b) = test_collector(r, &json!({"type": "github", "primary": false, "config": {}})).unwrap();
        assert!(c == 400 && s(&b["error"]).contains("尚未配置凭据"), "{b}");
        assert_eq!(git::github_token(r, &json!({}), false), None);
    }

    #[test]
    fn mail_test_resolves_single_accounts_and_derives_the_keychain_service() {
        let root = util::test_root();
        let r = root.path();
        util::write_json(&r.join("config/sources.json"), &json!({"version": 2, "connections": [{"id": "personal-mail", "kind": "mail", "workspace": "personal", "enabled": false, "config": {"accounts": [
            {"id": "main", "host": "imap.example.com", "username": "you@example.com", "env_var": "ZENO_TEST_UNSET_MAIL_SECRET"},
        ]}}]})).unwrap();
        // Draft account object + domain: the default Keychain service is derived; a body password is dropped.
        let a = mail_test_account(r, &json!({"domain": "personal", "account": {"id": "new", "host": "h", "username": "u", "password": "nope"}})).unwrap();
        assert_eq!((s(&a["keychain_service"]).as_str(), a.get("password").is_none(), a["enabled"].as_bool()), ("zeno-mail-personal-new", true, Some(true)));
        // Saved account by id (disabled section is still testable).
        let a = mail_test_account(r, &json!({"domain": "personal", "account_id": "main"})).unwrap();
        assert_eq!(s(&a["host"]), "imap.example.com");
        assert!(mail_test_account(r, &json!({"domain": "personal", "account_id": "gone"})).unwrap_err().contains("没有已保存"));
        assert!(mail_test_account(r, &json!({"domain": "nowhere", "account_id": "main"})).unwrap_err().contains("未知域"));
        assert!(mail_test_account(r, &json!({"account_id": "main"})).unwrap_err().contains("domain"));
        let (c, b) = test_collector(r, &json!({"type": "mail", "domain": "personal", "account_id": "main"})).unwrap();
        assert_eq!((c, s(&b["code"]).as_str()), (400, "credential_missing"), "{b}");
        // Validation errors carry the account-relative field.
        let (c, b) = test_collector(r, &json!({"type": "mail", "domain": "personal", "account": {"id": "x", "username": "u", "env_var": "X"}})).unwrap();
        assert_eq!((c, s(&b["field"]).as_str()), (400, "host"), "{b}");
    }

    #[test]
    fn mail_tests_are_rate_limited_per_mailbox() {
        let mut map = HashMap::new();
        let t0 = Instant::now();
        assert_eq!(mail_rate_check(&mut map, "imap|h|u", t0), Ok(()));
        assert_eq!(mail_rate_check(&mut map, "imap|h|u", t0 + Duration::from_secs(3)), Err(7));
        assert_eq!(mail_rate_check(&mut map, "imap|h|other", t0 + Duration::from_secs(3)), Ok(()));
        assert_eq!(mail_rate_check(&mut map, "imap|h|u", t0 + Duration::from_secs(10)), Ok(()));
        assert_eq!(mail_rate_key(&json!({"host": "IMAP.Example.com", "username": "You@Example.com"})), "imap|imap.example.com|you@example.com");
        assert_eq!(mail_rate_key(&json!({"provider": "ews", "host": "h", "ews_url": "https://m.example.com/EWS/Exchange.asmx", "username": "u"})), "ews|https://m.example.com/ews/exchange.asmx|u");

        // End to end against a closed loopback port (no real server): the first attempt reaches the network and
        // fails with a connect error, an immediate retry of the same mailbox is refused with 429.
        let tmp = tempfile::tempdir().unwrap();
        unsafe { std::env::set_var("ZENO_TEST_MAIL_SECRET_RL", "example-secret") };
        let acct = json!({"id": "rl", "host": "127.0.0.1", "port": 1, "username": "rl@example.com", "env_var": "ZENO_TEST_MAIL_SECRET_RL"});
        let (c, b) = test_collector(tmp.path(), &json!({"type": "mail", "account": acct})).unwrap();
        assert_eq!((c, s(&b["code"]).as_str()), (400, "connect_error"), "{b}");
        assert!(!b.to_string().contains("example-secret"));
        let (c, b) = test_collector(tmp.path(), &json!({"type": "mail", "account": acct})).unwrap();
        assert_eq!((c, s(&b["code"]).as_str()), (429, "rate_limited"), "{b}");
        assert!(b["retry_after"].as_u64().is_some_and(|n| (1..=10).contains(&n)));
    }

    #[test]
    fn mail_errors_map_to_friendly_messages() {
        let imap = json!({"provider": "imap"});
        let code = |a: &Value, raw: &str| mail_error(a, raw).0;
        assert_eq!(mail_error(&imap, "IMAP authentication failed: [AUTHENTICATIONFAILED] Invalid credentials"), ("auth_failed", "认证失败：密码/授权码错误，或该邮箱未开启 IMAP；企业 Exchange 可改用 EWS".into()));
        assert_eq!(code(&imap, "IMAP authentication failed: [ALERT] Application-specific password required"), "access_disabled");
        assert_eq!(code(&imap, "IMAP LOGIN NO: Please log in via your web browser"), "access_disabled");
        assert_eq!(code(&imap, "IMAP LIST NO: User is authenticated but not connected."), "access_disabled");
        assert_eq!(code(&imap, "IMAP server does not offer STARTTLS; refusing to log in over plaintext"), "tls_error");
        assert_eq!(code(&imap, "cannot resolve imap.example.invalid: failed to lookup"), "dns_error");
        assert_eq!(code(&imap, "TLS handshake failed: invalid peer certificate: UnknownIssuer"), "tls_error");
        assert_eq!(code(&imap, "cannot connect to imap.example.com:993: Connection refused"), "connect_error");
        let ews = json!({"provider": "ews", "auth": "ntlm"});
        assert_eq!(code(&ews, "EWS authentication failed: server did not return an NTLM challenge (offers: Negotiate, Basic)"), "ntlm_unavailable");
        assert!(mail_error(&ews, "EWS authentication failed (HTTP 401 after NTLM)").1.contains("DOMAIN\\user"));
        assert!(mail_error(&json!({"provider": "ews", "auth": "basic"}), "EWS authentication failed (HTTP 401, Basic)").1.contains("ntlm"));
        assert_eq!(code(&ews, "EWS HTTP 404"), "not_found");
        assert_eq!(code(&imap, "something odd"), "error");
    }

    #[test]
    fn mail_status_reports_per_account_snapshots_without_messages() {
        let root = util::test_root();
        let r = root.path();
        util::write_json(&r.join("config/sources.json"), &json!({"version": 2, "connections": [{"id": "personal-mail", "kind": "mail", "workspace": "personal", "enabled": true, "config": {"accounts": [
            {"id": "main", "label": "Main", "host": "imap.example.com", "username": "you@example.com", "env_var": "X"},
        ]}}]})).unwrap();
        util::write_json(&r.join("inbox/personal/mail/main/latest.json"), &json!({"api_status": "ok", "new_count": 2, "last_ok_at": "2026-01-01T00:00:00+00:00", "messages": [{"subject": "secret subject"}]})).unwrap();
        let (c, b) = mail_status(r, "personal").unwrap();
        assert_eq!(c, 200, "{b}");
        let main = &b["accounts"]["main"];
        assert_eq!((main["api_status"].as_str(), main["new_count"].as_u64(), main["enabled"].as_bool(), main["keychain_configured"].is_null()), (Some("ok"), Some(2), Some(true), true));
        assert!(!b.to_string().contains("secret subject"));
        assert_eq!(mail_status(r, "nowhere").unwrap().0, 400);
    }

    #[test]
    fn parse_git_remote_handles_ssh_and_https() {
        assert_eq!(parse_git_remote("git@github.com:org/repo.git"), Some(("https://github.com".into(), "org/repo".into())));
        assert_eq!(parse_git_remote("https://cnb.cool/team/app.git"), Some(("https://cnb.cool".into(), "team/app".into())));
        assert_eq!(lark_cmd("default", &["auth", "status"]), vec!["lark-cli", "auth", "status"]);
        assert_eq!(lark_cmd("work", &["auth", "status"]), vec!["lark-cli", "--profile", "work", "auth", "status"]);
        assert_eq!(extract_first_url("\x1b[36mOpen https://accounts.feishu.cn/app/init?code=abc123\x1b[0m to continue"), Some("https://accounts.feishu.cn/app/init?code=abc123".into()));
    }

    #[test]
    fn github_device_start_returns_structured_code_without_client_id() {
        if default_github_client_id().is_none() {
            let tmp = tempfile::tempdir().unwrap();
            let (status, body) = github_device_start(tmp.path(), &json!({})).unwrap();
            assert_eq!((status, s(&body["code"]).as_str()), (400, "client_id_required"), "{body}");
        }
    }
}
