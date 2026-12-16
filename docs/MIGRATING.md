# Migrating from Jarvis to Zeno

[English](#migrating-from-jarvis-to-zeno) | [简体中文](#从-jarvis-迁移到-zeno)

The project was formerly called Jarvis and is now Zeno. The new name is the only published name; the old names are still accepted as compatibility inputs, so existing deployments don't need to change their configuration right away. Compatibility code lives in `backend/src/legacy.rs`, `desktop/src/main/legacy.ts`, `web/src/legacy.ts` and `desktop/scripts/build-backend.mjs`.

> This file is the only document that names the former project; `scripts/verify_export.sh` enforces that.

## What changed

| Area | Old name | New name | Compatibility |
| --- | --- | --- | --- |
| Backend binaries | `jarvis-sync` / `-status` / `-domains` / `-mcp` / `-runtime` / `-event-router` | `zeno-*` (`zeno-server` unchanged) | Optional symlinks, see `legacy_aliases` below |
| MCP tools | `jarvis_*` (e.g. `jarvis_add_todo`) | `zeno_*` | `tools/call` accepts the old names forever; `tools/list` lists only the new ones |
| MCP resources / prompts | `jarvis://...`, `jarvis_daily_triage` | `zeno://...`, `zeno_daily_triage` | `resources/read` and `prompts/get` accept the old names |
| MCP server name | `jarvis` (`mcp__jarvis__*`, `jarvis-local`) | `zeno` (`mcp__zeno__*`, `zeno-local`) | Generated runner configs use the new name and remove the old entry from `.agents/mcp_config.json`; an old `jarvis` entry in agy's global config is still recognized and allowed |
| Environment variables | `JARVIS_*` (`JARVIS_ROOT`, `JARVIS_WEBHOOK_URL`, `JARVIS_SUPERVISOR_*`, `JARVIS_LAUNCHD_PREFIX`, `JARVIS_LEAK_PATTERN`, …) | `ZENO_*` | `ZENO_*` is read first; if unset, `JARVIS_*` is used and a one-time deprecation notice is printed to stderr |
| Built-in Keychain service names | `jarvis-webhook-url`, `jarvis-hook-<id>` defaults | `zeno-*` | Reads try `zeno-*` then fall back to `jarvis-*`; writes only go to `zeno-*`; old entries are never deleted |
| launchd default prefix | `com.jarvis` | `com.zeno` | Only affects launchd deployments without `launchd_prefix` |
| Gemini skill | `integrations/gemini-skill/jarvis-triage` | `zeno-triage` | Packaging command in `integrations/gemini-skill/README.md` |

**Unchanged**: Keychain service and environment variable names you wrote into your own config (e.g. `keychain_service` in `config/sources.json`), the data directory and `state/` files, the desktop appId `com.jarvis.desktop` (changing it would lose macOS permission grants and user data), the pre-rename `jarvisRoot` key in `desktop-config.json` (still read; new saves use `dataRoot`, see below), and console preferences stored in the browser (copied from `jarvis.*` to `zeno.*` on first load).

## Legacy binary symlinks (`legacy_aliases`)

If external MCP clients, launchd plists or your own scripts still point at `backend/target/release/jarvis-*`, enable in `config/runtime.json`:

```json
{ "legacy_aliases": true }
```

(or set `ZENO_LEGACY_ALIASES=1` at build time). After that, every successful `pnpm --dir desktop build:backend` or `node desktop/scripts/install-macos.mjs` creates `jarvis-X -> zeno-X` symlinks in `backend/target/release/` (replacing old build outputs). Remove the key when no longer needed; existing symlinks are not deleted automatically.

## Recommended upgrade steps

1. Point your MCP client at `zeno-mcp` and rename the server to `zeno` (old configs keep working while the symlinks are enabled).
2. Rename `JARVIS_*` to `ZENO_*` in your shell / launchd environment; a deprecation notice means an old name is still in use.
3. Optional: copy Keychain entries to the new names (e.g. `zeno-webhook-url`), verify, then delete the old ones yourself.

## Separate data folder (code / data split)

Zeno now keeps your data (config, todos, inbox snapshots, memory, `state/`) in a **data folder** separate from the code checkout. Existing single-directory installs keep working unchanged: a checkout that already holds `config/domains.json` is still used as the data folder when nothing else is configured.

What changed:

- **Desktop config**: the data folder is stored as `dataRoot` in `desktop-config.json`; the pre-rename `jarvisRoot` key is still read (and `dataRoot` wins when both are set). The tray / menu bar **Data folder…** item shows and switches it.
- **Agent manual**: the runtime operating manual moved from the repository's `CLAUDE.md` (and `docs/zh-CN/CLAUDE.md`) to `templates/root/{en,zh-CN}/CLAUDE.md`. It is now generated into the data folder as a managed `CLAUDE.md` (first line is a `zeno:managed` marker), with `AGENTS.md` / `GEMINI.md` pointers, and refreshed whenever the template changes. The repository `CLAUDE.md` is now a contributor guide. Your `CLAUDE.local.md` stays yours and is never rewritten.
- **Bare commands**: the manual tells agents to run `zeno-sync`, `zeno-status`, `zeno-domains` instead of `backend/target/release/...`; services started by the desktop app or the backend have the binary directory on `PATH`.
- **Setup**: no more `cp config/*.example.json` inside the checkout — use the desktop app's first launch or `zeno-runtime init-root`.

### Moving a single-directory install to `~/ZenoData`

1. Quit the desktop app (tray → Quit) so no service writes while you copy.
2. Copy the data paths from the checkout into the new folder (keep the checkout copy until everything works):

   ```bash
   mkdir -p ~/ZenoData && cd /path/to/checkout
   rsync -a config inbox todos memory briefs state skills/local CLAUDE.local.md ~/ZenoData/ 2>/dev/null
   rm -f ~/ZenoData/config/*.example.* ~/ZenoData/memory/*.example.md
   ```

   (`skills/local` and `briefs` may not exist; that is fine.)
3. Start the desktop app and choose **Data folder…** → `~/ZenoData` (or set `ZENO_ROOT=~/ZenoData` for CLI / launchd use). The folder is initialized with `zeno-runtime init-root`, which only adds what is missing.
4. If you copied an old `CLAUDE.md` (no `zeno:managed` marker on its first line), it stays unmanaged and keeps its old content. Delete it (and any old `AGENTS.md` / `GEMINI.md`) and run `zeno-runtime init-root --root ~/ZenoData` or restart the app to get the managed manual.
5. Once everything works from the new folder, remove the personal files from the checkout (or `git rm --cached` them if they were ever tracked). As long as `config/domains.json` remains in the checkout, a setup without `ZENO_ROOT` / `dataRoot` still treats the checkout as the data folder.
6. Re-point anything that passed `--root <checkout>` (MCP client configs, launchd plists, scripts) at the new folder.

## Briefs and scheduled rhythms removed

The daily brief, the three scheduled rhythms that produced it (morning brief, evening wrap-up, weekly review) and the *Today* view's needs-decision queue (approve / later / reject built from brief items) are gone. Todos, reminders, task sessions and nightly memory consolidation are unchanged; items that need your decision live in each domain's 🔴 todo section.

| Removed | Replacement / note |
| --- | --- |
| MCP tool `zeno_write_brief`, resource `zeno://brief/latest` | None; agents update todos only. Calls fail as unknown tool / resource. |
| `zeno-event-router --mode morning-brief` / `evening-wrapup` / `weekly-review` | `--mode housekeeping`: a deterministic daily job (no AI call) that archives completed todos older than 3 days, proposes recurring-rule hints, runs the weekly memory checkup when `checkup.weekly` is on and syncs the search index. The desktop app runs it daily at 23:00 (log `state/launchd-housekeeping.log`). |
| `schedules.morning_brief` / `evening_wrapup` / `weekly_review` in `config/events.json` | Ignored if present; `/api/schedules` only has `reminders`. You may delete them. |
| `/api/brief`, `/api/brief/decision`, the chat tool `get_brief`, the `brief` memory / search channel | None. |
| Desktop job `rhythms` (`state/launchd-rhythms.log`) | Desktop job `housekeeping`. |

The decision log `state/decisions.json` no longer grows (only brief decisions wrote to it); `zeno_get_decisions` still reads existing entries. `brief_tag` in `config/domains.json` keeps its name and meaning (the domain's tag). Existing `briefs/` folders in your data folder are no longer read or created — delete them yourself when you no longer need them (and `state/launchd-rhythms.log`).

---

# 从 Jarvis 迁移到 Zeno

项目原名 Jarvis，现统一更名为 Zeno。新名字是唯一对外发布的名字；旧名字只作为兼容输入继续被接受，已有部署无需立即改配置。兼容代码集中在 `backend/src/legacy.rs`、`desktop/src/main/legacy.ts`、`web/src/legacy.ts` 与 `desktop/scripts/build-backend.mjs`。

## 改了什么（摘要，完整对照表见上方英文表格）

- 后端程序 `jarvis-*` → `zeno-*`（`zeno-server` 不变），可用 `legacy_aliases` 生成旧名软链。
- MCP 工具 `jarvis_*` → `zeno_*`、资源 `jarvis://` → `zeno://`、服务名 `jarvis` → `zeno`：旧名在 `tools/call`、`resources/read`、`prompts/get` 中继续可用，`tools/list` 只列新名。
- 环境变量 `JARVIS_*` → `ZENO_*`：先读新名，未设置时回退旧名并在 stderr 打印一次弃用提示。
- 内置钥匙串服务名 `jarvis-*` → `zeno-*`：读取先查新名再回退旧名；写入只写新名，从不删除旧条目。
- launchd 默认前缀 `com.jarvis` → `com.zeno`；Gemini Skill `jarvis-triage` → `zeno-triage`。

**不变**：你在配置里自己填写的钥匙串服务名与环境变量名、数据目录与 `state/` 文件、桌面端 appId `com.jarvis.desktop`（改动会丢失 macOS 权限授权与用户数据）、`desktop-config.json` 的旧 `jarvisRoot` 键（仍会读取；新保存写入 `dataRoot`，见下文）、控制台浏览器偏好（首次打开时自动从 `jarvis.*` 复制到 `zeno.*`）。

## 旧程序名软链（`legacy_aliases`）

外部 MCP 客户端、launchd plist 或自写脚本还指向 `backend/target/release/jarvis-*` 时，在 `config/runtime.json` 打开 `{ "legacy_aliases": true }`（或构建时设置 `ZENO_LEGACY_ALIASES=1`）。之后每次成功执行 `pnpm --dir desktop build:backend` 或 `node desktop/scripts/install-macos.mjs`，都会在 `backend/target/release/` 下建立 `jarvis-X -> zeno-X` 软链。不需要时删掉该键即可；已存在的软链不会自动删除。

## 建议的升级步骤

1. 把 MCP 客户端配置里的命令改为 `zeno-mcp`、服务名改为 `zeno`（打开软链时旧配置继续可用）。
2. 把 shell / launchd 环境里的 `JARVIS_*` 改名为 `ZENO_*`；出现弃用提示说明仍有旧名在用。
3. 可选：把钥匙串条目复制到新名字（如 `zeno-webhook-url`），确认可用后再自行删除旧条目。

## 独立数据目录（代码与数据分离）

Zeno 现在把你的数据（配置、待办、收件快照、记忆、`state/`）放在与代码检出目录分开的**数据目录**里。已有的单目录部署无需改动即可继续使用：未另行配置时，已含 `config/domains.json` 的检出目录仍被当作数据目录。

变化：

- **桌面端配置**：数据目录记在 `desktop-config.json` 的 `dataRoot`；改名前的 `jarvisRoot` 键仍会读取（两者都有时以 `dataRoot` 为准）。托盘 / 菜单栏「数据目录…」可查看与切换。
- **Agent 手册**：运行时操作手册从仓库的 `CLAUDE.md`（及 `docs/zh-CN/CLAUDE.md`）移到 `templates/root/{en,zh-CN}/CLAUDE.md`，现在会生成到数据目录，成为托管的 `CLAUDE.md`（首行为 `zeno:managed` 标记），并附带 `AGENTS.md` / `GEMINI.md` 指引，模板变化时自动刷新。仓库里的 `CLAUDE.md` 改为贡献者指南。你的 `CLAUDE.local.md` 依旧归你，永不改写。
- **裸命令**：手册让 agent 直接运行 `zeno-sync`、`zeno-status`、`zeno-domains`，不再写 `backend/target/release/...`；桌面端或后端启动的服务已把程序目录加入 `PATH`。
- **初始化**：不再在检出目录里 `cp config/*.example.json`——用桌面端首次启动或 `zeno-runtime init-root`。

### 把单目录部署迁到 `~/ZenoData`

1. 退出桌面端（托盘 → 退出），避免复制期间有服务写入。
2. 把数据路径从检出目录复制到新目录（在一切正常前保留原副本）：

   ```bash
   mkdir -p ~/ZenoData && cd /path/to/checkout
   rsync -a config inbox todos memory briefs state skills/local CLAUDE.local.md ~/ZenoData/ 2>/dev/null
   rm -f ~/ZenoData/config/*.example.* ~/ZenoData/memory/*.example.md
   ```

   （`skills/local`、`briefs` 不存在也没关系。）
3. 启动桌面端，选择「数据目录…」→ `~/ZenoData`（命令行 / launchd 场景设置 `ZENO_ROOT=~/ZenoData`）。该目录会用 `zeno-runtime init-root` 初始化，只补齐缺失内容。
4. 如果复制过来的是旧 `CLAUDE.md`（首行没有 `zeno:managed` 标记），它会保持非托管、内容不变。删掉它（以及旧的 `AGENTS.md` / `GEMINI.md`），再运行 `zeno-runtime init-root --root ~/ZenoData` 或重启桌面端，即可得到托管版手册。
5. 新目录确认可用后，从检出目录删除个人文件（若曾被 git 跟踪，用 `git rm --cached`）。只要检出目录里还留着 `config/domains.json`，未设置 `ZENO_ROOT` / `dataRoot` 时它仍会被当作数据目录。
6. 把所有传 `--root <检出目录>` 的地方（MCP 客户端配置、launchd plist、脚本）改指新目录。

## 简报与定时节奏已移除

每日简报、生成它的三个定时节奏（晨间简报、晚间复盘、每周复盘）以及「今日聚焦」里基于简报条目的待拍板队列（批准 / 稍后 / 驳回）已全部移除。待办、提醒、任务会话与夜间记忆整理不变；需要你拍板的事项放在各域待办的 🔴 分区。

- MCP 工具 `zeno_write_brief`、资源 `zeno://brief/latest`：移除，无替代；agent 只更新待办，调用会报未知工具 / 资源。
- `zeno-event-router --mode morning-brief` / `evening-wrapup` / `weekly-review`：改为 `--mode housekeeping`——纯确定性的每日整理（不调用 AI）：归档 3 天前已完成的待办、提出周期规则建议、开启 `checkup.weekly` 时每周记忆体检、同步搜索索引。桌面端每天 23:00 运行（日志 `state/launchd-housekeeping.log`）。
- `config/events.json` 中的 `schedules.morning_brief` / `evening_wrapup` / `weekly_review`：保留也会被忽略，`/api/schedules` 只剩 `reminders`，可自行删除。
- `/api/brief`、`/api/brief/decision`、对话工具 `get_brief`、记忆 / 搜索的 `brief` 渠道：移除。
- 桌面端任务 `rhythms`（`state/launchd-rhythms.log`）→ 桌面端任务 `housekeeping`。

拍板记录 `state/decisions.json` 不再增长（此前只有简报拍板写入）；`zeno_get_decisions` 仍可读取旧记录。`config/domains.json` 的 `brief_tag` 字段名与含义不变（域标签）。数据目录中已有的 `briefs/` 不再被读取或创建，不需要时可自行删除（`state/launchd-rhythms.log` 同理）。
