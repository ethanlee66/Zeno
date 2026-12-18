// First-run welcome panel, demo banner and "what to do next" empty states.
const onboarding = {
  welcome: {
    aria: "欢迎使用 Zeno",
    title: "欢迎使用 Zeno",
    subtitle: "你的个人 Agent：替你盯消息、理待办。",
    language: "界面语言",
    pitch: [
      { title: "采集", body: "只读拉取微信、飞书、邮件、代码仓库等渠道的增量消息。" },
      { title: "分拣", body: "去噪归类，整理进各域待办。" },
      { title: "你来拍板", body: "任何对外操作（发消息、合并、改配置）都要你明确批准。" },
    ],
    engines: "检测到的 AI 引擎",
    enginesLoading: "正在检测本机 AI CLI…",
    enginesFailed: "无法检测 AI 引擎，可稍后在「设置 → AI 引擎」中查看",
    enginesNone: "未检测到本机 AI CLI。无需安装 CLI 也可直接在「设置 → AI 引擎 → Fast Brain」填 API Key 或 Ollama 上手。",
    installed: "已安装",
    notDetected: "未检测到",
    setup: "1. 配置我的域与数据源",
    setupHint: "推荐顺序：先建域与数据源 → 再配 AI 引擎（CLI 或 Fast Brain API Key）→ 可选配置任务会话执行器。",
    setupBrain: "2. 配置 AI 引擎（CLI / API Key）",
    setupRunner: "3. 配置任务会话执行器（可选）",
    demo: "先看看演示",
    demoHint: "演示是一个独立的服务与数据目录，不会动你的配置。在终端运行：",
    copy: "复制命令",
    copied: "已复制",
    dismiss: "不再显示",
    close: "关闭",
  },
  demo: {
    banner: "演示数据 · 这里的内容都不是真实的；AI 自动分拣已暂停",
    howTo: "如何正式开始？",
    howToBody: "退出演示服务，在终端运行不带 --demo 的命令，即可用你自己的数据目录启动：",
  },
  empty: {
    title: "这里还空着",
    body: "Zeno 会把采集到的消息分拣成待办。现在可以先这样开始：",
    quickAdd: "手动新增一条待办",
    dropFile: "把聊天记录文件放进",
    dropFileSuffix: "，下次同步时导入",
    configure: "配置域与数据源",
  },
};

export default onboarding;
