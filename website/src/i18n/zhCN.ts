import type { SiteCopy } from "./types";

export const ZH_CN_COPY: SiteCopy = {
  nav: {
    workflow: "待办工作台",
    deliverables: "真实交付",
    ecosystem: "连接生态",
    security: "安全边界",
    quickstart: "快速开始",
    faq: "常见问题",
    download: "下载体验",
    themeLabel: "切换深浅主题",
    langLabel: "Switch to English",
  },
  hero: {
    titleLine1: "消息归拢成待办，",
    titleLine2: "点开直接把活干完。",
    subtitle: "飞书、企微、钉钉、Slack、邮件和 Git 的消息都留在本机。Zeno 查上下文、改代码、拟好回复，等你拍板。",
    ctaMac: "下载 macOS 版",
    ctaWin: "Windows / CLI",
  },
  funnel: {
    heading: "把几百条多渠道消息，筛成几件值得拍板的事。",
    countBefore: "条新消息",
    countAfter: "件待办",
    steps: [
      "只读采集器把各渠道的消息和附件存进 ~/ZenoData。",
      "例行通知由本地规则在本机过滤，不会进入你的待办。",
      "留下的每件事都标好来源、所属域和优先级，点开就能处理。",
    ],
    signals: [
      { source: "github", text: "nightly 构建已通过", muted: true },
      { source: "feishu", text: "周远 @你：登录单测超时" },
      { source: "mail", text: "云服务月度账单回执", muted: true },
      { source: "wecom", text: "试点客户：私有化报价咨询" },
      { source: "dingtalk", text: "行政通知：周五消防演练", muted: true },
      { source: "feishu", text: "林晓：Q3 路线图求拍板" },
      { source: "github", text: "dependabot 例行扫描", muted: true },
      { source: "mail", text: "河畔口腔：明天复诊确认" },
      { source: "gitlab", text: "release 镜像打包完成", muted: true },
      { source: "cnb", text: "机器人自动合并通知", muted: true },
    ],
    decisions: [
      {
        source: "feishu",
        sender: "周远 · 澄光平台组",
        domain: "工作",
        domainTone: "work",
        priority: "P1",
        age: "5 分钟前",
        summary: "修复 CI 里偶发超时的 auth_session_refresh 单测并回复群",
      },
      {
        source: "wecom",
        sender: "卵石试点客户群",
        domain: "副业",
        domainTone: "side",
        priority: "P1",
        age: "18 分钟前",
        summary: "核对 Obsidian 定价笔记，回复私有化部署授权档位",
      },
      {
        source: "feishu",
        sender: "林晓 · 路线图群",
        domain: "工作",
        domainTone: "work",
        priority: "P1",
        age: "42 分钟前",
        summary: "审阅 Q3 路线图 PDF 附件并确认里程碑排期",
      },
      {
        source: "mail",
        sender: "河畔口腔",
        domain: "个人",
        domainTone: "personal",
        priority: "P2",
        age: "1 小时前",
        summary: "确认明天上午的复诊时间并回复诊所",
      },
    ],
  },
  deliverables: {
    heading: "每条待办都是就绪的工作台，交付结果而非空谈。",
    subheading:
      "翻聊天记录、开终端切分支、写回复，都在同一个视图里完成。",
    cards: [
      {
        tag: "无模式编码 · Git Worktree",
        title: "按需拉出隔离分支改码跑单测",
        description:
          "默认只读直通代码仓；一旦需要改动，同回合自动拉出隔离 Git Worktree 分支修改并跑通测试，绝不污染你正在开发的主工作区。",
        source: "feishu",
        sender: "周远",
        channel: "飞书 · 澄光平台组",
        inbound: "auth_session_refresh 单测今天又偶发超时了两次，帮忙看下是不是时钟偏移？",
        trace: [
          "读取 platform-api/tests/auth_session_refresh.rs",
          "zeno_prepare_worktree -> 分支 fix/auth-clock-skew",
          "cargo test -p platform-api (4/4 通过 · 4 秒)",
        ],
        artifactLabel: "分支与群回复就绪",
        artifactMeta: "fix/auth-clock-skew",
        artifactBody:
          "@周远 已在隔离分支改为 MockClock::advance(80ms) 消除 Runner 抖动，本地 4 项单测全绿，确认后我推 PR。",
        actionPrimary: "复制并完成",
        actionSecondary: "查看代码改动",
      },
      {
        tag: "单域隔离 · 本地 Obsidian 库",
        title: "检索本域知识库拟定有据回复",
        description:
          "每个工作域可绑定独立的本地 Obsidian 库，支持增量全文检索与记忆关联；跨域调用在本地 MCP 层直接硬拦截。",
        source: "wecom",
        sender: "陈总",
        channel: "企微 · 卵石试点客户群",
        inbound: "咱们私有化内网版支持按并发席位阶梯授权吗？交付周期大概多久？",
        trace: [
          "zeno_mcp 单域校验通过：当前域 [副业]",
          "zeno_search_notes -> 定价与私有化交付手册.md",
          "生成带笔记引用出处的客户答复草稿",
        ],
        artifactLabel: "草稿已关联 1 篇本地笔记",
        artifactMeta: "Obsidian · 副业库",
        artifactBody:
          "陈总好，内网版支持 20 / 50 / 不限席位三档年度授权，标准 Docker 离线包 3 个工作日内即可完成交付联调。",
        actionPrimary: "复制并完成",
        actionSecondary: "打开源笔记",
      },
      {
        tag: "问 Zeno · 并发对话与随时插话",
        title: "多会话并行推进，运行中随时插话改向",
        description:
          "不限数量并行运行多条任务会话，紧凑单行轨迹实时展示耗时与参数；运行中按 Enter 入队续跑，按 ⌘+Enter 即刻中断改向。",
        source: "antigravity",
        sender: "问 Zeno 并发工作区",
        channel: "3 条会话并行运行中",
        inbound: "对比近期变更日志，整理升级迁移清单并导出到工作域 Obsidian 周报目录。",
        trace: [
          "并行子任务 1：扫描 backend/ 与 desktop/ 变更提交",
          "并行子任务 2：核对 docs/MIGRATING.md 兼容性章节",
          "生成笔记写入提案 -> 等待人工审批落盘",
        ],
        artifactLabel: "笔记写入提案待审批",
        artifactMeta: "memory/weekly-notes.md",
        artifactBody:
          "已汇总 12 项核心改动与升级注意事项。批准后将写入本域 Obsidian 库，已有文件内容修改前可逐行对比差异。",
        actionPrimary: "批准写入笔记",
        actionSecondary: "微调内容",
      },
    ],
  },
  ecosystem: {
    heading: "保留你熟悉的沟通渠道，自选本机 AI 引擎。",
    subheading:
      "无需说服团队换工具，也无需绑定单一模型账单——直接复用你已订阅的 AI 编程 CLI 或本地模型。",
    viewAll: "查看完整支持清单",
    dialogTitle: "支持的消息源、AI 引擎与本地协议",
    closeLabel: "关闭弹窗",
    groups: [
      {
        title: "只读信号采集源（按域隔离）",
        items: [
          { id: "feishu", name: "飞书 (Feishu / Lark)" },
          { id: "wecom", name: "企微长连接 (WeCom)" },
          { id: "dingtalk", name: "钉钉 (DingTalk)" },
          { id: "slack", name: "Slack" },
          { id: "mail", name: "IMAP / Exchange EWS 邮件" },
          { id: "github", name: "GitHub Issues & PR" },
          { id: "gitlab", name: "GitLab" },
          { id: "cnb", name: "CNB 代码托管" },
          { id: "local", name: "本地 Git 仓库与 Apple 日历", badge: "日历仅 macOS" },
        ],
      },
      {
        title: "可插拔 AI 引擎与会话执行器",
        items: [
          { id: "claude", name: "Claude Code (claude)" },
          { id: "antigravity", name: "Antigravity (agy)" },
          { id: "codex", name: "Codex CLI (codex)" },
          { id: "opencode", name: "OpenCode (opencode)" },
          { id: "fast", name: "Fast Brain (DeepSeek / OpenAI / Gemini / Ollama)" },
        ],
      },
      {
        title: "本地知识库与开放扩展协议",
        note: "任何支持 stdio 或 Streamable HTTP MCP 的客户端均可受控接入单域工具集（zeno_*），外部执行器可通过 zeno-runner-v1 协议扩展。",
        items: [
          { id: "obsidian", name: "Obsidian 本地笔记库（按域独立绑定）" },
          { id: "mcp", name: "本地 MCP 服务 (stdio & HTTP :3721/mcp)" },
        ],
      },
    ],
  },
  control: {
    heading: "没有你的拍板，任何消息与改动都不会发出去。",
    subheading:
      "把 Agent 放进真实工作流的前提是确定性的边界：纯本地文本存储、硬隔离域校验、对外写操作 100% 人工确认。",
    gateTitle: "回复草稿 · 飞书 · 澄光平台组",
    gateChannel: "待你拍板",
    gateDone: "已复制并完成",
    gateWaiting: "所有采集器均为只读 · Agent 无对外发送凭据",
    gateDraft:
      "@周远 auth_session_refresh 偶发超时已定位修复（分支 fix/auth-clock-skew），本地 4 项单测全绿，确认后我就推 PR，下午合入预发。",
    gatePrimary: "复制并标为完成",
    gateSecondary: "按 E 微调草稿",
    pillars: [
      {
        title: "纯本地 Markdown 数据真源",
        body: "全部收件箱快照、待办（todos/*.md）与长期记忆均以纯文件落在 ~/ZenoData，随时用任意编辑器审计或无凭据一键导出。",
      },
      {
        title: "MCP 层单域硬隔离校验",
        body: "工作、副业、个人拥有各自独立的目录、采集器与 Obsidian 库；zeno-mcp 在进程级强制校验域令牌，彻底杜绝跨域串味。",
      },
      {
        title: "凭据直存系统钥匙串与可控沙箱",
        body: "Token 与密钥只保存在 macOS 钥匙串、Windows 凭据管理器或环境变量，绝不写入提示词上下文或配置文件。",
      },
    ],
  },
  quickstart: {
    heading: "Apache 2.0 开源免费，30 秒启动本机演示。",
    subheading:
      "无云端席位费、不截留任何对话数据。直接下载桌面安装包，或一行命令启动内置虚拟数据的演示模式体验完整工作台。",
    badge: "开源本地版 · Apache 2.0",
    priceMain: "免费开源",
    priceUnit: "自带 AI CLI 订阅或本地 Ollama",
    bullets: [
      "完整桌面端（macOS arm64 托盘应用 / Windows x64 安装包 / Linux AppImage）",
      "支持全部渠道预筛、待办内联工作台、隔离 Git Worktree 与问 Zeno 并发对话",
      "中途无缝切换 Claude Code、Antigravity、Codex、OpenCode 与 Fast Brain",
      "内置零配置 --demo 演示沙盒：不连真实账号即可体验",
    ],
    tabs: [
      {
        id: "mac",
        label: "macOS (Apple Silicon)",
        note: "下载 Zeno-mac-arm64.dmg 拖入应用程序；当前为自签名包，首次启动前执行一次：",
        command: "xattr -cr /Applications/Zeno.app && open /Applications/Zeno.app",
      },
      {
        id: "win",
        label: "Windows (x64)",
        note: "下载 Zeno-win-x64.exe 安装，或解压独立压缩包在 PowerShell 启动演示沙盒：",
        command: ".\\bin\\zeno-server.exe --demo",
      },
      {
        id: "cli",
        label: "CLI 演示 / 源码构建",
        note: "解压 CLI + Web 预编译包直接打开 http://127.0.0.1:3721 体验虚拟数据：",
        command: "./bin/zeno-server --demo --locale zh-CN",
      },
    ],
    copyBtn: "复制命令",
    copiedBtn: "已复制",
    releasesCta: "前往 GitHub Releases 下载安装包",
  },
  faq: {
    heading: "常见问题",
    items: [
      {
        q: "Zeno 会自动替我在飞书、企微或邮件里发消息吗？",
        a: "绝不会。Zeno 的所有采集器均为纯只读设计，Agent 只在本地待办内生成回复草稿或准备隔离 Git 分支；对外发送消息、推送远端分支或修改已有 Obsidian 笔记都必须由你明确按键确认。",
      },
      {
        q: "使用 Zeno 需要额外付费吗？如何接入 AI 模型？",
        a: "Zeno 本身以 Apache 2.0 协议开源免费。你可以直接复用本机已登录的 Claude Code、Antigravity (agy)、Codex CLI、OpenCode，或在内置 Fast Brain 中填入 DeepSeek、OpenRouter、OpenAI、Anthropic、Gemini API Key，也可以完全离线连接本地 Ollama。",
      },
      {
        q: "我的聊天记录和代码会被上传到第三方服务器吗？",
        a: "所有采集、本地规则预筛、待办存储（~/ZenoData）与 MCP 服务均运行在你的本机。只有在你打开某条待办或唤醒 AI 分拣时，相关上下文才会直接发往你自己配置的 AI 引擎（连接本地 Ollama 时数据 100% 不出本机）。",
      },
      {
        q: "Agent 在待办里改代码时，会弄乱我正在开发的 Git 分支吗？",
        a: "不会。Agent 默认以只读方式查阅代码仓；一旦需要修改文件跑测试，会调用 zeno_prepare_worktree 在同回合拉出独立的 Git Worktree 分支操作，你当前主目录的未提交改动与分支状态完全不受影响。",
      },
      {
        q: "工作、副业和个人的消息混在一台电脑上如何防止串域？",
        a: "每个域拥有独立的 inbox/、todos/、memory/ 与专属 Obsidian 库配置。本地 MCP 服务为每次会话绑定单一域上下文，任何尝试读取或搜索其它域数据的工具调用都会被底层直接拒绝。",
      },
      {
        q: "不配置任何账号能先体验界面和工作流吗？",
        a: "可以。直接运行 zeno-server --demo 即可在临时沙盒目录启动完整控制台，内置虚拟的今日聚焦待办与上下文；期间所有采集器与自动分拣均处于关闭状态。",
      },
    ],
  },
  footer: {
    closingTitle: "打开属于你的本机待办工作台。",
    closingCta: "立即获取 Zeno",
    colProduct: "产品导览",
    colArchitecture: "工程与文档",
    linksProduct: [
      { label: "待办工作台演示", href: "#demo" },
      { label: "信号筛选", href: "#funnel" },
      { label: "真实交付能力", href: "#deliverables" },
      { label: "消息源与 AI 引擎", href: "#ecosystem" },
      { label: "快速开始", href: "#quickstart" },
    ],
    linksArch: [
      { label: "人在回路安全边界", href: "#security" },
      { label: "常见问题", href: "#faq" },
      { label: "使用文档 (docs/)", href: "#quickstart", repoKey: "docsUrl" },
      { label: "安全模型 (SECURITY.md)", href: "#security", repoKey: "securityUrl" },
      { label: "Apache 2.0 许可证", href: "#quickstart", repoKey: "licenseUrl" },
    ],
    copyright: "© 2026 Zeno Contributors. 本地优先 · 人在回路。",
    license: "基于 Apache License 2.0 开源发布",
  },
};
