use clap::Parser;
use serde_json::Value;
use std::path::PathBuf;
use zeno::{events::{array, parse_time}, sources, todos::Todos, util::{self, s}};

#[derive(Parser)]
#[command(about = "Local collector health and incremental summary")]
struct Args {
    #[arg(long, env = "ZENO_ROOT", default_value_os_t = zeno::legacy::default_root())]
    root: PathBuf,
    #[arg(long)]
    json: bool,
}
fn badge(status: &str) -> String {
    match status {
        "ok" => "● 正常".into(),
        "partial" => "◐ 部分就绪".into(),
        "disabled" => "○ 已停用".into(),
        _ => format!("✕ {status}"),
    }
}
fn hhmm(value: &Value) -> String {
    parse_time(value)
        .map(|d| d.format(if d.date_naive() == chrono::Local::now().date_naive() { "%H:%M" } else { "%m-%d %H:%M" }).to_string())
        .unwrap_or_else(|| { let raw = s(value); if raw.is_empty() { "未知".into() } else { raw } })
}
fn num(src: &Value, key: &str) -> String {
    let value = src.get(key).map(s).unwrap_or_else(|| "0".into());
    let parts = array(&src["stale_parts"]);
    let kind = match key { "open_pulls" => Some("pulls"), "open_issues" => Some("issues"), _ => None };
    if src["stale"] == true && (parts.is_empty() || kind.is_none_or(|k| parts.iter().any(|p| s(p).ends_with(&format!(" {k}"))))) {
        format!("{value}?(stale, 上次成功 {})", hhmm(&src["stale_since"]))
    } else if src["status"] == "error" {
        "?".into()
    } else {
        value
    }
}
fn problems(src: &Value) -> String {
    let (errors, warnings) = (array(&src["errors"]).len(), array(&src["warnings"]).len());
    let mut parts = vec![];
    if errors > 0 { parts.push(format!("◐ 部分失败: {errors} 个错误")); }
    if warnings > 0 { parts.push(format!("⚠ {warnings} 条提示")); }
    if parts.is_empty() { String::new() } else { format!(" | {}", parts.join(" · ")) }
}
fn main() {
    let a = Args::parse();
    let path = a.root.join("state/sync_status.json");
    if !path.is_file() {
        eprintln!("Zeno 尚未执行首次同步。请先运行 zeno-sync");
        std::process::exit(1);
    }
    let doc = util::read_json(&path);
    if a.json {
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
        return;
    }
    println!("🤖 Zeno 状态面板   上次同步: {} ({}s)", s(&doc["last_sync_at"]), s(&doc["duration_seconds"]));
    if !s(&doc["schedule_hint"]).is_empty() {
        println!("⏰ 建议节奏: {}", s(&doc["schedule_hint"]));
    }
    match Todos::new(&a.root).registry().and_then(|reg| sources::load(&a.root, &reg).map(|(_, cols)| (reg, cols))) {
        Ok((reg, cols)) => for col in cols {
            let src = &doc["sources"][&col.source_key];
            let d = reg.domains.iter().find(|d| d.id == col.domain).unwrap();
            let label = match col.kind.as_str() {
                "feishu" => format!("{}({})", s(&sources::labels()[&col.kind]), s(&col.config["profile"])),
                "mail" => col.display(),
                _ => format!("{}/本地", s(&sources::labels()[&col.kind])),
            };
            if !col.enabled() {
                println!("[{}] {label}: {}", d.short_label, badge("disabled"));
                continue;
            }
            let metrics = match col.kind.as_str() {
                "feishu" => format!("窗口消息 {} (新增 +{}) · 标记 {} · 任务 {}", num(src, "window_count"), num(src, "new_count"), num(src, "flags_count"), num(src, "tasks_count")),
                "mail" => format!("新邮件 +{} (群发 {}) · 近 30 天 {} 封 · 文件夹 {}{}", num(src, "new_count"), num(src, "new_bulk_count"), num(src, "messages_count"), num(src, "folders_count"),
                    if s(&src["sent_folder"]).is_empty() { String::new() } else { format!(" · 已发送: {}", s(&src["sent_folder"])) }),
                "gitlab" => format!("API={} · 本地活跃 {} · 待办MR {} (团队近30天Open {}) · Todo {} · 近期动态 {}", s(&src["api_status"]), num(src, "active_local_repos"), num(src, "mrs_count"), num(src, "recent_open_mrs_count"), num(src, "todos_count"), num(src, "recent_events_count")),
                _ => format!("Open PR {} · Open Issue {} · 本地活跃仓库 {}", num(src, "open_pulls"), num(src, "open_issues"), num(src, "active_local_repos")),
            };
            println!("[{}] {label}: {} | {metrics}{}", d.short_label, badge(src["status"].as_str().unwrap_or("unknown")), problems(src));
        },
        Err(e) => println!("✕ 配置错误: {e}"),
    }
    let wc = &doc["sources"]["wechat"];
    let buckets = doc["daily_increments"]["wechat_buckets"].as_object().or_else(|| wc["today_buckets"].as_object())
        .map(|b| b.iter().map(|(k, v)| format!("{k} +{v}")).collect::<Vec<_>>().join(" · "))
        .filter(|s| !s.is_empty()).unwrap_or_else(|| "暂无新投递".into());
    let state = wc["vault_state"].as_str().unwrap_or("disabled");
    let vault = match state {
        "ok" => "●已就绪", "key_missing" => "○待配BYOK密钥", "key_invalid" => "✕密钥校验失败",
        "fda_required" => "○待开FDA", "ready_to_sync" => "◐待首次同步", "feature_disabled" => "仅队列投递", _ => state,
    };
    let plugin = match wc["plugin_state"].as_str().unwrap_or("disabled") {
        "disabled" => String::new(),
        "ready" => format!(" | 采集插件 ●已就绪 (新增 +{})", num(wc, "plugin_new_count")),
        st => format!(" | 采集插件 {}: {}", match st { "setup_required" => "○待你完成设置", "tool_missing" => "○缺少所需程序", _ => "✕异常" }, s(&wc["plugin_message"])),
    };
    println!(
        "[微信通道] {} | 本地快照 {vault}{plugin} | 今日分流: {buckets}{}{}",
        badge(wc["status"].as_str().unwrap_or("unknown")),
        if wc["vault_backlog"] == true || wc["plugin_backlog"] == true { " | ◐ 积压追赶中" } else { "" },
        problems(wc)
    );
    let event = util::read_json(&a.root.join("state/event_state.json"));
    if event.get("last_catchup_result").is_some() {
        println!("[事件总线] 兜底预检: {} ({})", s(&event["last_catchup_result"]), s(&event["last_catchup_at"]));
    }
}
