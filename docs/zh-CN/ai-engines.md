# AI 引擎与事件路由

[English](../ai-engines.md)

Zeno 本身不「思考」：采集、预筛、提醒与渲染都是确定性的 Rust 代码。只有出现新信号时才唤醒 AI 引擎，AI 通过本地 `zeno-mcp` 工作。

## 引擎模式（`config/brain.json`）

也可在「设置 → AI 引擎」编辑。

- **本地 CLI（推荐）**：直接无头调用本机已登录的 `claude` / `codex` / `agy` / `opencode` 或自定义 CLI，自动挂载本地 `zeno-mcp` 并限定单域范围，不依赖外部调度平台或中继服务；支持本地合并窗口防抖与安全分拣权限（`triage_safe`：只读文件 + MCP 工具，禁用 Shell）。
- **通用 Webhook（可选）**：将事件 POST 至自定义 Webhook（URL 存于钥匙串 `zeno-webhook-url` 或 `ZENO_WEBHOOK_URL`）。
- **Fast Brain（可选）**：HTTP 模型接口（OpenAI 兼容、Anthropic、Gemini 或 Ollama），用于「问 Zeno」，开启后也可作为文本类单发任务的兜底。
- **暂停**：不自动分拣。

## 事件路由

`backend/target/release/zeno-event-router --mode <mode>` 按 `config/brain.json` 唤醒 AI。模式：`watch`、`feishu-stream`、`feishu-bot`、`catchup`、`prescreen`、`health`、`reminders`、`morning-brief`、`evening-wrapup`、`weekly-review`、`memory-dream`、`verify-worker`。

- `--mode prescreen --dry-run` 只做本地采集与判定、不调用 AI，可用于预览。
- 预筛是 0-Token 的：本地规则判断新消息是否值得一次 AI 运行（如通过 `config/events.json` 的 `triage_prescreen.self_aliases` 识别 @你，或微信消息的 `at_me`），命中才唤醒引擎。
- 桌面端（或 launchd）按计划运行这些模式，见 [background-services.md](background-services.md)。

## 沙箱单发

夜间记忆整理、记忆评测、隔离回复拟稿、单域单发分拣，以及编码闭环的独立验收（`coding_loop.reviewer.engine: "readonly"`，旧值 `agy_readonly` 仍可用但要求 agy）都走**沙箱单发**（无历史、无多余工具的一次性调用）。引擎按顺序选择：当前配置的本地 CLI（支持时）→ Fast Brain（仅文本类，且需在 Fast Brain 设置中开启「单发兜底」`allow_oneshot_fallback`，默认关闭，因为会把私人记忆发往 HTTP API）→ 不支持（记忆整理只做体检）。

| 功能 | Claude Code | Antigravity (agy) | Codex CLI | OpenCode / 自定义 | Fast Brain 兜底 |
| --- | --- | --- | --- | --- | --- |
| 记忆整理 / 记忆评测 / 回复拟稿 | ✅ 无工具 | ✅ 无工具 | ✅ 关闭命令工具 | ❌ | ✅（需开启） |
| 单域单发分拣 | ✅（不复用会话） | ✅（复用当日会话） | ✅（不复用会话） | ❌（走完整巡检） | ❌ |
| 编码闭环独立验收（只读） | ✅ 仅工作树内只读，密钥路径拒绝 | ✅ 仅工作树内只读 | ⚠️ 只读沙箱 Shell，可读整盘 | ❌ | ❌ |

- **Claude**：文本类 `--tools ""`、不加载任何设置来源与 MCP、`dontAsk`，在每次新建并随后删除的空私有目录中运行；只读验收仅 `Read,Glob,Grep`（支持时加 `--restricted`），不使用 `--allowedTools` / `--dangerously-*`。
- **Codex**：`-s read-only`、`--ephemeral`，逐个关闭用户配置里的 MCP 服务器以及 plugins / apps / hooks / 联网搜索；文本类再关闭 `shell_tool` / `unified_exec`（无法关闭时拒绝运行）。只读验收保留只读沙箱 Shell，**能读取整块磁盘**，隔离弱于 agy / Claude。未使用 `--ignore-user-config`，因为它会丢掉自定义模型提供方配置。
- **推荐 Claude Code 或 agy**；`brain.json` 的 `extra_args` 只在 agy 的分拣 / 拟稿单发中保留，其余沙箱单发一律丢弃。
