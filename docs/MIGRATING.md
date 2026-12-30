# Migrating from Jarvis to Zeno

[English](#migrating-from-jarvis-to-zeno) | [简体中文](#从-jarvis-迁移到-zeno)

The project was formerly called Jarvis and is now Zeno. The new name is the only published name; the old names are still accepted as compatibility inputs, so existing deployments don't need to change their configuration right away. Compatibility code lives in `backend/src/base/legacy.rs`, `desktop/src/main/legacy.ts`, `web/src/legacy.ts` and `desktop/scripts/build-backend.mjs`.

> This file is the only document that names the former project; `scripts/check-guardrails.mjs` enforces that.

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

- **Desktop config**: the data folder is stored as `dataRoot` in `desktop-config.json`; the pre-rename `jarvisRoot` key is still read (and `dataRoot` wins when both are set). The tray / menu bar **More → Data folder…** item shows and switches it.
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

   (`skills/local` and `briefs` may not exist; that is fine. Step 1 matters: conversations are a database in `state/`, and a copy taken while Zeno runs can be unusable.)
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

## Default space memory joins the global layer

The default space (usually `personal`) no longer keeps its own `memory/domains/<id>.md`: its facts, people and projects belong to the global layer (`memory/MEMORY.md`, `memory/people/`, `memory/projects/`), and its nightly dream proposes there. The other workspaces keep `memory/domains/<id>.md`.

The old files of the default space (`memory/domains/<default>.md`, its `memory/domains/<default>/people|projects/` pages and `memory/archive/<default>.md`) are no longer read. `zeno-server` merges them automatically when it starts (look for `settings migration: memory:` lines in its log; they carry counts only) and then deletes them; every touched or removed file is backed up first to `state/backups/memory-merge-pool-<time>/` (same relative paths). Running it again changes nothing.

Facts join `MEMORY.md` under the same section (lines already there, or nearly the same, are skipped), pages move to `memory/people|projects/` (merged into a page with the same name), and archived lines go to the global archive `memory/archive/global.md`.

If the merge cannot run (e.g. `config/domains.json` is not valid JSON), nothing is written: the server logs a warning at every start, the memory checkup (once the registry loads) shows "Legacy pool memory not read", and the old lines stay where they are until you fix the cause and merge. Pending memory proposals made for the old default-space file (scope = the default space, target `domain_memory`) are rewritten into global `memory` proposals at the same time (original backed up to `state/backups/evolution-<id>-<time>.json`).

To preview or run it by hand (the preview shows counts, then the diffs):

```bash
zeno-runtime memory-merge-pool            # preview
zeno-runtime memory-merge-pool --apply
```

Rollback: copy the files from `state/backups/memory-merge-pool-<time>/` back **and** go back to the old binaries (the new version would merge them again at the next start).

## `config/sources.json` uses connections only

`config/sources.json` now has a single shape: `{"version": 2, "connections": [...], "wechat": {...}}`. The old `domains.<domain>.<kind>` layout is no longer read; until the file is converted, sync, real-time events and the console report an error instead of running without sources, and the console refuses to save.

`zeno-server` converts the file automatically when it starts (look for `settings migration:` lines in its log). Each section becomes the primary connection `<domain>-<kind>` of that domain, so source keys, snapshot directories, sync cursors in `state/sync_status.json` and Keychain / env credential names stay exactly the same; nothing is renamed. Every collector setting, `wechat`, `schedule_hint` and any other top-level key is copied verbatim. The original goes to `state/backups/sources-v2-<time>/sources.json`. Running it again changes nothing. A sync or real-time job that runs before the server has converted the file reports the error once; the desktop app restarts the real-time services and re-checks the WeCom stream every 30 seconds, so they pick up the converted file on their own.

To preview or run it by hand (the dry run lists connection ids, kinds, workspaces and enabled flags, never config values):

```bash
zeno-runtime migrate-sources            # preview
zeno-runtime migrate-sources --apply
```

It stops without writing when a section names a domain missing from `config/domains.json`, two sections name the same domain, or a collector kind is unknown: fix that by hand, then run it again.

Rollback: older versions cannot read a converted file. Restore `state/backups/sources-v2-<time>/sources.json` to `config/sources.json` **and** go back to the old binaries (restoring only the file makes the new version refuse it again; it would migrate it again at the next start).

## Local repositories and Feishu real-time events belong to their workspace

Two settings that used to name a workspace from outside moved into it. Neither old format is read any more.

- **`config/projects.yaml` → `config/repos.json`**: `{"version": 1, "repos": [{"workspace", "name", "path", "keywords", "cnb_repo", "edit_mode", "verify"}]}`. Every entry keeps its fields; comments are not carried over (they stay in the backup). Until the file is converted, everything that needs the repository list reports an error instead of running without it, so no repository silently goes missing.
- **`feishu_streams` in `config/events.json` → `streams` of the Feishu connection** in `config/sources.json`. Workspace and `lark-cli` profile now come from the connection. Each entry goes to the Feishu connection of its workspace with the same profile, else to the only Feishu connection with that profile. A disabled entry without one is dropped; an enabled one stays in `events.json`, is **no longer received**, and is named in a warning at every start until you add it to a connection and delete it there.

`zeno-server` does both when it starts (look for `settings migration:` lines in its log; they carry counts, workspace and connection ids and event keys only). Every changed file is backed up first in `state/backups/`: `projects.yaml-<time>.json` (the original text), `sources-<time>.json`, `events-<time>.json`. Running it again changes nothing. To preview or run it by hand:

```bash
zeno-runtime migrate-bindings            # preview
zeno-runtime migrate-bindings --apply
```

The repository part stops without writing when both files exist (only `repos.json` is read; delete `projects.yaml` once you have checked it) or a path is not absolute. Keys that name no workspace and entries without a `path` never had an effect; they are left out with a warning.

`feishu-events` now picks up configuration changes by itself, so it no longer needs a restart after a change.

Rollback: restore the backups as `config/projects.yaml`, `config/sources.json` and `config/events.json`, delete `config/repos.json`, **and** go back to the old binaries.

## WeChat privacy rules in `config/wechat_policy.json`

The privacy rules (blacklist, @me-only chats, redaction, ignored chats) were in `config/wxvault3.json`, or in the file named by `wechat.wxvault3.config_file` in `config/sources.json`. They are now always in `config/wechat_policy.json`, and the `wechat.wxvault3` section is gone: a save that contains it is refused.

`zeno-server` moves them when it starts, or `zeno-sync` when it runs first. The files are backed up in `state/backups/wechat-policy-<time>/`, only the rules are copied, and the old file is removed if it is in the `config/` folder; one elsewhere stays where it is. Until this is done, everything that applies the rules reports an error, so your blacklist is never replaced by the defaults. It stops without changing anything when the old file cannot be read or `config_file` names a file that does not exist: repair or restore the file, then restart Zeno. To preview or run it by hand:

```bash
zeno-runtime migrate-wechat-policy            # preview
zeno-runtime migrate-wechat-policy --apply
```

Zeno itself no longer reads WeChat's own data. Messages come from a [collector plugin](configuration.md#collector-plugin-wechatplugin) or the queue folder; the `--backfill-*` options of `zeno-sync` are gone.

Rollback: restore the backups `old-policy.json` (as `config/wxvault3.json` or your own path) and `sources.json` (as `config/sources.json`) **and** go back to the old binaries.

## Todo ids after `#tag` labels

A todo without an explicit `id:` or a source id gets its id from a hash of its title. Since `#tag` labels arrived, tags are left out of that hash; before, tag-like text in a title (`#fff`, `讨论 #周会`) was part of it, so such a todo got a new id on upgrade and its task session, cards, task groups or drafts still named the old one.

`zeno-server` repairs this when it starts (look for `settings migration: todo ids:` lines in its log; they carry counts only): for each such todo whose old id is still referenced under `state/` and whose new id is not, it appends `` `id:<old id>` `` to the task line, so the todo keeps its old id from then on. Todos tagged after the upgrade (their state already uses the new id) are left alone. Changed todo files are backed up first to `state/backups/todo-ids-pin-<time>/<domain>.md`. Running it again changes nothing. When the old id now belongs to another line of the same file (a todo whose title differs only by tags, above it), the log says at every start how many todos could not be repaired; fix those by hand (give one of them an explicit `id:`). The dry run also counts the changed ids it left alone (old id unreferenced, new id already in use, old id held explicitly by another line).

```bash
zeno-runtime todo-ids-pin            # preview (line numbers and ids, never todo text)
zeno-runtime todo-ids-pin --apply
```

## Conversations live in one database

Ask Zeno chats, the work Zeno sent off from them, and task sessions are stored in `state/zeno.db`. The files used before (`state/chat_sessions/*.json`, `state/chat/main-*.jsonl` and `meta.json`, `messages.jsonl`, `events.jsonl` below `state/runner_sessions/<id>/`) are no longer read.

The first Zeno process that starts moves them: it stores all of them in one step, compares every conversation with its file, and only then deletes the files. **The old files are not backed up** and cannot be brought back except with the export below. A task that an older Zeno process still runs is asked to stop first. If a file is damaged, the disk is nearly full (three times the size of the old files must be free) or anything differs, nothing is moved or deleted; the chat and task pages show **数据升级失败** with the file name, and the rest of Zeno works. Repair or remove that file and restart Zeno.

- **Copying or backing up the data folder: quit Zeno first.** While it runs, recent messages may be in `state/zeno.db-wal`, so a copy of `state/zeno.db` alone can miss them or be unusable. Zeno makes no backup of its own.
- **Reading one conversation:** `zeno-runtime sessions-export --id <id> [--to <new file>]` prints it as JSON.

Rollback: older versions do not see the database. Quit Zeno and export everything in the old layout, messages written since included:

```bash
zeno-runtime sessions-export --legacy --to ~/zeno-export   # a new or empty folder outside the data folder
```

Move `state/zeno.db`, `state/zeno.db-wal` and `state/zeno.db-shm` out of the data folder, copy `~/zeno-export/state/` into its `state/`, and install the old version.

## Workspaces are no longer isolated from each other

A workspace now only says what something belongs to. The `isolation` setting (`strict` / `normal`) and the keyword check for drafts and memories (`config/domain_guard.json`) are gone. Ask Zeno and to-do sessions look in the owning workspace first and may read and work in the others; a repository may be listed in several workspaces, their Obsidian folders may overlap, and any workspace can be merged into any other. Unchanged: every external write needs your confirmation, and background triage and conversations started by an inbound webhook handle one workspace at a time.

`zeno-server` does this when it starts (look for `settings migration:` lines in its log):

- It removes `isolation` from every entry in `config/domains.json` and deletes `config/domain_guard.json`. Both are backed up first as `state/backups/domains-<time>.json` and `state/backups/domain_guard-<time>.json`. Running it again changes nothing.
- If your default workspace was `strict`, its separate memory joins the global memory, as described in [Default space memory joins the global layer](#default-space-memory-joins-the-global-layer).

`zeno-domains merge` no longer has `--allow-strict`. In `POST /api/config/merge`, `allow_strict`, `strict`, `visibility` and the error `confirm_required` are gone.

Rollback: restore the backups as `config/domains.json` and `config/domain_guard.json`, and the memory files if they were merged, **and** go back to the old binaries.

# 从 Jarvis 迁移到 Zeno

项目原名 Jarvis，现统一更名为 Zeno。新名字是唯一对外发布的名字；旧名字只作为兼容输入继续被接受，已有部署无需立即改配置。兼容代码集中在 `backend/src/base/legacy.rs`、`desktop/src/main/legacy.ts`、`web/src/legacy.ts` 与 `desktop/scripts/build-backend.mjs`。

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

   （`skills/local`、`briefs` 不存在也没关系。第 1 步不能省：会话存在 `state/` 下的数据库里，Zeno 运行时复制出来的可能无法使用。）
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

## 默认空间记忆并入全局层

默认空间（通常为 `personal`）不再单独维护 `memory/domains/<id>.md`：其事实、人物、项目统一归入全局层（`memory/MEMORY.md`、`memory/people/`、`memory/projects/`），夜间整理也向全局出提案；其他工作区仍保留 `memory/domains/<id>.md`。

默认空间的旧文件（`memory/domains/<默认域>.md`、其 `memory/domains/<默认域>/people|projects/` 实体页以及 `memory/archive/<默认域>.md`）不再被读取。`zeno-server` 启动时自动合并并删除它们（日志中以 `settings migration: memory:` 开头的行，只含计数）；所有被改动或删除的文件先备份到 `state/backups/memory-merge-pool-<时间>/`（相对路径不变）。重复执行不会再改动任何内容。

事实并入 `MEMORY.md` 的同名小节（已有或近似重复的行跳过），实体页移到 `memory/people|projects/`（同名页合并），归档行进入全局归档 `memory/archive/global.md`。

如果合并无法运行（例如 `config/domains.json` 不是合法 JSON），不会写入任何文件：服务器每次启动都会在日志中给出警告，记忆体检（域配置可读取时）显示"主池旧记忆未读取（待合并）"，旧内容保持原样，直到修复原因并完成合并。同时，针对旧默认空间文件的待审批记忆提议（scope 为默认空间、target 为 `domain_memory`）会改写为全局 `memory` 提议（原文件备份到 `state/backups/evolution-<id>-<时间>.json`）。

手动预演或执行（预演先列出计数，再给出差异）：

```bash
zeno-runtime memory-merge-pool            # 预演
zeno-runtime memory-merge-pool --apply
```

回滚：把 `state/backups/memory-merge-pool-<时间>/` 中的文件复制回原位，**并**换回旧版程序（新版本会在下次启动时再次合并）。

## `config/sources.json` 只用 connections 格式

`config/sources.json` 现在只有一种格式：`{"version": 2, "connections": [...], "wechat": {...}}`。旧的 `domains.<域>.<类型>` 格式不再被读取；文件转换之前，同步、实时事件与控制台都会报错（而不是当作没有数据源继续运行），控制台也拒绝保存。

`zeno-server` 启动时会自动转换（日志里的 `settings migration:` 行）。每个分区变成该域的主连接 `<域>-<类型>`，因此 source key、快照目录、`state/sync_status.json` 里的同步游标以及 Keychain / 环境变量凭据名都完全不变，不改任何名字。每个采集器的设置、`wechat`、`schedule_hint` 及其他顶层键原样保留。原文件备份到 `state/backups/sources-v2-<时间>/sources.json`。重复执行不会再改动。在服务端完成转换之前运行的同步或实时任务会报一次错；桌面应用会自动重启实时服务，并每 30 秒重新检查企业微信长连接，转换后它们会自行恢复。

手动预演或执行（预演只列出连接 id、类型、工作区与是否启用，从不打印配置值）：

```bash
zeno-runtime migrate-sources            # 预演
zeno-runtime migrate-sources --apply
```

若某个分区引用了 `config/domains.json` 里没有的域、两个分区指向同一个域，或采集器类型未知，转换会中止且不写入：手动修好后再执行。

回滚：旧版本读不了转换后的文件。请把 `state/backups/sources-v2-<时间>/sources.json` 恢复为 `config/sources.json`，**并且**换回旧版程序（只恢复文件的话，新版会再次拒绝它，并在下次启动时重新转换）。

## 本地仓库与飞书实时事件归入各自的工作区

两项原先在别处引用工作区的设置移到了工作区自己名下，旧格式都不再被读取。

- **`config/projects.yaml` → `config/repos.json`**：`{"version": 1, "repos": [{"workspace", "name", "path", "keywords", "cnb_repo", "edit_mode", "verify"}]}`。每个条目的字段都保留；注释不会带过来（留在备份里）。转换之前，凡是需要仓库列表的功能都会报错，而不是当作没有仓库继续运行，因此不会有仓库悄悄丢失。
- **`config/events.json` 的 `feishu_streams` → `config/sources.json` 飞书连接的 `streams`**。工作区与 `lark-cli` profile 由连接决定。每个条目归入同一工作区、同一 profile 的飞书连接，否则归入唯一使用该 profile 的飞书连接。没有对应连接时：停用的条目丢弃；启用的条目留在 `events.json`，但**不再接收**，每次启动都会告警，直到你把它加到某个连接并从该文件删除。

`zeno-server` 启动时自动完成（日志里的 `settings migration:` 行，只含计数、工作区与连接 id、事件类型）。每个被改动的文件都先备份到 `state/backups/`：`projects.yaml-<时间>.json`（原文）、`sources-<时间>.json`、`events-<时间>.json`。重复执行不会再改动。手动预演或执行：

```bash
zeno-runtime migrate-bindings            # 预演
zeno-runtime migrate-bindings --apply
```

两个仓库文件同时存在（只有 `repos.json` 会被读取，核对后删除 `projects.yaml`），或某个路径不是绝对路径时，仓库部分会中止且不写入。不对应任何工作区的键、没有 `path` 的条目原本就不生效，会略过并告警。

`feishu-events` 现在会自行识别配置变更，改动后无需再重启。

回滚：把备份恢复为 `config/projects.yaml`、`config/sources.json`、`config/events.json`，删除 `config/repos.json`，**并且**换回旧版程序。

## 微信隐私规则移到 `config/wechat_policy.json`

隐私规则（黑名单、仅 @我、脱敏、忽略的会话）原来在 `config/wxvault3.json`，或 `config/sources.json` 中 `wechat.wxvault3.config_file` 指定的文件里。现在固定放在 `config/wechat_policy.json`，`wechat.wxvault3` 段不再存在，保存时带上它会被拒绝。

`zeno-server` 启动时自动搬移；如果 `zeno-sync` 先运行，则由它来做。文件先备份到 `state/backups/wechat-policy-<时间>/`，只复制规则本身；旧文件在 `config/` 里就删除，在别处则保留原样。搬完之前，所有要用到规则的地方都会报错，因此黑名单不会被默认值代替。旧文件无法读取，或 `config_file` 指向的文件不存在时，不做任何修改就停下：请修复或放回该文件，再重启 Zeno。手动预览或执行：

```bash
zeno-runtime migrate-wechat-policy            # 预览
zeno-runtime migrate-wechat-policy --apply
```

Zeno 本身不再读取微信的数据。消息来自[采集插件](zh-CN/configuration.md#采集插件wechatplugin)或队列目录；`zeno-sync` 的 `--backfill-*` 选项已移除。

回退：把备份中的 `old-policy.json`（放回 `config/wxvault3.json` 或你自己的路径）和 `sources.json`（放回 `config/sources.json`）还原，**并**换回旧版程序。

## `#标签` 之后的待办 id

没有显式 `id:`、也没有来源 id 的待办，id 由标题哈希而来。引入 `#标签` 后，哈希不再包含标签；而以前标题里形似标签的文字（`#fff`、`讨论 #周会`）也算在内，因此这类待办升级后 id 变了，它的任务会话、卡片、任务组或草稿仍指向旧 id。

`zeno-server` 启动时自动修复（日志中以 `settings migration: todo ids:` 开头的行，只含计数）：对旧 id 仍被 `state/` 引用、而新 id 没有被引用的这类待办，在任务行末尾追加 `` `id:<旧 id>` ``，此后它一直使用旧 id。升级后才打上标签的待办（状态已使用新 id）保持不变。改动的待办文件先备份到 `state/backups/todo-ids-pin-<时间>/<域>.md`。重复执行不会再改动任何内容。若旧 id 现在属于同一文件的另一行（它上方只差标签的同名待办），每次启动时日志都会给出无法修复的条数，需要手动处理（给其中一条加显式 `id:`）。预演还会统计未改动的变更 id（旧 id 无引用、新 id 已在用、旧 id 已被另一行显式占用）。

```bash
zeno-runtime todo-ids-pin            # 预演（只列行号和 id，不含待办内容）
zeno-runtime todo-ids-pin --apply
```

## 会话存进一个数据库

问 Zeno 的对话、Zeno 从对话里派出的活和任务会话，现在都存在 `state/zeno.db`。以前的文件（`state/chat_sessions/*.json`、`state/chat/main-*.jsonl`，以及 `state/runner_sessions/<id>/` 下的 `meta.json`、`messages.jsonl`、`events.jsonl`）不再被读取。

第一个启动的 Zeno 进程会自动迁移：一次存入全部会话，逐个与原文件核对，全部一致后才删除原文件。**原文件不另外备份**，之后只能用下面的导出命令还原。旧版本进程仍在运行的任务会先被要求停止。如果有文件损坏、磁盘空间不足（剩余空间至少要有旧文件的 3 倍）或核对不一致，就什么都不迁移、也不删除；聊天和任务页面会显示「数据升级失败」和文件名，其他功能照常。修复或移走该文件后重启 Zeno 即可。

- **复制或备份数据目录前，先退出 Zeno。** 运行时最近的消息可能还在 `state/zeno.db-wal` 里，只复制 `state/zeno.db` 可能缺消息或无法使用。Zeno 自己不做备份。
- **查看单个会话：** `zeno-runtime sessions-export --id <id> [--to <新文件>]` 输出 JSON。

回滚：旧版本看不到数据库。先退出 Zeno，按旧格式导出全部会话，升级后的新消息也在内：

```bash
zeno-runtime sessions-export --legacy --to ~/zeno-export   # 数据目录之外的新目录或空目录
```

把 `state/zeno.db`、`state/zeno.db-wal`、`state/zeno.db-shm` 移出数据目录，把 `~/zeno-export/state/` 的内容复制到数据目录的 `state/`，再装回旧版本。

## 工作区之间不再隔离

工作区现在只表示归属。`isolation` 设置（`strict` / `normal`）和草稿、记忆的关键词检查（`config/domain_guard.json`）都已移除。问 Zeno 与待办会话先看所属的工作区，需要时可以查阅和处理其他工作区；同一个仓库可以登记在多个工作区，各工作区的 Obsidian 目录可以重叠，任何工作区都可以并入另一个工作区。不变的是：每次对外写操作都要你确认；后台分拣和外部 Webhook 发起的对话每次只处理一个工作区。

`zeno-server` 启动时自动完成（见日志里的 `settings migration:` 行）：

- 从 `config/domains.json` 的每个条目中移除 `isolation`，并删除 `config/domain_guard.json`。两者都先备份为 `state/backups/domains-<时间>.json` 和 `state/backups/domain_guard-<时间>.json`。重复执行不会再改动。
- 如果默认工作区原来是 `strict`，它单独的记忆会并入全局记忆，见[默认空间记忆并入全局层](#默认空间记忆并入全局层)。

`zeno-domains merge` 不再有 `--allow-strict`；`POST /api/config/merge` 不再有 `allow_strict`、`strict`、`visibility` 和错误码 `confirm_required`。

回滚：把备份恢复为 `config/domains.json` 和 `config/domain_guard.json`，记忆已合并的话一并恢复，**并**换回旧版程序。
