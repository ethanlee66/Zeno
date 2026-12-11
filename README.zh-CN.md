# Zeno — 本地优先的个人 AI 智核

[English](README.md) | **简体中文**

Zeno 把飞书、GitLab、GitHub、CNB、钉钉、IMAP / Exchange 邮件、本地代码仓库，以及你投递到队列目录的微信消息统一采集到本机，按**严格隔离的「域」**（如 工作 / 副业 / 个人）分开存放，生成 Markdown 待办与结构化每日简报，再交给你选择的 AI 引擎（Claude Code、Codex、Antigravity、OpenCode，或 HTTP「Fast Brain」）经本地 MCP 分拣。**所有对外写操作——发消息、创建或合并 PR、改线上配置——都必须由你明确拍板。**

<!-- TODO: 在 docs/assets/console-today.png 放一张控制台截图并在此引用。 -->

## 功能

- **本地文件即数据源**：`todos/*.md`、`briefs/*.md`、`inbox/`、`state/`；除了你配置的 AI 引擎调用，数据不出本机。
- **可配置的域**，严格隔离：每个域独立的收件目录、待办文件与采集器；MCP 工具拒绝跨域或不带域的请求。
- **只读采集器**：飞书（经 `lark-cli`）、GitLab、GitHub、CNB、钉钉、邮件（IMAP 与 Exchange EWS）、本地 Git 动态、微信队列投递（JSON / JSONL / Markdown / TXT 文件）。
- **每日简报**（定调、核心判断、待拍板队列、知情、风险雷达、时间轴、工程脉搏），由结构化 JSON 渲染。
- **人在回路**：在控制台「今日聚焦」里批准 / 驳回 / 稍后；批准只放行本地、只读的预处理，对外动作还要再次确认。
- **React 控制台**（`http://127.0.0.1:3721`），「设置」里可编辑域、数据源、AI 引擎与后台服务；界面支持简体中文 / English。
- **问 Zeno**：跨所有域的私人对话，风险操作逐项弹出审批卡片。
- **事件驱动分拣**：0-Token 预筛、文件 Watch 与飞书事件流，只在有新信号时唤醒 AI。
- **可选增强**：按 `due:` 弹提醒、长期记忆与夜间整理、自动起草 [T3 Code](https://t3.codes) 开发卡片、验证优先编码闭环。
- **macOS 桌面端**（Electron 托盘应用）托管全部后台服务。

平台支持：**macOS 优先**（桌面端、Keychain、系统日历、PDFKit）；**Linux 实验性**，仅后端 / 命令行 / Web 控制台（Token 走环境变量，PDF 附件需 poppler 的 `pdftotext`，无桌面端与系统日历）；**Windows 不支持**。

## 零集成也能用

不接任何外部服务也能直接上手：

- **控制台**：按域浏览、编辑待办，键盘驱动的「今日聚焦」。
- **待办**：普通 Markdown 文件，也可手动编辑（格式见 [`todos/README.md`](todos/README.md)）。
- **快速新增**：在控制台按 `N`。
- **队列投递**：把任意文本存成 `inbox/wechat/queue/` 下的文件（如 `pbpaste > inbox/wechat/queue/客户群.md`），见 [`inbox/wechat/README.md`](inbox/wechat/README.md)。
- **问 Zeno**：只需本机已登录的 Claude Code 或 Antigravity CLI，或一个 Fast Brain HTTP 接口。
- **简报**：AI 引擎通过 MCP 工具 `zeno_write_brief`，根据收件箱与待办生成。

## 快速开始

需要 macOS 或 Linux、Rust ≥ 1.89（见 `backend/Cargo.toml`；已验证版本固定在 `rust-toolchain.toml`）、Node.js ≥ 20 与 pnpm（`corepack enable`）；启用飞书时还需 `lark-cli`。

```bash
git clone <repo-url> zeno && cd zeno
./scripts/bootstrap.sh                          # 检查工具链并构建后端与控制台（可加 --skip-web、--demo）
backend/target/release/zeno-server --demo       # 用虚构数据体验，打开 http://127.0.0.1:3721
```

演示模式使用一次性数据目录（`$TMPDIR/zeno-demo`，`--reset` 重新生成，`--locale en|zh-CN` 选语言）：内置三个示例域、待办、当日简报与排队中的聊天消息；所有采集器关闭、AI 自动分拣暂停，不会抓取任何数据，也不产生费用。准备好后运行 `backend/target/release/zeno-server` 并打开 http://127.0.0.1:3721——全新的数据目录会显示**首次运行欢迎页**，引导你生成自己的配置。

**数据放在代码目录之外。** 配置、待办、简报、收件快照、记忆与 `state/` 都在独立的*数据目录*里，按以下顺序确定：`ZENO_ROOT`（或 `--root`）→ 已含 `config/domains.json` 的旧版单目录检出 → `~/ZenoData`。不要把配置复制进代码目录；仓库只提供模板。

- **桌面端**：首次启动时询问数据目录（默认 `~/ZenoData`；若其中已有 `config/domains.json` 则直接沿用、不再询问）并完成初始化；之后可用托盘的**「数据目录…」**切换。
- **命令行**：先创建数据目录，再由控制台的首次运行欢迎页（或**设置 → 域与数据源**）生成 `config/domains.json`：

```bash
backend/target/release/zeno-runtime init-root --root ~/ZenoData   # 目录骨架、记忆模板、CLAUDE.local.md、托管的 CLAUDE.md
ZENO_ROOT=~/ZenoData backend/target/release/zeno-server           # 打开 http://127.0.0.1:3721 → 首次运行欢迎页
export ZENO_ROOT=~/ZenoData PATH="$PWD/backend/target/release:$PATH"
zeno-domains                                                      # 查看域地图与配置错误
zeno-sync                                                         # 增量采集（--only <域|wechat|feishu>）
zeno-status                                                       # 状态面板
```

`init-root` 会在数据目录写入由 Zeno 托管的 `CLAUDE.md`（以及指向它的 `AGENTS.md` / `GEMINI.md`），并随模板自动更新；删除其首行标记即可接管该文件。`CLAUDE.local.md` 归你所有——在里面写你的身份、别名与部署事实。详见 [docs/zh-CN/configuration.md](docs/zh-CN/configuration.md)。

然后在**设置 → AI 引擎**选择引擎；需要后台服务时安装桌面端（见 [docs/zh-CN/background-services.md](docs/zh-CN/background-services.md)）。界面语言在「设置」里切换（或 `config/runtime.json` 的 `locale`）。

## AI 引擎

`config/brain.json`（或**设置 → AI 引擎**）决定如何唤醒 AI：本地 CLI 无头运行并挂载限定单域的本地 `zeno-mcp`（推荐）、通用 Webhook，或暂停。沙箱单发任务（记忆整理、记忆评测、回复拟稿、单域单发分拣、编码闭环独立验收）先用当前配置的 CLI（支持时），再回退 Fast Brain（仅文本类，且需开启 `allow_oneshot_fallback`——它会把私人记忆发往 HTTP API）。

| 功能 | Claude Code | Antigravity (agy) | Codex CLI | OpenCode / 自定义 | Fast Brain 兜底 |
| --- | --- | --- | --- | --- | --- |
| 记忆整理 / 记忆评测 / 回复拟稿 | ✅ 无工具 | ✅ 无工具 | ✅ 关闭命令工具 | ❌ | ✅（需开启） |
| 单域单发分拣 | ✅（不复用会话） | ✅（复用当日会话） | ✅（不复用会话） | ❌（走完整巡检） | ❌ |
| 编码闭环独立验收（只读） | ✅ 仅工作树内只读，密钥路径拒绝 | ✅ 仅工作树内只读 | ⚠️ 只读沙箱 Shell，可读整盘 | ❌ | ❌ |

「问 Zeno」可用 Claude Code（逐项审批）、Antigravity（只读，拒绝一切命令）或 Fast Brain；Codex / OpenCode / 自定义 CLI 只用于后台分拣。**推荐 Claude Code 或 agy。** 各引擎的沙箱细节见 [docs/zh-CN/ai-engines.md](docs/zh-CN/ai-engines.md)。

## 配置概览

真实配置文件都在你的数据目录里（下表路径相对数据目录），仓库只提交 `*.example.*` 模板；大多数也能在控制台「设置」里编辑（带版本号冲突检测、写前自动备份到 `state/backups/`、原子写入）。

| 文件 | 用途 |
| --- | --- |
| `config/domains.json` | 域：id、名称、别名、颜色、收件目录、隔离级别、默认域 |
| `config/sources.json` | 每个域的采集器（feishu / gitlab / github / cnb / dingtalk / mail）与微信队列开关；模板全部 `enabled: false` |
| `inbox/wechat/buckets.json` | 微信会话名 / 正文规则 → 桶 → 域 |
| `config/events.json` | 预筛、主人别名、定时节奏、飞书事件流、T3 卡片、编码闭环 |
| `config/brain.json` | AI 引擎（本地 CLI / Webhook / Fast Brain） |
| `config/runtime.json` | 代理、额外 PATH、时区、`locale`（`zh-CN` / `en`，留空自动识别） |
| `config/projects.yaml` | 可选：项目档案，供 AI 参考 |
| `memory/SOUL.md`、`memory/MEMORY.md` | 人设与长期记忆（从 `*.example.md` 复制） |
| `CLAUDE.local.md` | 给 agent 的部署专属事实（从 `CLAUDE.local.example.md` 复制） |

凭据绝不写进配置文件，只写钥匙串服务名（`keychain_service`）或环境变量名（`env_var`）。完整说明见 [docs/zh-CN/configuration.md](docs/zh-CN/configuration.md)。

## 安全模型

1. **只读采集**：采集器只读外部渠道；微信消息只来自你投递到队列的文件。
2. **人在回路**：对外写操作只能列入简报的待拍板区（`【待确认】`），你明确同意后才执行；控制台的「批准」只授权本地 / 只读预处理。
3. **域严格隔离**：每个域独立的收件目录、待办与采集器；MCP 工具必须指定单一域。
4. **不泄露凭据**：Token 只存在钥匙串或环境变量，从不打印。

能写代码的 agent（T3 卡片、编码闭环返工）只在你明确批准后启动。详见 [SECURITY.md](SECURITY.md)。

## MCP

- stdio：命令 `/abs/path/to/zeno/backend/target/release/zeno-mcp`，参数 `--root /abs/path/to/data`。
- Streamable HTTP：控制台运行时 `POST http://127.0.0.1:3721/mcp`。
- 服务名 `zeno`，工具 `zeno_*`（待办、域地图、简报、拍板记录、收件箱、历史检索、记忆等），资源 `zeno://...`；涉及域数据的工具必须显式指定单一域。
- Agent 规则位于数据目录：`CLAUDE.md`（由 Zeno 按 [`templates/root/`](templates/root/zh-CN/CLAUDE.md) 自动维护，`AGENTS.md` / `GEMINI.md` 指向它）与 `CLAUDE.local.md`（部署专属事实）。仓库根目录的 [`CLAUDE.md`](CLAUDE.md) 是贡献者开发指南。Gemini / Antigravity Skill 见 [`integrations/gemini-skill/`](integrations/gemini-skill/README.md)。

## 文档索引

| 主题 | 页面 |
| --- | --- |
| 配置：域、采集器、微信分桶、控制台设置 | [docs/zh-CN/configuration.md](docs/zh-CN/configuration.md) |
| AI 引擎、事件路由、沙箱单发 | [docs/zh-CN/ai-engines.md](docs/zh-CN/ai-engines.md) |
| 问 Zeno 对话与权限模型 | [docs/zh-CN/ask-zeno.md](docs/zh-CN/ask-zeno.md) |
| 自动起草 T3 开发卡片 | [docs/zh-CN/t3-cards.md](docs/zh-CN/t3-cards.md) |
| 验证优先编码闭环 | [docs/design/coding-loop.md](docs/design/coding-loop.md) |
| 后台服务：桌面端或 launchd | [docs/zh-CN/background-services.md](docs/zh-CN/background-services.md) |
| 桌面端 | [desktop/README.md](desktop/README.md) |
| 从改名前的版本升级 | [docs/MIGRATING.md](docs/MIGRATING.md)（文末有中文版） |
| 设计文档（记忆、邮件、编码闭环） | [docs/design/](docs/design/) |
| 贡献 / 安全 / 变更记录 | [CONTRIBUTING.md](CONTRIBUTING.md) · [SECURITY.md](SECURITY.md) · [CHANGELOG.md](CHANGELOG.md) |

## 许可证

本项目以 [Apache License 2.0](LICENSE) 发布，版权归 Zeno contributors 所有（见 [NOTICE](NOTICE)）。
