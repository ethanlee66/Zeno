<div align="center">

<img src="docs/assets/zeno-logo.png" width="96" height="96" alt="Zeno logo" />

# Zeno

**本地优先的个人 AI 智核。**

把工作与生活信号统一采集到本机，按域严格隔离，交给你的本地 AI 引擎经 MCP 分拣整理，所有对外写操作都由你明确拍板。

<p>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-Apache_2.0-blue.svg?style=flat-square" alt="Apache 2.0 许可证" /></a>
  <img src="https://img.shields.io/badge/Rust-%E2%89%A5_1.89-orange.svg?style=flat-square&logo=rust" alt="Rust >= 1.89" />
  <img src="https://img.shields.io/badge/Node.js-%E2%89%A5_20-339933.svg?style=flat-square&logo=node.js&logoColor=white" alt="Node.js >= 20" />
  <img src="https://img.shields.io/badge/%E5%B9%B3%E5%8F%B0-macOS_%E4%BC%98%E5%85%88_%7C_Linux_%E5%AE%9E%E9%AA%8C%E6%80%A7-lightgrey.svg?style=flat-square" alt="macOS 优先 | Linux 实验性" />
  <img src="https://img.shields.io/badge/MCP-stdio_%26_HTTP-6E56CF.svg?style=flat-square" alt="支持 MCP" />
  </p>

<p>
  <a href="README.md">English</a> · <strong>简体中文</strong>
</p>

<p>
  <a href="#核心亮点">核心亮点</a> ·
  <a href="#控制台预览">界面预览</a> ·
  <a href="#系统架构">系统架构</a> ·
  <a href="#快速开始">快速开始</a> ·
  <a href="#ai-引擎">AI 引擎</a> ·
  <a href="#安全模型">安全模型</a> ·
  <a href="#文档索引">文档索引</a>
</p>

</div>

<br />

<div align="center">
  <img src="docs/assets/console-today-zh.png" alt="Zeno 控制台 — 今日聚焦视图" width="100%" />
  <p><em>今日聚焦（Today Focus）驾驶舱 —— 多域筛选、优先级队列、AI 建议下一步，以及一键批准 / 稍后 / 驳回。</em></p>
</div>

---

## 核心亮点

Zeno 把**飞书、GitLab、GitHub、CNB、钉钉、IMAP / Exchange 邮件、本地代码仓库，以及你投递到队列目录的微信消息**统一采集到本机，按**严格隔离的「域」**（如 *工作* / *副业* / *个人*）分开存放，生成纯文本 Markdown 待办与结构化每日简报，再交给你选择的 AI 引擎（**Claude Code、Antigravity、Codex CLI、OpenCode 或 HTTP「Fast Brain」**）经本地 MCP 分拣。**所有对外写操作——发消息、创建或合并 PR、改线上配置——都必须由你明确拍板。**

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>🗂️ 本地文件即数据源</h3>
      <p>全部状态落在本地文件（<code>todos/*.md</code>、<code>briefs/*.md</code>、<code>inbox/</code>、<code>state/</code>）；除了你主动配置的 AI 引擎调用，数据不出本机。</p>
    </td>
    <td width="50%" valign="top">
      <h3>🔒 严格域隔离</h3>
      <p>每个域拥有独立的收件目录、待办文件与采集器；本地 MCP 工具强制校验单一域，拒绝跨域或不带域的请求。</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>📥 多渠道只读采集</h3>
      <p>支持飞书（经 <code>lark-cli</code>）、GitLab、GitHub、CNB、钉钉、邮件（IMAP 与 Exchange EWS）、本地 Git 动态，以及微信队列投递（JSON / JSONL / Markdown / TXT）。</p>
    </td>
    <td width="50%" valign="top">
      <h3>✅ 人在回路审批</h3>
      <p>在键盘驱动的「今日聚焦」里一键批准 / 稍后 / 驳回；批准只放行本地只读预处理，对外动作必须再次确认。</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>📰 结构化每日简报</h3>
      <p>今日定调、核心判断、待拍板队列、团队与业务知情、风险与等待雷达、时间轴与工程脉搏，由结构化 JSON 渲染。</p>
    </td>
    <td width="50%" valign="top">
      <h3>⚡ 事件驱动分拣与增强</h3>
      <p>0-Token 预筛、文件 Watch 与飞书事件流，只在有新信号时唤醒 AI。可选 <code>due:</code> 提醒、长期记忆、可插拔任务会话执行器（Codex CLI / OpenCode / AGY / 外部插件）与验证优先编码闭环。</p>
    </td>
  </tr>
</table>

> **平台支持：** **macOS 优先**（Electron 托盘桌面端、Keychain、系统日历、PDFKit）；**Linux 实验性**，仅后端 / 命令行 / Web 控制台（Token 走环境变量，PDF 附件需 poppler 的 `pdftotext`，无桌面端与系统日历）；**Windows 不支持**。

---

## 控制台预览

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/assets/console-brief-zh.png" alt="Zeno 每日简报" width="100%" />
      <p align="center"><strong>每日简报</strong> —— 跨工作域的今日定调、待拍板提醒、团队知情与风险雷达。</p>
    </td>
    <td width="50%" valign="top">
      <img src="docs/assets/console-ask-zh.png" alt="问 Zeno 对话抽屉" width="100%" />
      <p align="center"><strong>问 Zeno</strong> —— 跨所有域的私人对话，风险操作逐项弹出审批卡片。</p>
    </td>
  </tr>
  <tr>
    <td colspan="2" valign="top">
      <p align="center">
        <img src="docs/assets/console-settings-zh.png" alt="域与数据源设置" width="85%" />
      </p>
      <p align="center"><strong>域与数据源设置</strong> —— 可视化管理工作域、采集器、AI 引擎、记忆与后台服务，原生支持简体中文 / English。</p>
    </td>
  </tr>
</table>

---

## 系统架构

```mermaid
flowchart LR
    subgraph Sources["外部信号源（只读）"]
        S1["飞书 · 钉钉 · 微信队列"]
        S2["GitHub · GitLab · CNB · 本地 Git"]
        S3["IMAP · Exchange EWS 邮件"]
    end

    subgraph Local["你的本机（本地优先）"]
        C["zeno-sync & 事件路由<br/>（0-Token 预筛）"]
        D[("隔离数据目录<br/>~/ZenoData<br/>inbox/ · todos/ · briefs/ · memory/")]
        M["本地 MCP 服务<br/>（zeno-mcp · 单域校验）"]
        UI["React 控制台 (:3721)<br/>& macOS 桌面端"]
    end

    subgraph AI["你选择的 AI 引擎"]
        E["Claude Code · Antigravity<br/>Codex · OpenCode · Fast Brain"]
    end

    S1 & S2 & S3 --> C
    C --> D
    D <--> M
    M <--> E
    D <--> UI
    UI -. "显式人工拍板" .-> E
```

---

## 零集成也能用

不接任何外部服务也能直接上手：

- **控制台** —— 按域浏览、编辑待办，键盘驱动的「今日聚焦」。
- **纯文本 Markdown 待办** —— 可随时用任意编辑器手动编辑（格式见 [`todos/README.md`](todos/README.md)）。
- **快速新增** —— 在控制台任意位置按 `N` 快速创建待办。
- **队列投递** —— 把任意文本存成 `inbox/wechat/queue/` 下的文件（如 `pbpaste > inbox/wechat/queue/客户群.md`），见 [`inbox/wechat/README.md`](inbox/wechat/README.md)。
- **问 Zeno** —— 只需本机已登录的 Claude Code 或 Antigravity CLI，或一个 Fast Brain HTTP 接口。
- **每日简报** —— AI 引擎通过 MCP 工具 `zeno_write_brief`，根据收件箱与待办自动生成。

---

## 快速开始

**环境要求：** macOS 或 Linux、**Rust ≥ 1.89**（见 `backend/Cargo.toml`，已验证版本固定在 `rust-toolchain.toml`）、**Node.js ≥ 20** 与 **pnpm**（`corepack enable`）；启用飞书时还需 `lark-cli`。

### 1. 一分钟体验演示模式

```bash
git clone <repo-url> zeno && cd zeno
./scripts/bootstrap.sh                          # 检查工具链并构建后端与控制台（可加 --skip-web、--demo）
backend/target/release/zeno-server --demo       # 用虚构数据体验，打开 http://127.0.0.1:3721
```

演示模式使用一次性数据目录（`$TMPDIR/zeno-demo`，`--reset` 重新生成，`--locale en|zh-CN` 选语言）：内置三个示例域、待办、当日简报与排队中的聊天消息；所有采集器关闭、AI 自动分拣暂停，不会抓取任何数据，也不产生费用。

### 2. 使用你自己的数据

**数据始终放在代码目录之外。** 配置、待办、简报、收件快照、记忆与 `state/` 都在独立的*数据目录*里，按以下顺序确定：
`ZENO_ROOT`（或 `--root`）→ 已含 `config/domains.json` 的旧版单目录检出 → `~/ZenoData`。

<details>
<summary><strong>方式 A：macOS 桌面端（推荐）</strong></summary>

1. 启动 `Zeno.app`（构建与安装方式见 [desktop/README.md](desktop/README.md)）。
2. 首次启动时会询问数据目录（默认 `~/ZenoData`；若其中已有 `config/domains.json` 则直接沿用、不再询问）并自动完成初始化。
3. 之后可随时通过托盘菜单的**「数据目录…」**切换，并由托盘统一托管全部后台服务。

</details>

<details>
<summary><strong>方式 B：命令行 + Web 控制台</strong></summary>

```bash
backend/target/release/zeno-runtime init-root --root ~/ZenoData   # 目录骨架、记忆模板、CLAUDE.local.md、托管的 CLAUDE.md
ZENO_ROOT=~/ZenoData backend/target/release/zeno-server           # 打开 http://127.0.0.1:3721 → 首次运行欢迎页
export ZENO_ROOT=~/ZenoData PATH="$PWD/backend/target/release:$PATH"
zeno-domains                                                      # 查看域地图与配置错误
zeno-sync                                                         # 增量采集（--only <域|wechat|feishu>）
zeno-status                                                       # 状态面板
```

`init-root` 会在数据目录写入由 Zeno 托管的 `CLAUDE.md`（以及指向它的 `AGENTS.md` / `GEMINI.md`），并随模板自动更新；删除其首行标记即可接管该文件。`CLAUDE.local.md` 归你所有——在里面写你的身份、别名与部署事实。

</details>

接下来在**设置 → AI 引擎**中选择引擎，需要后台常驻时安装桌面端或配置 `launchd`（见 [docs/zh-CN/background-services.md](docs/zh-CN/background-services.md)）。界面语言可在「设置」里切换（或设置 `config/runtime.json` 的 `locale`）。

---

## AI 引擎

`config/brain.json`（或**设置 → AI 引擎**）决定如何唤醒 AI：本地 CLI 无头运行并挂载限定单域的本地 `zeno-mcp`（推荐）、通用 Webhook，或暂停。沙箱单发任务优先使用当前配置的 CLI（支持时），再按需回退 Fast Brain（仅文本类，且需开启 `allow_oneshot_fallback`）。

| 功能 | Claude Code | Antigravity (`agy`) | Codex CLI | OpenCode / 自定义 | Fast Brain 兜底 |
| --- | :---: | :---: | :---: | :---: | :---: |
| 记忆整理 / 记忆评测 / 回复拟稿 | ✅ 无工具 | ✅ 无工具 | ✅ 关闭命令工具 | ❌ | ✅ 需开启 |
| 单域单发分拣 | ✅ 不复用会话 | ✅ 复用当日会话 | ✅ 不复用会话 | ❌ 走完整巡检 | ❌ |
| 编码闭环独立验收（只读） | ✅ 仅工作树只读，拒绝密钥路径 | ✅ 仅工作树只读 | ⚠️ 只读沙箱 Shell，可读整盘 | ❌ | ❌ |

「问 Zeno」可用 Claude Code（逐项审批）、Antigravity（只读，拒绝一切命令）或 Fast Brain；Codex / OpenCode / 自定义 CLI 只用于后台分拣。**推荐 Claude Code 或 `agy`。** 各引擎沙箱细节见 [docs/zh-CN/ai-engines.md](docs/zh-CN/ai-engines.md)。

---

## 配置概览

真实配置文件都在你的数据目录里（下表路径相对 `ZENO_ROOT`），仓库只提交 `*.example.*` 模板；大多数也能在控制台「设置」里直接编辑（带版本号冲突检测、写前自动备份到 `state/backups/`、原子写入）。

<details>
<summary><strong>展开查看全部配置文件说明</strong></summary>

| 文件 | 用途 |
| --- | --- |
| `config/domains.json` | 域：id、名称、别名、颜色、收件目录、隔离级别、默认域 |
| `config/sources.json` | 每个域的采集器（`feishu` / `gitlab` / `github` / `cnb` / `dingtalk` / `mail`）与微信队列开关；模板全部 `enabled: false` |
| `inbox/wechat/buckets.json` | 微信会话名 / 正文规则 → 桶 → 域 |
| `config/events.json` | 预筛、主人别名、定时节奏、飞书事件流、任务会话卡片、编码闭环 |
| `config/brain.json` | AI 引擎（本地 CLI / Webhook / Fast Brain） |
| `config/runtime.json` | 代理、额外 `PATH`、时区、`locale`（`zh-CN` / `en`，留空自动识别）、`task_runner` |
| `config/projects.yaml` | 可选：项目档案，供 AI 参考 |
| `memory/SOUL.md`、`memory/MEMORY.md` | 人设与长期记忆（从 `*.example.md` 复制） |
| `CLAUDE.local.md` | 给 agent 的部署专属事实（从 `CLAUDE.local.example.md` 复制） |

</details>

凭据绝不写进配置文件，只写钥匙串服务名（`keychain_service`）或环境变量名（`env_var`）。完整说明见 [docs/zh-CN/configuration.md](docs/zh-CN/configuration.md)。

---

## 安全模型

1. **只读采集**：采集器只读外部渠道；微信消息只来自你投递到队列的文件。
2. **人在回路**：对外写操作只能列入简报的待拍板区（`【待确认】`），你明确同意后才执行；控制台的「批准」只授权本地 / 只读预处理。
3. **域严格隔离**：每个域独立的收件目录、待办与采集器；MCP 工具必须指定单一域。
4. **不泄露凭据**：Token 只存在钥匙串或环境变量，从不打印。

能写代码的 agent（任务会话卡片、编码闭环返工）只在你明确批准后启动。详见 [SECURITY.md](SECURITY.md)。

---

## MCP 集成

- **stdio**：命令 `/abs/path/to/zeno/backend/target/release/zeno-mcp`，参数 `--root /abs/path/to/data`
- **Streamable HTTP**：控制台运行时 `POST http://127.0.0.1:3721/mcp`
- **能力范围**：服务名 `zeno`，工具 `zeno_*`（待办、域地图、简报、拍板记录、收件箱、历史检索、记忆等），资源 `zeno://...`；涉及域数据的工具必须显式指定单一域。
- **Agent 规则**：数据目录包含 Zeno 自动维护的 `CLAUDE.md`（来自 [`templates/root/`](templates/root/zh-CN/CLAUDE.md)，`AGENTS.md` / `GEMINI.md` 指向它）与部署专属的 `CLAUDE.local.md`。仓库根目录的 [`CLAUDE.md`](CLAUDE.md) 是贡献者开发指南。Gemini / Antigravity Skill 见 [`integrations/gemini-skill/`](integrations/gemini-skill/README.md)。

---

## 文档索引

| 主题 | 页面 |
| --- | --- |
| 配置：域、采集器、微信分桶、控制台设置 | [docs/zh-CN/configuration.md](docs/zh-CN/configuration.md) |
| AI 引擎、事件路由、沙箱单发 | [docs/zh-CN/ai-engines.md](docs/zh-CN/ai-engines.md) |
| 问 Zeno 对话与权限模型 | [docs/zh-CN/ask-zeno.md](docs/zh-CN/ask-zeno.md) |
| 任务会话卡片与自动起草 | [docs/zh-CN/task-sessions.md](docs/zh-CN/task-sessions.md) |
| 可插拔任务执行器（Codex / OpenCode / AGY / 插件） | [docs/zh-CN/coding-runners.md](docs/zh-CN/coding-runners.md) |
| 验证优先编码闭环 | [docs/design/coding-loop.md](docs/design/coding-loop.md) |
| 后台服务：桌面端或 launchd | [docs/zh-CN/background-services.md](docs/zh-CN/background-services.md) |
| 桌面端 | [desktop/README.md](desktop/README.md) |
| 从改名前的版本升级 | [docs/MIGRATING.md](docs/MIGRATING.md)（文末有中文版） |
| 设计文档（记忆、邮件、编码闭环） | [docs/design/](docs/design/) |
| 贡献 · 安全 · 变更记录 | [CONTRIBUTING.md](CONTRIBUTING.md) · [SECURITY.md](SECURITY.md) · [CHANGELOG.md](CHANGELOG.md) |

---

## 许可证

本项目以 [Apache License 2.0](LICENSE) 发布，版权归 Zeno contributors 所有（见 [NOTICE](NOTICE)）。
