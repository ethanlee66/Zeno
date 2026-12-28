import fs from "node:fs";
import path from "node:path";
import { readRuntimeJson } from "./paths";

/** Desktop shell strings (tray, app menu, dialogs, notifications). Kept free of Electron imports for node:test. */
export type Locale = "zh-CN" | "en";
export type LocaleSource = "config" | "data" | "system" | "default";

export function parseLocale(raw: unknown): Locale | null {
  const v = String(raw ?? "").trim().toLowerCase();
  if (v === "zh" || /^zh[-_.]/.test(v)) return "zh-CN";
  if (v === "en" || /^en[-_.]/.test(v)) return "en";
  return null;
}

const CJK = /[㐀-䶿一-鿿]/;

function readHead(file: string, max: number): string {
  let fd: number | null = null;
  try {
    fd = fs.openSync(file, "r");
    const buf = Buffer.alloc(max);
    return buf.subarray(0, fs.readSync(fd, buf, 0, max, 0)).toString("utf-8");
  } catch { return ""; } finally { if (fd !== null) try { fs.closeSync(fd); } catch { /* ignore */ } }
}

function listFiles(dir: string, ext: string): string[] {
  try { return fs.readdirSync(dir).filter((n) => n.endsWith(ext)).sort().map((n) => path.join(dir, n)); } catch { return []; }
}

let chineseDataCache: { key: string; result: boolean } | null = null;

/** Same rule as the backend (`runtime::locale`): CJK in todo item lines (not template headings). */
export function ownerDataIsChinese(zenoRoot: string): boolean {
  const files = listFiles(path.join(zenoRoot, "todos"), ".md");
  const sig = `${zenoRoot}|${files.map((f) => {
    try { const st = fs.statSync(f, { bigint: true }); return `${f}:${st.size}:${st.mtimeNs}`; } catch { return `${f}:-`; }
  }).join("|")}`;
  if (chineseDataCache && chineseDataCache.key === sig) return chineseDataCache.result;
  const result = files.some((f) =>
    readHead(f, 256 * 1024).split("\n").some((line) => { const t = line.trimStart(); return (t.startsWith("- ") || t.startsWith("* ")) && CJK.test(t); }));
  chineseDataCache = { key: sig, result };
  return result;
}

/** runtime.json `locale` → Chinese owner data → system locale (e.g. `app.getLocale()`) → en. */
export function resolveDesktopLocale(zenoRoot: string | null | undefined, systemLocale: string): { locale: Locale; source: LocaleSource } {
  if (zenoRoot) {
    const explicit = parseLocale(readRuntimeJson(zenoRoot).locale);
    if (explicit) return { locale: explicit, source: "config" };
    if (ownerDataIsChinese(zenoRoot)) return { locale: "zh-CN", source: "data" };
  }
  const sys = parseLocale(systemLocale);
  return sys ? { locale: sys, source: "system" } : { locale: "en", source: "default" };
}

const DETECT_TTL_MS = 60_000;
let cache: { key: string; at: number; value: { locale: Locale; source: LocaleSource } } | null = null;

/** Cached {@link resolveDesktopLocale}: re-resolved whenever runtime.json changes, and at least once a minute. */
export function currentLocale(zenoRoot: string | null | undefined, systemLocale: string, now = Date.now()): Locale {
  let stamp = "";
  if (zenoRoot) { try { const st = fs.statSync(path.join(zenoRoot, "config", "runtime.json")); stamp = `${st.mtimeMs}:${st.size}`; } catch { /* missing */ } }
  const key = `${zenoRoot ?? ""}|${systemLocale}|${stamp}`;
  if (cache && cache.key === key && (cache.value.source === "config" || now - cache.at < DETECT_TTL_MS)) return cache.value.locale;
  cache = { key, at: now, value: resolveDesktopLocale(zenoRoot, systemLocale) };
  return cache.value.locale;
}

const DICT = {
  "tray.tip_waiting": ["{n} 件事等你处理", "{n} waiting for you"],
  "tray.tip_alerts": ["{n} 处需要修复", "{n} to repair"],
  "tray.group_alerts": ["需要修复", "Needs repair"],
  "tray.group_waiting": ["等你处理", "Waiting for you"],
  "tray.group_running": ["Zeno 处理中", "Zeno is working"],
  "tray.group_due": ["今天到期", "Due today"],
  "tray.nothing": ["现在没有需要你处理的事", "Nothing needs you right now"],
  "tray.not_ready": ["后台服务还没有就绪", "The background service is not ready"],
  "tray.kind_permission": ["需要授权：", "Allow: "],
  "tray.kind_plan": ["批准方案：", "Approve plan: "],
  "tray.kind_question": ["等你回答：", "Answer: "],
  "tray.kind_failed": ["失败：", "Failed: "],
  "tray.overdue": ["已逾期", "Overdue"],
  "tray.just_now": ["刚刚", "just now"],
  "tray.minutes_ago": ["{n} 分钟前", "{n} min ago"],
  "tray.hours_ago": ["{n} 小时前", "{n} h ago"],
  "tray.days_ago": ["{n} 天前", "{n} d ago"],
  "tray.more_rows": ["还有 {n} 条…", "{n} more…"],
  "tray.open": ["打开 Zeno", "Open Zeno"],
  "tray.quick_add": ["快速记一条待办…", "New to-do…"],
  "tray.more": ["更多", "More"],
  "tray.sync_triage": ["立即同步并分拣", "Sync and triage now"],
  "tray.sync_title": ["Zeno 同步", "Zeno sync"],
  "tray.sync_failed": ["没能开始同步，请确认后台服务已就绪。", "Could not sync; make sure the background service is running."],
  "tray.open_logs": ["打开日志目录", "Open logs folder"],
  "tray.data_folder": ["数据目录…", "Data folder…"],
  "tray.check_updates": ["检查更新…", "Check for updates…"],
  "tray.update_available": ["发现新版本 v{version}…", "Update available: v{version}…"],
  "tray.quit": ["退出 Zeno", "Quit Zeno"],
  "menu.about": ["关于 Zeno", "About Zeno"],
  "menu.check_updates": ["检查更新…", "Check for Updates…"],
  "menu.update_available": ["发现新版本 v{version}…", "Update Available: v{version}…"],
  "menu.preferences": ["偏好设置…", "Settings…"],
  "menu.hide": ["隐藏 Zeno", "Hide Zeno"],
  "menu.quit": ["退出 Zeno", "Quit Zeno"],
  "menu.edit": ["编辑", "Edit"],
  "menu.undo": ["撤销", "Undo"],
  "menu.redo": ["重做", "Redo"],
  "menu.cut": ["剪切", "Cut"],
  "menu.copy": ["复制", "Copy"],
  "menu.paste": ["粘贴", "Paste"],
  "menu.select_all": ["全选", "Select All"],
  "menu.view": ["视图", "View"],
  "menu.reload": ["重新加载", "Reload"],
  "menu.force_reload": ["强制重新加载", "Force Reload"],
  "menu.devtools": ["开发者工具", "Developer Tools"],
  "menu.reset_zoom": ["实际大小", "Actual Size"],
  "menu.zoom_in": ["放大", "Zoom In"],
  "menu.zoom_out": ["缩小", "Zoom Out"],
  "menu.fullscreen": ["全屏", "Toggle Full Screen"],
  "menu.window": ["窗口", "Window"],
  "menu.minimize": ["最小化", "Minimize"],
  "menu.zoom": ["缩放", "Zoom"],
  "menu.close": ["关闭窗口", "Close Window"],
  "loading.title": ["正在启动 Zeno 控制台…", "Starting Zeno console…"],
  "loading.subtitle": ["等待本地服务就绪 (127.0.0.1:{port})", "Waiting for the local service (127.0.0.1:{port})"],
  "loading.timeout_title": ["Zeno 本地服务启动超时", "Zeno local service did not start in time"],
  "loading.timeout_body": ["请从菜单栏/托盘的「更多」打开日志目录检查 state/launchd-web.err.log，然后重新加载。", "Open the logs folder from the menu bar / tray (More), check state/launchd-web.err.log, then reload."],
  "notify.test_title": ["Zeno 桌面端", "Zeno desktop"],
  "notify.test_body": ["原生通知连接正常，点击通知可唤起控制台。", "Native notifications work. Click to open the console."],
  "notify.test_subtitle": ["通知测试", "Notification test"],
  "notify.update_title": ["Zeno 有新版本可用", "Zeno update available"],
  "notify.update_body": ["发现新版本 v{version}，点击打开更新窗口下载安装。", "Zeno v{version} is available. Click to open the Software Update window."],
  "notify.update_ready_title": ["Zeno 更新已下载就绪", "Zeno update ready to install"],
  "notify.update_ready_body": ["v{version} 已下载，点击打开更新窗口重启安装。", "v{version} is downloaded. Click to open the Software Update window and restart."],
  "update_win.title": ["软件更新", "Software Update"],
  "changes_win.title": ["代码变更", "Code changes"],
  "file.empty": ["文件路径不能为空", "File path is empty"],
  "file.invalid_chars": ["文件路径包含非法字符", "File path contains invalid characters"],
  "file.not_absolute": ["仅支持打开本地绝对路径", "Only absolute local paths can be opened"],
  "file.not_found": ["文件不存在：{path}", "File not found: {path}"],
  "workspace.not_ready": ["工作区未就绪", "Workspace not ready"],
  "workspace.pick_title": ["选择 Zeno 工作区目录", "Choose the Zeno workspace folder"],
  "workspace.pick_message": ["请选择包含 backend/Cargo.toml 的 Zeno 工作区目录：", "Choose the Zeno workspace folder that contains backend/Cargo.toml:"],
  "workspace.invalid_title": ["无效的 Zeno 目录", "Invalid Zeno folder"],
  "workspace.invalid_body": ["所选目录缺少 backend/Cargo.toml：\n{path}", "The selected folder has no backend/Cargo.toml:\n{path}"],
  "dataroot.first_title": ["选择 Zeno 数据目录", "Choose where Zeno keeps your data"],
  "dataroot.first_message": ["Zeno 会把配置、待办、记忆和运行状态保存在一个数据目录中（与程序代码分开）。", "Zeno stores your config, todos, memory and runtime state in a data folder, separate from the app code."],
  "dataroot.first_detail": ["默认位置：{path}\n之后可在菜单栏/托盘「更多 → 数据目录…」中更改。", "Default: {path}\nYou can change it later from the menu bar / tray (More → Data folder…)."],
  "dataroot.use_default": ["使用 {path}", "Use {path}"],
  "dataroot.choose": ["选择文件夹…", "Choose folder…"],
  "dataroot.cancel": ["取消", "Cancel"],
  "dataroot.pick_title": ["选择 Zeno 数据目录", "Choose the Zeno data folder"],
  "dataroot.pick_button": ["使用此文件夹", "Use this folder"],
  "dataroot.inside_code_title": ["不能使用程序代码目录", "Can't use the code folder"],
  "dataroot.inside_code_body": ["所选目录位于 Zeno 程序代码目录内，且不包含已有数据（config/domains.json）：\n{path}\n\n请另选一个文件夹，避免数据与代码混在一起。", "The selected folder is inside the Zeno code folder and holds no existing data (config/domains.json):\n{path}\n\nPick another folder so your data stays separate from the code."],
  "dataroot.current_title": ["Zeno 数据目录", "Zeno data folder"],
  "dataroot.current_detail": ["当前：{path}\n\n更改后会重启后台服务；已有数据不会自动迁移。", "Current: {path}\n\nChanging it restarts the background services. Existing data is not moved."],
  "dataroot.change": ["更改…", "Change…"],
  "dataroot.reveal": ["打开", "Reveal"],
  "dataroot.env_locked": ["数据目录由环境变量 ZENO_ROOT 指定（{path}），请先取消该变量再在此更改。", "The data folder is set by the ZENO_ROOT environment variable ({path}); unset it to change the folder here."],
  "backend.missing_title": ["后端尚未构建", "Backend not built yet"],
  "backend.missing_body": ["请在工作区运行 cargo build --locked --release --manifest-path backend/Cargo.toml，再启动 Zeno。", "Run cargo build --locked --release --manifest-path backend/Cargo.toml in the workspace, then start Zeno again."],
  "daemon.restart_only": ["只能重启：feishu-events / wecom-events", "Only feishu-events and wecom-events can be restarted"],
  "daemon.wecom_disabled": ["企业微信机器人长连接未启用", "The WeCom AI Bot stream is not enabled"],
  "daemon.web": ["Web 控制台服务", "Web console service"],
  "daemon.feishu_events": ["飞书 WebSocket 事件流", "Feishu WebSocket event stream"],
  "daemon.wecom_events": ["企业微信机器人长连接", "WeCom AI Bot WebSocket stream"],
  "daemon.feishu_bot": ["飞书私人助理 Bot", "Feishu assistant bot"],
  "daemon.reminders": ["2分钟 到期提醒检查", "Due-reminder check (every 2 min)"],
  "daemon.prescreen": ["新消息分拣", "New message triage"],
  "daemon.catchup": ["工作日 12:30/18:30 兜底预检", "Weekday 12:30/18:30 catch-up check"],
  "daemon.housekeeping": ["每日整理（归档 / 周期规则 / 记忆体检 / 搜索索引）", "Daily housekeeping (archive / recurring rules / memory checkup / search index)"],
  "daemon.memory_dream": ["夜间记忆整理", "Nightly memory consolidation"],
  "calendar.macos_only": ["仅支持 macOS", "Apple Calendar is only supported on macOS"],
  "calendar.missing_helper": ["未找到日历助手，请先运行 pnpm --dir desktop build:calendar", "Calendar helper not found; run pnpm --dir desktop build:calendar first"],
  "calendar.no_output": ["日历助手无输出", "Calendar helper produced no output"],
  "calendar.parse_error": ["日历助手输出无法解析", "Failed to parse calendar helper output"],
} as const satisfies Record<string, readonly [zh: string, en: string]>;

export type MessageKey = keyof typeof DICT;

/** Never throws: unknown keys return the key, a missing English text falls back to Chinese, unknown `{x}` stay as-is. */
export function t(locale: Locale, key: MessageKey | string, args: Record<string, string | number> = {}): string {
  const row = (DICT as Record<string, readonly [string, string]>)[key];
  const text = !row ? key : locale === "en" && row[1] ? row[1] : row[0];
  return text.replace(/\{(\w+)\}/g, (m, name: string) => (name in args ? String(args[name]) : m));
}
