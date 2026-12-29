<div align="center">

<img src="docs/assets/zeno-logo.png" width="96" height="96" alt="Zeno logo" />

# Zeno

**本地优先的个人 Agent —— 不只是收拢待办，在每一条 Todo 里直接把活干完。**

把飞书、企微、Slack、微信、邮件与 Git 信号采集到本机——默认一个零配置空间，只在需要防火墙时才建隔离工作区——经本地规则预筛沉淀为待办；点开任意 Todo 就能直接让本机 AI 查上下文、按需拉分支改代码、跑测试、审文档并按你自己的语气拟好回复草稿，所有对外写操作都由你明确拍板，无论在电脑端还是通过私网配对的安卓手机。

<p>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-Apache_2.0-blue.svg?style=flat-square" alt="Apache 2.0 许可证" /></a>
  <img src="https://img.shields.io/badge/Rust-%E2%89%A5_1.89-orange.svg?style=flat-square&logo=rust" alt="Rust >= 1.89" />
  <img src="https://img.shields.io/badge/Node.js-%E2%89%A5_22.19-339933.svg?style=flat-square&logo=node.js&logoColor=white" alt="Node.js >= 22.19" />
  <img src="https://img.shields.io/badge/%E5%B9%B3%E5%8F%B0-macOS_%7C_Windows_%7C_Linux_%7C_Android-lightgrey.svg?style=flat-square" alt="macOS | Windows | Linux | Android" />
  <img src="https://img.shields.io/badge/MCP-stdio_%26_HTTP-6E56CF.svg?style=flat-square" alt="支持 MCP" />
</p>

<p>
  🌐 <strong>官网：<a href="https://ethanlee66.github.io/Zeno/">ethanlee66.github.io/Zeno</a></strong>
</p>

<p>
  <a href="README.md">English</a> · <strong>简体中文</strong>
</p>

<p>
  <a href="#待办即工作台">待办即工作台</a> ·
  <a href="#核心特性">核心特性</a> ·
  <a href="#快速开始">快速开始</a> ·
  <a href="#系统架构">系统架构</a> ·
  <a href="#界面预览">界面预览</a>
</p>

</div>

<br />

<div align="center">
  <img src="docs/assets/console-today-zh.png" alt="Zeno 控制台 — 今日聚焦与待办内联工作台" width="100%" />
  <p><em>今日聚焦与待办内联工作台 —— 点开待办即可查看原消息上下文，在同一视图内直接读代码、按需拉出隔离 Git Worktree 分支改代码跑单测，并同步生成可一键复制结项（<code>⌘⇧C</code> / <code>Ctrl+Shift+C</code>）的回复草稿。</em></p>
</div>

---

## 待办即工作台

在传统待办工具里，记下 Todo 只是开始——你还得切回聊天软件翻上下文、打开终端或 IDE 查文档改代码、再手写回复。在 Zeno 里，**每一条待办本身就是一个绑定了所在工作区安全边界的 Agent 工作台**：

1. **按 Agent 状态分组、带全量上下文与可视化附件进场**：待办按当前状态自动归入 **轮到你 / Zeno 正在处理 / 待办** 并附带运行与完成动效；原消息前后对话窗口与飞书 / 企微 / 微信 / 邮件附件以图片缩略图与分类文件卡片挂在待办下，图片、PDF、Office 文档、电子表格、Markdown 与代码均支持内联预览。
2. **无模式直接动手干活**：直接在待办底部发指令（配备统一模型选择器与镜头光圈推理深度旋钮）——默认零 Git 开销只读直通已登记的代码仓（也可手选本机任意文件夹）；排查问题、核对文档直接答复，需要改代码时 Agent 在同回合内按需拉出隔离 Git Worktree 分支（`zeno_prepare_worktree`）修改并跑通测试，不污染主分支、不断原生 `--resume`。
3. **紧凑执行轨迹、随时插话与下一步建议**：思考推理、读写文件、运行命令与拉分支动作按时间单行穿插展示（点击可内联展开入参、修改与输出）；运行中按 `Enter` 自动入队排队续跑，按 `⌘/Ctrl+Enter` 立即中断改向。Agent 停下时还会给出你最可能发送的下一句建议（可一键发送或先编辑），并自动沉淀你在这个工作区的常用指导习惯。
4. **顶部结果抽屉、贴合你语气的回复草稿与发布锁**：活干完后，交付文件与贴合你平时发消息语气的回复草稿集中收进右上角可折叠的**结果**面板；确认或微调（`E`）后按 `⌘⇧C`（Windows / Linux `Ctrl+Shift+C`）即可复制回复并标为完成。除非你明确点名合并、推送或发布，`git push` 始终锁定。

---

## 核心特性

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>🗂️ 本地优先 &amp; 轻量工作区</h3>
      <p>全部状态落在本地纯文件（<code>todos/*.md</code>、<code>inbox/</code>、<code>memory/</code>）。开箱即用一个零配置的默认空间，只在需要时新建<strong>隔离工作区</strong>：隔离工作区之间、以及与默认空间之间互不可见（代码仓、收件箱、待办、记忆、笔记），普通空间则互通；绑定到工作区的运行与对话中，本地 MCP 拒绝跨工作区调用。不再需要隔离时，可随时把工作区合并回默认空间（合并向导或 <code>zeno-domains merge</code>）。</p>
    </td>
    <td width="50%" valign="top">
      <h3>✅ 默认人在回路、可控沙箱与发布锁</h3>
      <p>采集器全部只读，凭据只存系统凭据库（macOS 钥匙串 / Windows 凭据管理器）或环境变量。Agent 会话默认在授权工作区沙箱内运行，对外发消息、push/PR 及修改已有笔记必须由你明确拍板。回复「好的 / 继续」仅授权改代码与跑测试，除非你明确点名合并、推送或发布，否则 <code>git push</code> 保持锁定（见 <a href="SECURITY.md">安全模型</a>）。</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>🛠️ 待办内联工作台与无模式编码</h3>
      <p>在待办右侧直接打开内联工作台：按 <strong>轮到你 / Zeno 正在处理 / 待办</strong> 分组并带运行动效、图片缩略图与分类文件卡片、右上角可折叠<strong>结果</strong>面板、贴合你平时语气的回复草稿（支持按工作区填写回复要求）与下一步建议。Agent 默认只读直通工作区代码仓或任意自选本地目录，需改代码时同回合按需拉出隔离 Git Worktree（<code>zeno_prepare_worktree</code>），不断原生 <code>--resume</code>。</p>
    </td>
    <td width="50%" valign="top">
      <h3>💬 问 Zeno 派活并汇报</h3>
      <p>在<a href="docs/zh-CN/ask-zeno.md">问 Zeno</a> 中不限数量并行运行多条独立对话，共享紧凑穿插的执行轨迹（实时耗时、思考与工具单行穿插展开）、服务端 FIFO 排队与中断续发（<code>Enter</code> 入队、<code>⌘/Ctrl+Enter</code> 中断发送）与对话式配置引导。说一声要做什么，Zeno 就在那条待办自己的会话或新的<strong>子话题</strong>里开工，可同时做几件，做完回来汇报；方案要你点批准才执行。Fast Brain 对话运行在内置的 Pi worker 上。</p>
      <p>也可以用说话代替打字：<a href="docs/zh-CN/configuration.md#语音输入">语音输入</a>在 Mac 本机转写（macOS 26 及以上），手机上同样可用。</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>🔌 自选 AI 引擎、镜头模型选择器与执行器插件</h3>
      <p>统一支持 <strong>Claude Code（<code>claude</code>）、Antigravity（<code>agy</code>）、Codex CLI（<code>codex</code>）、OpenCode（<code>opencode</code>）、Fast Brain（<code>fast</code>）</strong>，通过执行器插件支持 <strong><a href="docs/zh-CN/coding-runners.md#t3-code">T3 Code</a></strong>，以及拖入即装的 <a href="docs/zh-CN/coding-runners.md"><code>zeno-runner-v1</code> 外部执行器插件包</a>（SHA-256 校验、原地升级失败自动回退）。全新统一模型选择器支持动态拉取 Claude Code / Codex / Antigravity 的真实模型与推理深度列表，配合光圈刻度旋钮、按执行器保存默认模型与会话中途切换。</p>
    </td>
    <td width="50%" valign="top">
      <h3>⚡ 分钟级分拣、数据源与微信采集插件</h3>
      <p>每个数据源都是<strong>设置 → 数据源</strong>中的一条连接：同一工作区可接多个 GitHub / GitLab / CNB / 钉钉 / Slack 连接，支持飞书、企微长连接、邮件，以及微信（队列投递或拖入安装的 <a href="docs/design/collector-plugins.md"><code>zeno-collector-v1</code> 采集插件</a>，去重、隐私黑名单、脱敏与分流仍在 Zeno 内执行）。私聊与 <code>@我</code> 在 2–5 分钟内触达 AI 分拣，微信支持搜索勾选群聊与 <strong>AI 自动归类</strong>（预览后才应用保存）。</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>📓 个人记忆、自学习习惯与 Obsidian 库</h3>
      <p>记忆按语义分组（待裁决、约定、承诺与已知事实），并能从你在待办会话中的反馈自动学习<a href="docs/design/owner-habits.md">协作习惯</a>——附带你的原话依据、支持自我纠偏与一键撤销。普通空间可共用一个本地 Obsidian 库，隔离工作区使用独立文件夹（<code>config/notes.json</code>），支持增量全文索引、MCP 笔记工具、一键导出、修改已有笔记走审批提案与可选只读记忆镜像。</p>
    </td>
    <td width="50%" valign="top">
      <h3>📱 可选远程访问与安卓伴侣 App</h3>
      <p>默认关闭的独立本地监听端口（<code>127.0.0.1:3723</code>），配合 Tailscale Serve 等私有网络实现 HTTPS 访问——无云端账号、无中转服务器。在<strong>设置 → 远程访问</strong>用 10 分钟一次性二维码配对手机，支持分级权限（<code>read</code> / <code>operate</code> / <code>approve</code>）、基于内容哈希的审批防篡改、随时撤销与审计日志。原生安卓端（<code>mobile/</code>，可在 Releases 直接下载预编译 APK 或本地自编译）支持指纹锁、后台 SSE 提醒、带附件的问 Zeno 对话、子话题、实时会话跟进与方案审批、待办管理、折叠屏双栏与控制台强调色同步（见<a href="docs/design/remote-access.md">设计文档</a>）。</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>📊 用量分析与日志诊断</h3>
      <p>交互式<strong>用量</strong>页按用途、工作区、模型与服务商拆解 Token 消耗（点击柱状图或明细行可联动筛选）；<strong>设置 → 运行状态 → 日志与诊断</strong>提供规范日志级别过滤、检索、近 7 天错误告警汇总与自动脱敏的 Markdown 诊断包。</p>
    </td>
    <td width="50%" valign="top">
      <h3>🏷️ 标签、主题、全局搜索与免打扰</h3>
      <p>待办支持 <code>#标签</code>，今日视图可按标签一键筛选；浅色 / 深色 / 跟随系统主题自动同步桌面端窗口外观，主题色跟随你的 Zeno 标志，支持列表密度调节、可折叠图标窄栏与自定义工作区图标、全局搜索浮窗（<code>⌘K</code> / <code>Ctrl+K</code>）、免打扰时段、HTTP 代理与时区，以及一键无凭据导出（Markdown / JSON）。</p>
    </td>
  </tr>
</table>

> **平台支持：** **macOS**（`arm64` Apple Silicon 与 `x64` Intel 托盘桌面端、钥匙串、Apple 日历、PDFKit）、**Windows**（`x64` NSIS 安装包与独立 `.zip`、Windows 凭据管理器、内置 PDF 文本提取，无 Apple 日历）、**Linux**（`x64` 实验性 `AppImage` / `.deb` 与独立 `.tar.gz`，Token 走环境变量，PDF 支持 `pdftotext` / 内置提取，无 Apple 日历），以及 **Android 13+**（`arm64-v8a` 伴侣 APK，可从 GitHub Releases 直接下载或由 `mobile/` 自编译，通过 Tailscale Serve 等私网连接远程端口）。

---

## 快速开始

### 1. 直接下载安装包（推荐，无需编译）

从 **[GitHub Releases](../../releases)** 页面下载对应平台的预编译包——不需要拉源码，也无需安装 Rust 或 Node.js：

- **macOS（`arm64` Apple Silicon / `x64` Intel）**：下载 `Zeno-*-mac-arm64.dmg`（Apple Silicon）或 `Zeno-*-mac-x64.dmg`（Intel），将 `Zeno.app` 拖入「应用程序」。因当前版本使用 ad-hoc 自签名（无 Apple 开发者证书与公证），首次打开前请在终端执行一次：
  ```bash
  xattr -cr /Applications/Zeno.app
  ```
- **Windows（`x64`）**：下载 `Zeno-*-win-x64.exe`（未签名 NSIS 安装包，首次安装若 SmartScreen 拦截请点「更多信息 → 仍要运行」），或下载 `zeno-*-win32-x64.zip`（CLI + Web 控制台）。
- **Linux（`x64`）**：下载 `Zeno-*-linux-*.AppImage` / `.deb`（实验性桌面端），或下载 `zeno-*-linux-x64.tar.gz`（CLI + Web 控制台）。
- **Android 13+（`arm64-v8a`）**：下载 `Zeno-*-android-arm64.apk`（使用独立开源发布密钥签名的伴侣 App，配合**设置 → 远程访问**与 Tailscale Serve 扫码配对）；也可按下方说明用本机密钥自行编译签名。
- **命令行 + Web 压缩包**（`darwin-arm64` / `darwin-x64` / `linux-x64` / `win32-x64`）：
  ```bash
  # macOS / Linux
  tar -xzf zeno-*.tar.gz && cd zeno-*
  ./bin/zeno-server --demo    # 体验演示模式：http://127.0.0.1:3721

  # Windows（解压 zeno-*-win32-x64.zip 后在 PowerShell 运行）
  .\bin\zeno-server.exe --demo
  ```

首次启动后确认[独立数据目录](docs/zh-CN/configuration.md)（默认 `~/ZenoData`），在欢迎向导中一步选好已检测到的本机 AI CLI（如 Claude Code / `agy`）或直接内联配置 **Fast Brain**（内置 DeepSeek、OpenRouter、OpenAI、Anthropic、Gemini 与本地 Ollama 预设，API Key 直存系统凭据库；详见 [docs/zh-CN/ai-engines.md](docs/zh-CN/ai-engines.md)）。无需先配置工作区，所有内容默认进入同一个默认空间。完成后将直接进入**问 Zeno**，通过自然对话即可接入数据源、设置微信分流规则，并按需创建隔离工作区（需填密钥或扫码/OAuth 授权时自动弹出内联配置卡片，原始凭据绝不进入对话上下文）；你也可以随时在**设置 → 数据源**（数据源与隔离工作区）与**设置 → AI 引擎**中手动配置。仅在接入飞书或企业微信时才分别需要安装 `lark-cli` 或 `wecom-cli`。

### 2. 从源码构建

**环境要求：** macOS、Windows 或 Linux、**Rust ≥ 1.89**、**Node.js ≥ 22.19**、**pnpm**（`corepack enable`）。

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
cd pi-worker; pnpm install --frozen-lockfile; pnpm build; cd ..
.\backend\target\release\zeno-server.exe --demo   # http://127.0.0.1:3721
```

演示模式运行在一次性目录（`$TMPDIR/zeno-demo`），内置示例工作区与待办；所有采集器关闭、AI 自动分拣暂停，不抓数据也不产生费用。

使用你自己的数据目录（默认 `~/ZenoData`，可通过 `ZENO_ROOT` / `--root` 指定）：

```bash
backend/target/release/zeno-runtime init-root --root ~/ZenoData
ZENO_ROOT=~/ZenoData backend/target/release/zeno-server   # 打开 http://127.0.0.1:3721

export ZENO_ROOT=~/ZenoData PATH="$PWD/backend/target/release:$PATH"
zeno-sync     # 增量采集（--only <工作区|连接 id|wechat|feishu|slack>）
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

<details>
<summary><strong>展开查看：安卓伴侣 App（可选，本机自签构建）</strong></summary>

如果希望使用你自己的本地密钥签名（而非直接安装 GitHub Releases 预编译 APK），可按以下方式从 `mobile/` 自行编译。环境要求：**JDK 17**、**Android SDK**（`ANDROID_HOME`）、**Node.js ≥ 22.19** 与 **pnpm**。

```bash
./mobile/scripts/build-apk.sh      # 使用本机自建密钥签名生成 mobile/dist/zeno.apk
```

随后在控制台打开**设置 → 远程访问**，用 Tailscale Serve 将 `127.0.0.1:3723` 暴露到你的私网（`tailscale serve --bg http://127.0.0.1:3723`），在手机上安装 `mobile/dist/zeno.apk` 并扫描一次性二维码即可配对。安全边界与权限说明见 [docs/design/remote-access.md](docs/design/remote-access.md) 与 [SECURITY.md](SECURITY.md)。

</details>

---

## 系统架构

```mermaid
flowchart LR
    subgraph Sources["外部信号源（只读）"]
        S1["飞书 · 企业微信 · 钉钉 · Slack · 微信队列 / 插件"]
        S2["GitHub · GitLab · CNB · 本地 Git"]
        S3["IMAP · Exchange EWS 邮件"]
    end

    subgraph Local["你的本机（本地优先）"]
        C["zeno-sync & 事件路由<br/>（本地预筛 · 2–5 分钟分拣）"]
        D[("隔离数据目录<br/>~/ZenoData<br/>inbox/ · todos/ · memory/")]
        V[("本地 Obsidian 库<br/>（可共用或按工作区独立 · 可选）")]
        M["本地 MCP 服务<br/>（zeno-mcp · 工作区校验）"]
        UI["React 控制台 (:3721)<br/>待办工作台 · 问 Zeno · 桌面端"]
        RL["远程监听端口 (:3723 · 默认关闭)<br/>分级令牌 · 白名单 · 审计日志"]
    end

    subgraph AI["你选择的 AI 引擎与执行器"]
        E["Claude Code · Antigravity<br/>Codex · OpenCode · Fast Brain"]
        R["无模式会话执行器与子话题<br/>（内置 CLI · fast · zeno-runner-v1）"]
    end

    P["安卓伴侣 App (mobile/)<br/>Tailscale Serve HTTPS · 指纹锁"]

    S1 & S2 & S3 --> C
    C --> D
    D <--> V
    D <--> M
    V <--> M
    M <--> E
    D <--> UI
    P <-->|"私有网络 (Tailscale)"| RL
    RL <--> D
    UI -. "显式人工拍板" .-> E & R
    RL -. "哈希校验拍板" .-> E & R
```

**本地 MCP（服务名 `zeno`，工具 `zeno_*`）：** **stdio** 使用 `backend/target/release/zeno-mcp --root /path/to/data` · **Streamable HTTP** 在控制台运行时访问 `POST http://127.0.0.1:3721/mcp`。

---

## 界面预览

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/assets/console-ask-zh.png" alt="问 Zeno 对话工作区" width="100%" />
      <p align="center"><strong>问 Zeno</strong> —— 并发多对话、紧凑穿插执行轨迹、服务端排队与中断续发、附件内联预览、派活用的子话题与一键导出 Obsidian。</p>
    </td>
    <td width="50%" valign="top">
      <img src="docs/assets/console-settings-zh.png" alt="设置" width="100%" />
      <p align="center"><strong>设置</strong> —— 通用偏好（深浅主题、免打扰、代理时区、快捷键与导出）、数据源连接、微信群聊勾选与 AI 自动归类、隔离工作区、远程访问与 Obsidian 本地库配置。</p>
    </td>
  </tr>
</table>

---

## 许可证

本项目以 [Apache License 2.0](LICENSE) 发布，版权归 Zeno contributors 所有（见 [NOTICE](NOTICE)）。
