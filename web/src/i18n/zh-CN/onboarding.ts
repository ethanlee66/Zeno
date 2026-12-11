// First-run welcome panel, demo banner and "what to do next" empty states.
const onboarding = {
  welcome: {
    aria: "欢迎使用 Zeno",
    title: "欢迎使用 Zeno",
    subtitle: "你的个人 AI 幕僚：替你盯消息、理待办、写简报。",
    language: "界面语言",
    pitch: [
      { title: "采集", body: "只读拉取微信、飞书、邮件、代码仓库等渠道的增量消息。" },
      { title: "分拣", body: "去噪归类，整理进各域待办与每日简报。" },
      { title: "你来拍板", body: "任何对外操作（发消息、合并、改配置）都要你明确批准。" },
    ],
    engines: "检测到的 AI 引擎",
    enginesLoading: "正在检测本机 AI CLI…",
    enginesFailed: "无法检测 AI 引擎，可稍后在「设置 → AI 引擎」中查看",
    enginesNone: "未检测到 AI CLI。采集与待办照常可用；安装后在「设置 → AI 引擎」中选择即可开启自动分拣。",
    installed: "已安装",
    notDetected: "未检测到",
    setup: "配置我的域",
    setupHint: "从示例模板开始，改成你自己的工作域与数据源后保存。",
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
    briefTitle: "还没有简报",
    briefBody: "配置好数据源后，后台会自动分拣并生成每日简报；也可以现在手动触发一次。",
    briefAction: "前往「设置 → 运行状态」生成",
  },
};

export default onboarding;
