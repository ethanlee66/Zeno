<div align="center">

<img src="docs/assets/zeno-logo.png" width="96" height="96" alt="Zeno logo" />

# Zeno

**本地优先的个人 Agent。**

把工作与生活信号统一采集到本机，按域严格隔离，交给你的本地 AI 引擎经 MCP 分拣整理，所有对外写操作都由你明确拍板。

<p>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-Apache_2.0-blue.svg?style=flat-square" alt="Apache 2.0 许可证" /></a>
  <img src="https://img.shields.io/badge/Rust-%E2%89%A5_1.89-orange.svg?style=flat-square&logo=rust" alt="Rust >= 1.89" />
  <img src="https://img.shields.io/badge/Node.js-%E2%89%A5_20-339933.svg?style=flat-square&logo=node.js&logoColor=white" alt="Node.js >= 20" />
  <img src="https://img.shields.io/badge/%E5%B9%B3%E5%8F%B0-macOS_%7C_Windows_%7C_Linux-lightgrey.svg?style=flat-square" alt="macOS | Windows | Linux" />
  <img src="https://img.shields.io/badge/MCP-stdio_%26_HTTP-6E56CF.svg?style=flat-square" alt="支持 MCP" />
</p>

<p>
  <a href="README.md">English</a> · <strong>简体中文</strong>
</p>

<p>
  <a href="#核心特性">核心特性</a> ·
  <a href="#快速开始">快速开始</a> ·
  <a href="#系统架构">系统架构</a> ·
  <a href="#界面预览">界面预览</a>
</p>

</div>

<br />

<div align="center">
  <img src="docs/assets/console-today-zh.png" alt="Zeno 控制台 — 今日聚焦视图" width="100%" />
  <p><em>今日聚焦（Today Focus）驾驶舱 —— 可折叠侧边栏与自定义工作域图标、全局命令搜索（⌘K / Ctrl+K）、跨域优先级待办、到期提醒与 AI 建议下一步。</em></p>
</div>

---

## 核心特性

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>🗂️ 本地优先 &amp; 严格域隔离</h3>
      <p>全部状态落在本地纯文件（<code>todos/*.md</code>、<code>inbox/</code>、<code>memory/</code>）。每个域有独立收件箱、待办与采集器；本地 MCP 强制单域校验，拒绝跨域调用。</p>
    </td>
    <td width="50%" valign="top">
      <h3>✅ 默认人在回路</h3>
      <p>采集器全部只读，凭据只存系统凭据库（macOS 钥匙串 / Windows 凭据管理器）或环境变量。对外发消息、push/PR、修改已有笔记及高风险 Agent 操作都必须由你明确批准后才执行（见 <a href="SECURITY.md">安全模型</a>）。</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>⚡ 0-Token 预筛</h3>
      <p>本地规则、文件 Watch 与事件流只在出现新信号时唤醒 AI，把多渠道噪音沉淀成纯文本 Markdown 待办。</p>
    </td>
    <td width="50%" valign="top">
      <h3>🔌 自选 AI 引擎与执行器</h3>
      <p>支持 <strong>Claude Code、Antigravity（<code>agy</code>）、Codex CLI、OpenCode 与 Fast Brain</strong> 负责分拣与对话；代码与非代码任务会话可由内置 CLI 执行器或 <a href="docs/zh-CN/coding-runners.md"><code>zeno-runner-v1</code> 外部插件</a>运行，并支持按执行器独立配置默认模型。</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>💬 问 Zeno 并发对话与子任务</h3>
      <p>在<a href="docs/zh-CN/ask-zeno.md">问 Zeno</a> 中同时运行多条独立对话（保留完整历史、随时交接给任务会话）；适合拆分的任务自动并行派出沙箱子任务，完成后自动跟进对照验收清单核对交付。</p>
    </td>
    <td width="50%" valign="top">
      <h3>📓 按域接入本地 Obsidian 库</h3>
      <p>为每个域绑定独立本地 Obsidian 库（<code>config/notes.json</code>），支持增量全文索引、MCP 笔记检索与读写、一键导出回复与任务交付、修改已有笔记走审批提案，以及可选的只读记忆镜像。</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>🎨 深浅主题、全局搜索与防误触快捷键</h3>
      <p>支持浅色 / 深色 / 跟随系统与 4 套品牌强调色、列表密度调节、可平滑折叠的图标窄栏与低饱和可编辑工作域图标、全局搜索浮窗（<code>⌘K</code> / <code>Ctrl+K</code>）及防误触组合键。</p>
    </td>
    <td width="50%" valign="top">
      <h3>🔔 免打扰提醒、运行环境与一键导出</h3>
      <p>在「设置 → 通用」可视化配置免打扰时段、提醒优先级门槛、托盘驻留、自定义全局唤醒快捷键、HTTP 代理与时区，并支持一键导出全部待办与长期记忆（Markdown / JSON，不含凭据）。</p>
    </td>
  </tr>
</table>

> **平台支持：** **macOS**（`arm64` Electron 托盘桌面端、钥匙串、Apple 日历、PDFKit）、**Windows**（`x64` NSIS 安装包与独立 `.zip`、Windows 凭据管理器、内置 PDF 文本提取，无 Apple 日历）、**Linux**（`x64` 实验性 `AppImage` / `.deb` 与独立 `.tar.gz`，Token 走环境变量，PDF 支持 `pdftotext` / 内置提取，无 Apple 日历）。

---

## 快速开始

### 1. 直接下载安装包（推荐，无需编译）

从 **GitHub Releases** 页面下载对应平台的预编译包——不需要拉源码，也无需安装 Rust 或 Node.js：

- **macOS Apple Silicon（`arm64`）**：下载 `Zeno-*-mac-arm64.dmg`，将 `Zeno.app` 拖入「应用程序」。因当前版本使用 ad-hoc 自签名（无 Apple 开发者证书与公证），首次打开前请在终端执行一次：
  ```bash
  xattr -cr /Applications/Zeno.app
  ```
- **Windows（`x64`）**：下载 `Zeno-*-win-x64.exe`（未签名 NSIS 安装包，首次安装若 SmartScreen 拦截请点「更多信息 → 仍要运行」），或下载 `zeno-*-win32-x64.zip`（CLI + Web 控制台）。
- **Linux（`x64`）**：下载 `Zeno-*-linux-*.AppImage` / `.deb`（实验性桌面端），或下载 `zeno-*-linux-x64.tar.gz`（CLI + Web 控制台）。
- **命令行 + Web 压缩包**（`darwin-arm64` / `linux-x64` / `win32-x64`）：
  ```bash
  # macOS / Linux
  tar -xzf zeno-*.tar.gz && cd zeno-*
  ./bin/zeno-server --demo    # 体验演示模式：http://127.0.0.1:3721

  # Windows（解压 zeno-*-win32-x64.zip 后在 PowerShell 运行）
  .\bin\zeno-server.exe --demo
  ```

首次启动后确认[独立数据目录](docs/zh-CN/configuration.md)（默认 `~/ZenoData`），随后在**设置 → 域与数据源**配置你的域，并在**设置 → AI 引擎**选好本机 AI CLI（Claude Code / `agy` / Codex / OpenCode）或直接填 API Key 使用 Fast Brain（详见 [docs/zh-CN/ai-engines.md](docs/zh-CN/ai-engines.md)）即可开始使用。仅在接入飞书时才需要安装 `lark-cli`。

### 2. 从源码构建

**环境要求：** macOS、Windows 或 Linux、**Rust ≥ 1.89**、**Node.js ≥ 20**、**pnpm**（`corepack enable`）。

<details>
<summary><strong>展开查看：演示模式与源码运行方式</strong></summary>

```bash
git clone <repo-url> zeno && cd zeno
./scripts/bootstrap.sh                          # 构建后端与控制台（可加 --skip-web、--demo）
backend/target/release/zeno-server --demo       # http://127.0.0.1:3721（可加 --reset、--locale en|zh-CN）
```

Windows（PowerShell；`scripts/bootstrap.sh` 仅支持 macOS / Linux）下直接构建后端与控制台：

```powershell
git clone <repo-url> zeno; cd zeno
cd backend; cargo build --locked --release; cd ..
cd web; pnpm install --frozen-lockfile; pnpm build; cd ..
.\backend\target\release\zeno-server.exe --demo   # http://127.0.0.1:3721
```

演示模式运行在一次性目录（`$TMPDIR/zeno-demo`），内置示例域与待办；所有采集器关闭、AI 自动分拣暂停，不抓数据也不产生费用。

使用你自己的数据目录（默认 `~/ZenoData`，可通过 `ZENO_ROOT` / `--root` 指定）：

```bash
backend/target/release/zeno-runtime init-root --root ~/ZenoData
ZENO_ROOT=~/ZenoData backend/target/release/zeno-server   # 打开 http://127.0.0.1:3721

export ZENO_ROOT=~/ZenoData PATH="$PWD/backend/target/release:$PATH"
zeno-sync     # 增量采集（--only <域|wechat|feishu>）
zeno-status   # 状态面板
```

Windows（PowerShell）：

```powershell
.\backend\target\release\zeno-runtime.exe init-root --root "$HOME\ZenoData"
$env:ZENO_ROOT = "$HOME\ZenoData"
.\backend\target\release\zeno-server.exe   # 打开 http://127.0.0.1:3721
```

需要后台常驻时可配置 `launchd`（[docs/zh-CN/background-services.md](docs/zh-CN/background-services.md)），或本地构建安装 `Zeno.app`（见 [desktop/README.md](desktop/README.md)）。

</details>

---

## 系统架构

```mermaid
flowchart LR
    subgraph Sources["外部信号源（只读）"]
        S1["飞书 · 企业微信 · 钉钉 · 微信队列"]
        S2["GitHub · GitLab · CNB · 本地 Git"]
        S3["IMAP · Exchange EWS 邮件"]
    end

    subgraph Local["你的本机（本地优先）"]
        C["zeno-sync & 事件路由<br/>（0-Token 预筛）"]
        D[("隔离数据目录<br/>~/ZenoData<br/>inbox/ · todos/ · memory/")]
        V[("本地 Obsidian 库<br/>（按域独立 · 可选）")]
        M["本地 MCP 服务<br/>（zeno-mcp · 单域校验）"]
        UI["React 控制台 (:3721)<br/>& 桌面端"]
    end

    subgraph AI["你选择的 AI 引擎与执行器"]
        E["Claude Code · Antigravity<br/>Codex · OpenCode · Fast Brain"]
        R["任务会话执行器与子任务<br/>（内置 CLI · zeno-runner-v1）"]
    end

    S1 & S2 & S3 --> C
    C --> D
    D <--> V
    D <--> M
    V <--> M
    M <--> E
    D <--> UI
    UI -. "显式人工拍板" .-> E & R
```

**本地 MCP（服务名 `zeno`，工具 `zeno_*`）：** **stdio** 使用 `backend/target/release/zeno-mcp --root /path/to/data` · **Streamable HTTP** 在控制台运行时访问 `POST http://127.0.0.1:3721/mcp`。

---

## 界面预览

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/assets/console-ask-zh.png" alt="问 Zeno 对话抽屉" width="100%" />
      <p align="center"><strong>问 Zeno</strong> —— 并发多对话、沙箱子任务、一键导出 Obsidian，风险操作逐项弹出审批卡片。</p>
    </td>
    <td width="50%" valign="top">
      <img src="docs/assets/console-settings-zh.png" alt="域与数据源设置" width="100%" />
      <p align="center"><strong>设置与域管理</strong> —— 通用偏好（深浅主题、免打扰、代理时区、快捷键与导出）、域采集器、隔离规则与按域 Obsidian 本地库配置。</p>
    </td>
  </tr>
</table>

---

## 许可证

本项目以 [Apache License 2.0](LICENSE) 发布，版权归 Zeno contributors 所有（见 [NOTICE](NOTICE)）。
