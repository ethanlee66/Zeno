// The panel under the menu bar icon.
const tray = {
  waiting: (_n: number) => "件等你",
  clear: "都处理好了",
  noneWaiting: "没有等你的事",
  kinds: { permission: "需要授权", plan: "等你批准方案", question: "等你回答", finished: "已完成", failed: "失败" },
  openZeno: "打开 Zeno",
  overdue: (n: number) => `逾期 ${n}`,
  dueTick: (time: string, title: string) => `${time} ${title}`,
  more: (n: number) => `还有 ${n} 件`,
  loadFailed: "没能读取详情",
  actionFailed: "没有成功，请再试一次",
  retry: "重试",
  permission: {
    allow: "允许",
    allowSession: "本次对话都允许",
    deny: "拒绝",
    readAll: "打开看全文",
    timeLeft: (clock: string) => `${clock}后自动拒绝`,
    open: "打开处理",
  },
  question: { open: "打开回答", own: "我来说…" },
  plan: { read: "打开看方案", approve: "按方案做", approved: "已批准，开始做了" },
  finished: { see: "看结果", done: "标记完成", back: "放回待办", got: "知道了", isDone: "已标记完成", undo: "撤销" },
  failed: { see: "看看原因" },
  running: {
    label: "正在处理",
    steps: (n: number, clock: string) => (n ? `第 ${n} 步 · ${clock}` : clock),
    thinking: "正在思考",
    responding: "正在写回复",
  },
  fix: "去处理",
  add: { placeholder: "记一条待办", aria: "记一条待办", added: "已记下", addedTo: (workspace: string) => `已记到「${workspace}」` },
};

export default tray;
