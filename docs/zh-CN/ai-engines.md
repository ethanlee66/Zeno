# AI 引擎与事件路由

[English](../ai-engines.md)

Zeno 本身不「思考」：采集、消息检查、提醒与渲染都是确定性的 Rust 代码。只有出现新信号时才唤醒 AI 引擎，AI 通过本地 `zeno-mcp` 工作。

## 引擎模式（`config/brain.json`）

也可在「设置 → AI 引擎」编辑。

- **本地 CLI（推荐）**：直接无头调用本机已登录的 `claude` / `codex` / `agy` / `opencode` 或自定义 CLI，自动挂载本地 `zeno-mcp` 并限定单域范围，不依赖外部调度平台或中继服务；支持本地合并窗口防抖。`claude`、`codex` 和 `agy` 的后台分拣固定为只读文件 + MCP 工具；OpenCode 与自定义 CLI 按它们自己的权限设置运行。
- **通用 Webhook（可选）**：将事件 POST 至自定义 Webhook（URL 存于钥匙串 `zeno-webhook-url` 或 `ZENO_WEBHOOK_URL`）。
- **Fast Brain（可选）**：HTTP 模型接口（OpenAI 兼容、Anthropic、Gemini 或 Ollama），用于「问 Zeno」，开启后也可作为文本类单发任务的兜底。
- **暂停**：不自动分拣。

## 在 Zeno 里下载并登录

欢迎向导和**设置 → AI 引擎**可以直接装好 `claude`、`codex` 和 `agy`（`backend/src/setup/brain_api/connect.rs`），点击后才会开始。

- **下载**：运行各厂商文档给出的安装命令（`https://claude.ai/install`、`https://chatgpt.com/codex/install`、`https://antigravity.google/cli/install`，后缀为 `.sh`，Windows 上为 `.ps1`）。只为当前用户安装，厂商的安装程序可能会把所在目录加进终端的 `PATH`。Codex、Antigravity 和 Claude 的桌面版不能代替 CLI。
- **登录**：运行 CLI 自带的登录命令，在运行 Zeno 的电脑上打开浏览器。凭据由 CLI 保存，Zeno 不经手。
- 两步都使用 Zeno 里设置的[代理](configuration.md)，没有设置时使用系统代理。网络较慢时下载会比较久，可以取消。

## 事件路由

`backend/target/release/zeno-event-router --mode <mode>` 按 `config/brain.json` 唤醒 AI。模式：`tick`、`feishu-stream`、`feishu-bot`、`catchup`、`prescreen`、`health`、`reminders`、`housekeeping`（纯确定性，不调用 AI）、`memory-dream`、`verify-worker`。

- `--mode prescreen --dry-run` 只做本地采集与判定、不调用 AI，可用于预览。
- `--mode tick` 是桌面端每 30 秒运行一次的新消息分拣；`--mode prescreen` 是手动「立即运行」。时间规则见 [background-services.md](background-services.md#新消息分拣)。
- 检查本身是 0-Token 的：本地规则判断新消息是否值得一次 AI 运行（如通过 `config/events.json` 的 `triage_prescreen.self_aliases` 识别 @你，或微信消息的 `at_me`），命中才唤醒引擎。
- 桌面端（或 launchd）按计划运行这些模式，见 [background-services.md](background-services.md)。

## 沙箱单发

夜间记忆整理、记忆评测、回复拟稿、单域单发分拣都走**沙箱单发**（无多余工具的一次性调用；除分拣外也没有历史，见下）。引擎按顺序选择：当前配置的本地 CLI（支持时）→ Fast Brain（仅文本类，且需在 Fast Brain 设置中开启「单发兜底」`allow_oneshot_fallback`，默认关闭，因为会把私人记忆发往 HTTP API）→ 不支持（记忆整理只做体检）。

| 功能 | Claude Code | Antigravity (agy) | Codex CLI | OpenCode / 自定义 | Fast Brain 兜底 |
| --- | --- | --- | --- | --- | --- |
| 记忆整理 / 记忆评测 / 回复拟稿 | ✅ 无工具 | ✅ 无工具 | ✅ 关闭命令工具 | ❌ | ✅（需开启） |
| 单域单发分拣 | ✅（续用当日会话） | ✅（续用当日会话） | ✅（续用当日会话） | ❌（走完整巡检，每次新开） | ✅ 主引擎失败后顶上，每次新开 |

- **分拣会话**：同一工作区当天的分拣续用同一个会话，最多 12 轮，规则和前面的消息可以走模型服务商的缓存。每轮只补发这个会话还没见过的记忆；规则或偏好有变化、已发过的记忆被修改或删除，或者换了引擎、模型、强度时，重开会话。这些会话和其他会话一样，保存在 CLI 自己的历史目录里。在 `config/brain.json` 里设 `"triage_reuse_session": false`，则每次新开且不保留。
- **Fast Brain 分拣**：开启「主引擎失败时自动降级兜底」后，失败的分拣会在 Fast Brain 上按同样的规则重做，会新增、更新和关闭待办。如果仍然失败，消息留到下次处理。只有同时开启「单发兜底」，才会带上你的记忆。
- **Claude**：文本类 `--tools ""`、不加载任何设置来源与 MCP、`dontAsk`，在每次新建并随后删除的空私有目录中运行；不使用 `--allowedTools` / `--dangerously-*`。
- **Codex**：`-s read-only`、`--ephemeral`，逐个关闭用户配置里的 MCP 服务器以及 plugins / apps / hooks / 联网搜索；文本类再关闭 `shell_tool` / `unified_exec`（无法关闭时拒绝运行）。未使用 `--ignore-user-config`，因为它会丢掉自定义模型提供方配置。
- 编码闭环不再调用模型审查完成的工作（零上下文独立验收已于 2026-12-15 移除，见 [coding-loop 设计](../design/coding-loop.md)），`coding_loop.reviewer` 会被忽略。
- **推荐 Claude Code 或 agy**；`brain.json` 的 `extra_args` 只在 agy 的分拣 / 拟稿单发中保留，其余沙箱单发一律丢弃。
