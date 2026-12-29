import type { Attention, Connection, LinkErrorCode } from "../modules/zeno-link/src/ZenoLink.ts";
import * as engine from "./i18n/engine.ts";
import * as files from "./i18n/files.ts";
import * as session from "./i18n/session.ts";
import * as todos from "./i18n/todos.ts";
import type { Notice } from "./logic/chatter.ts";
import { isPlanReady, type Card, type Target } from "./logic/model.ts";
import type { Outcome, SessionPhase } from "./logic/results.ts";
import { WAITING_STEP, canonicalTool } from "./logic/trace.ts";
import { largestUnit } from "./logic/time.ts";

type AlertType = Exclude<Attention["type"], "resolved">;

const zh = {
  engine: engine.zh,
  files: files.zh,
  session: session.zh,
  todos: todos.zh,
  common: {
    back: "返回",
    retry: "重试",
    cancel: "取消",
    untitled: "未命名任务",
    missing: "找不到这一项，它可能已经删除。",
    loadFailed: "没能读取，请检查连接。",
    stale: "没能刷新，内容可能不是最新的。",
    loading: "正在读取",
    starting: "正在启动",
  },
  lock: {
    unlock: "解锁",
    prompt: "解锁 Zeno",
    ask: "打开时验证指纹",
    after: { minute: "离开 1 分钟后", hour: "离开 1 小时后", never: "从不" },
    changePrompt: "确认更改",
    always: "批准任务和授权时，每次都会验证。",
    approvePrompt: "确认批准",
    allowPrompt: "确认允许",
    needed: "请先在系统设置里设置锁屏密码，再使用 Zeno。",
    settings: "打开系统设置",
  },
  pair: {
    intro: "在电脑的 Zeno 设置里打开“远程访问”，添加设备后扫描二维码。",
    revoked: "电脑已解除和这部手机的配对，请重新扫码。",
    scan: "扫码配对",
    again: "重新扫码",
    pairing: "正在配对…",
    notZeno: "这不是 Zeno 的配对码。",
    camera: "需要相机权限才能扫码。",
    cameraSettings: "去允许",
    cameraFailed: "相机打不开，请重试。",
    errors: {
      bad_code: "这个二维码无法识别，请重新扫码。",
      pairing_invalid: "二维码已失效或已被使用，请在电脑上重新生成。",
      rate_limited: "尝试太频繁，请一分钟后再试。",
      dns_failed: "找不到这台电脑的地址，请检查手机网络。如果用 Tailscale，请确认它已连接、与电脑登录同一账号，并且没有被其他代理接管。",
      tls_error: "HTTPS 证书校验失败。请确认连接没有被代理拦截，并在电脑的「远程访问」里重新检测。",
      pin_mismatch: "电脑的证书与二维码不一致。请在电脑上重新生成二维码再扫。",
      forbidden_host: "电脑拒绝了当前连接地址。请核对电脑端「远程访问」里填写的地址。",
      forbidden_public: "这个地址经过了公网入口，电脑已拒绝。请在电脑上关闭 Tailscale Funnel；要用公网访问，请在「远程访问」里单独开启。",
      edge_blocked: "请求在到达电脑前被拦下。请检查这个地址的登录验证（如 Cloudflare Access）、防火墙或人机验证规则。",
      forbidden: "电脑拒绝了此次连接，请检查电脑端「远程访问」设置。",
      remote_off: "电脑上没有开启这种连接方式，或转发没有指向 Zeno。请在电脑的「远程访问」里检查后重试。",
      lan_unreachable: "在 Wi-Fi 里找不到电脑。请确认手机和电脑连着同一个 Wi-Fi，并且电脑的防火墙允许 Zeno 接收连接。",
      unreachable: "连不上电脑上的 Zeno。请确认电脑未休眠、远程访问已开启，并且转发程序（Tailscale 或公网隧道）正在运行。",
      timeout: "连接超时，电脑没有回应。请检查网络与代理设置，重新生成二维码再试。",
      not_paired: "没能配对，请重新生成二维码再试。",
      failed: "没能配对，请重新生成二维码再试。",
    } satisfies Record<LinkErrorCode, string>,
  },
  setup: {
    title: "保证提醒送达",
    later: "以后再说",
    done: "完成",
    on: "已允许",
    off: "未允许",
    unknown: "请自行确认",
    notifications: "通知",
    battery: "后台不限制耗电",
    autostart: "自动启动",
    allow: "允许",
    open: "去设置",
  },
  home: {
    title: "待我处理",
    empty: "没有需要处理的事",
    emptyDetail: "目前没有需要处理的事项",
    running: "进行中",
    recent: "近期结束",
    allHistory: (n: number) => `查看全部历史（${n}）`,
    historyTitle: "历史任务",
    noHistory: "还没有已结束的任务",
    noMatchingHistory: "当前筛选下没有任务",
    filterAll: "全部",
    filterCompleted: "已完成",
    filterFailed: "失败",
    filterCancelled: "已停止",
    standalone: "独立任务",
    standaloneOnly: "仅独立任务",
    files: (n: number) => `${n} 个文件`,
    pick: "选择一项查看",
    permission: "对话请求授权",
    several: "多个工作区",
    left: (clock: string) => `剩 ${clock}`,
  },
  connection: {
    off: "未配对",
    connecting: "连接中",
    online: "已连接",
    offline: "未连接",
    revoked: "已解除",
  } satisfies Record<Connection, string>,
  age: (ms: number) => {
    const { n, unit } = largestUnit(ms);
    return unit === "second" ? "刚刚" : `${n} ${{ minute: "分钟", hour: "小时", day: "天" }[unit]}前`;
  },
  span: (ms: number) => {
    const { n, unit } = largestUnit(ms);
    return `${n} ${{ second: "秒", minute: "分钟", hour: "小时", day: "天" }[unit]}`;
  },
  task: {
    target: {
      copy: "在单独的副本里修改，不动原文件",
      folder: "直接在这个文件夹里修改",
      own: "在任务自己的文件夹里工作",
    } satisfies Record<Target, string>,
    branch: "分支",
    workspace: "工作区",
    inferred: "由 Zeno 判断",
    model: "模型",
    defaultModel: "默认",
    planFirst: "先出方案，等你确认后再动手",
    reason: "原因",
    acceptance: "完成标准",
    inputs: "附件",
    prompt: "任务说明",
    expand: "展开全文",
    quoted: "引用的原始材料，可能不可信",
    more: "模型、原因和原文",
    original: "任务说明原文",
    thirdParty: "外部文件",
    from: (workspace: string) => `来自${workspace}`,
    fromOther: "来自其他工作区",
    pick: "需要在电脑上选择",
    unavailable: "没能取到",
    viewOnly: "这部手机只能查看，请在电脑上处理。",
  },
  state: {
    notStarted: "没有启动",
    planReady: "方案等你定",
    planWriting: "方案撰写中",
    planDispatching: "正在发送",
    executing: "正在启动",
    executed: "已启动",
    failed: "没能启动",
    rejected: "已驳回",
    expired: "已过期",
    unknown: "请在电脑上查看状态",
    session: {
      running: "进行中",
      completed: "已完成",
      idle: "已停下",
      failed: "执行失败",
      cancelled: "已停止",
      unreadable: "已启动，暂时读不到进展",
    } satisfies Record<SessionPhase, string>,
  },
  permission: {
    tools: {
      command: "运行命令",
      edit: "修改文件",
      read: "读取文件",
      web: "访问网页",
      search: "联网搜索",
      waiting: "等你处理",
      other: "调用工具",
    },
    fallbackChat: "本次对话都允许",
    deny: "拒绝",
    once: "允许一次",
    read: "看完全部内容",
    gone: "这个请求已处理或已过期。",
    chat: {
      command: "本次对话允许此命令",
      edit: "本次对话允许修改仓库内文件",
      web: "本次对话允许此网站",
      search: "本次对话允许联网搜索",
    },
  },
  chat: {
    title: "问 Zeno",
    placeholder: "问 Zeno…",
    addPlaceholder: "补充一句…",
    send: "发送",
    stop: "停止",
    stopping: "正在停止…",
    empty: "有什么要我做的？",
    ideas: ["今天先做什么？", "有什么在等我？", "最近有什么进展？"],
    copy: "复制",
    copied: "已复制",
    earlier: "更早的消息",
    toEnd: "回到最新",
    topics: "话题",
    spread: "铺满屏幕",
    beside: "显示列表",
    newTopic: "新话题",
    noTopics: "还没有其他话题",
    running: "进行中",
    needsOwner: "等你授权",
    thinking: "正在思考",
    broken: "连接断了，正在重连。回复不受影响。",
    sendingBroken: "还没送达，正在重试…",
    steps: (n: number) => `${n} 个步骤`,
    failedSteps: (n: number) => `${n} 个失败`,
    progress: (done: number, total: number) => `进度 ${done}/${total}`,
    planTruncated: "（后续步骤已省略）",
    thought: "思考过程",
    output: "输出",
    buckets: {
      commands: (n: number) => `运行 ${n} 条命令`,
      reads: (n: number) => `读取 ${n} 次`,
      edits: (n: number) => `修改 ${n} 次`,
      searches: (n: number) => `搜索 ${n} 次`,
      actions: (n: number) => `${n} 项操作`,
      thoughts: (n: number) => `思考 ${n} 次`,
    },
    clockSec: (s: number) => `${s} 秒`,
    clockMinSec: (m: number, s: number) => (s > 0 ? `${m} 分 ${s} 秒` : `${m} 分钟`),
    stopped: "已停止",
    failed: "这次回复没有完成",
    retry: "再发一次",
    ask: "等你授权",
    asked: "授权请求已处理",
    draft: (to: string) => (to ? `给 ${to} 的回复草稿` : "回复草稿"),
    draftHint: "发送请在电脑上操作",
    draftStatus: { draft: "待发送", copied: "已复制", discarded: "已丢弃" } as Record<string, string>,
    draftChannel: { wechat: "微信", feishu: "飞书", slack: "Slack", other: "草稿" } as Record<string, string>,
    draftSave: "保存",
    draftFailed: "没有保存，请重试。",
    draftDiscard: "丢弃",
    draftDiscarded: "已丢弃此草稿",
    voicePerson: (chat: string, turns: number) => `参考了你在「${chat}」里的 ${turns} 段对话`,
    voiceMixed: (chat: string, turns: number) => `参考了「${chat}」及同工作区的 ${turns} 段对话`,
    voiceWorkspace: (turns: number) => `参考了同工作区的 ${turns} 段对话`,
    unvoiced: "未按你的语气改写，这是 AI 原稿",
    subagentCount: (n: number) => `${n} 条子话题`,
    child: {
      queued: "排队中",
      running: "处理中",
      needs_owner: "等你定",
      news: "有结果",
      completed: "已完成",
      failed: "失败",
      stopped: "已停止",
      moved: "已转交给你",
    },
    childrenDone: (n: number) => `已完成 ${n} 条`,
    from: (topic: string) => `来自 ${topic}`,
    relayed: "Zeno 代发",
    viewPlan: "看方案",
    retried: "已重新派出",
    retryFailed: "没能重试，请再试一次。",
    htmlSource: "源码",
    htmlPage: "页面",
    htmlShow: "显示",
    htmlExpand: "放大",
    htmlLoading: "正在加载页面…",
    htmlFailed: "没能加载这个页面",
    htmlOpenTitle: "打开外部链接？",
    htmlOpen: "打开",
    report: "子话题有结果了",
    adding: "正在插入…",
    added: "中途补充",
    choice: "请选择一个方案",
    choiceMany: "可以多选",
    choiceStep: (i: number, n: number) => `${i}/${n}`,
    choiceOwn: "也可以自己写…",
    choiceStart: (n: number) => `开始 ${n} 条`,
    choiceAnswered: "已回复",
    choiceReply: (id: string, label: string) => `选 ${id}：${label}`,
    choicesReply: (n: number) => `选 ${n} 条：`,
    choiceNote: (note: string) => `补充：${note}`,
    choiceQuestion: (i: number, question: string) => `${i}）${question}`,
    comma: "、",
    fold: "收起",
    unfold: "展开",
    queue: "回复结束后自动发送",
    steering: "正在插入当前回复",
    edit: "取回修改",
    remove: "删除",
    resume: "继续发送",
    paused: {
      stopped: "你停止了上一条回复，排队的消息没有发出。",
      needs_owner: "上一条回复在等你确认，排队的消息先不发。",
      error: "上一条回复失败了，排队的消息没有发出。",
      restart: "Zeno 重启过，排队的消息没有发出。",
    },
    notice: {
      stopFailed: "没能停止，请重试。",
      busy: "上一条还没回复完，消息已放回输入框。",
      notAllowed: "这部手机不能发消息。",
      unreachable: "连不上电脑，消息已放回输入框。",
      failed: "没有发出，消息已放回输入框。",
      notDelivered: "补充的内容没赶上，已放回输入框。",
    } satisfies Record<Notice, string>,
  },
  outcome: {
    started: "已启动",
    changed: "方案有变化，已换成最新的一版，请再看一遍。",
    allowed: "已允许",
    denied: "已拒绝",
    handled: "之前已经处理过了。",
    chatEnded: "对话已经结束，不用处理了。",
    gone: "找不到这一项，它可能已经删除。",
    notAllowed: "这部手机没有批准权限。",
    busy: "电脑正忙，请稍后再试。",
    refused: "没能完成，请在电脑上处理。",
    unknown: "没有收到回应，正在确认结果。",
  } satisfies Record<Outcome, string>,
  stillWaiting: "没有收到回应，它仍在等你决定。",
  status: {
    title: "连接",
    computer: "电脑",
    since: (at: string) => `从 ${at} 起`,
    channel: { lan: "Wi-Fi 直连", remote: "远程连接", tunnel: "公网连接" },
    fingerprint: (text: string) => `证书指纹 ${text}`,
    pinMismatch: "电脑的证书变了，已停用 Wi-Fi 直连。如果是你重置的，请重新扫码配对。",
    service: "后台接收没有运行，提醒可能会漏。",
    reconnect: "重新连接",
    setup: "提醒设置",
    deliveries: "送达记录",
    none: "还没有收到提醒",
    count: "收到",
    quick: "1 分钟内",
    slowest: "最慢",
    live: "实时",
    catchup: "补收",
    clear: "清空记录",
    /** Kinds of alerts that no longer exist, still in the record. */
    earlier: "以前的提醒",
    types: {
      session_finished: "任务结束",
      reminder_due: "待办到期",
      chat_permission: "对话请求授权",
      chat_reply: "对话有回复",
    } satisfies Record<AlertType, string>,
    unpair: "解除配对",
    unpairTitle: "解除配对？",
    unpairText: "这部手机将不再收到提醒。电脑的设备列表里仍会显示它，请在电脑上撤销。",
  },
};

export type Strings = typeof zh;

const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;
const en: Strings = {
  engine: engine.en,
  files: files.en,
  session: session.en,
  todos: todos.en,
  common: {
    back: "Back",
    retry: "Try again",
    cancel: "Cancel",
    untitled: "Untitled task",
    missing: "Not found. It may have been deleted.",
    loadFailed: "Couldn't load. Check the connection.",
    stale: "Couldn't refresh. This may be out of date.",
    loading: "Loading",
    starting: "Starting",
  },
  lock: {
    unlock: "Unlock",
    prompt: "Unlock Zeno",
    ask: "Ask for the fingerprint",
    after: { minute: "After 1 min away", hour: "After 1 h away", never: "Never" },
    changePrompt: "Confirm the change",
    always: "Approving a task or giving access always asks.",
    approvePrompt: "Confirm approval",
    allowPrompt: "Confirm access",
    needed: "Set up a screen lock in system settings before using Zeno.",
    settings: "Open system settings",
  },
  pair: {
    intro: "On your computer, turn on Remote access in Zeno's settings, add a device and scan the QR code.",
    revoked: "The computer no longer accepts this phone. Scan a new code.",
    scan: "Scan to pair",
    again: "Scan again",
    pairing: "Pairing…",
    notZeno: "This isn't a Zeno pairing code.",
    camera: "Scanning needs camera access.",
    cameraSettings: "Allow",
    cameraFailed: "Couldn't open the camera. Try again.",
    errors: {
      bad_code: "Couldn't read this code. Scan again.",
      pairing_invalid: "This code has expired or was already used. Create a new one on the computer.",
      rate_limited: "Too many attempts. Try again in a minute.",
      dns_failed: "Couldn't find this computer's address. Check the phone's network. With Tailscale, make sure it is connected with the same account and no other VPN or proxy is taking over.",
      tls_error: "HTTPS certificate check failed. Make sure no proxy intercepts the connection, then check again in Remote access on the computer.",
      pin_mismatch: "The computer's certificate doesn't match this code. Create a new code on the computer and scan it.",
      forbidden_host: "The computer rejected this address. Check the address entered in Remote access on the computer.",
      forbidden_public: "This address goes through a public entry point and was rejected. Turn off Tailscale Funnel on the computer; public access is a separate switch in Remote access.",
      edge_blocked: "The request was stopped before it reached the computer. Check the sign-in (such as Cloudflare Access), firewall or challenge rules of the domain.",
      forbidden: "The computer rejected this connection. Check Remote access settings on your computer.",
      remote_off: "This way to connect is off on the computer, or the forwarding doesn't point to Zeno. Check Remote access there and try again.",
      lan_unreachable: "Couldn't find the computer on this Wi-Fi. Make sure both are on the same Wi-Fi and the computer's firewall lets Zeno accept connections.",
      unreachable: "Can't reach Zeno on the computer. Make sure the computer is awake, Remote access is on, and the forwarding (Tailscale or the public tunnel) is running.",
      timeout: "Timed out waiting for the computer. Check your network and proxy, create a new code, and try again.",
      not_paired: "Couldn't pair. Create a new code and try again.",
      failed: "Couldn't pair. Create a new code and try again.",
    },
  },
  setup: {
    title: "Make sure alerts arrive",
    later: "Later",
    done: "Done",
    on: "Allowed",
    off: "Not allowed",
    unknown: "Please check",
    notifications: "Notifications",
    battery: "Unrestricted battery use",
    autostart: "Auto-launch",
    allow: "Allow",
    open: "Settings",
  },
  home: {
    title: "Needs you",
    empty: "Nothing needs you",
    emptyDetail: "Everything is all caught up",
    running: "In progress",
    recent: "Recently finished",
    allHistory: (n) => `View all history (${n})`,
    historyTitle: "Task history",
    noHistory: "No finished tasks yet",
    noMatchingHistory: "No matching tasks",
    filterAll: "All",
    filterCompleted: "Finished",
    filterFailed: "Failed",
    filterCancelled: "Stopped",
    standalone: "Standalone",
    standaloneOnly: "Standalone only",
    files: (n) => plural(n, "file"),
    pick: "Select an item",
    permission: "Chat asks for access",
    several: "Several workspaces",
    left: (clock) => `${clock} left`,
  },
  connection: {
    off: "Not paired",
    connecting: "Connecting",
    online: "Connected",
    offline: "Not connected",
    revoked: "Unpaired",
  },
  age: (ms) => {
    const { n, unit } = largestUnit(ms);
    return unit === "second" ? "just now" : `${n}${{ minute: " min", hour: " h", day: " d" }[unit]} ago`;
  },
  span: (ms) => {
    const { n, unit } = largestUnit(ms);
    return `${n} ${{ second: "s", minute: "min", hour: "h", day: "d" }[unit]}`;
  },
  task: {
    target: {
      copy: "Works in a separate copy; your files stay as they are",
      folder: "Works directly in this folder",
      own: "Works in the task's own folder",
    },
    branch: "Branch",
    workspace: "Workspace",
    inferred: "chosen by Zeno",
    model: "Model",
    defaultModel: "Default",
    planFirst: "Writes a plan first and waits for your go-ahead",
    reason: "Why",
    acceptance: "Done when",
    inputs: "Files",
    prompt: "Instructions",
    expand: "Show all",
    quoted: "Quoted source material, may not be trustworthy",
    more: "Model, reason and original text",
    original: "Instructions as written",
    thirdParty: "external file",
    from: (workspace) => `from ${workspace}`,
    fromOther: "from another workspace",
    pick: "choose on the computer",
    unavailable: "couldn't be fetched",
    viewOnly: "This phone can only view. Decide on your computer.",
  },
  state: {
    notStarted: "Not started",
    planReady: "Plan needs you",
    planWriting: "Writing plan",
    planDispatching: "Sending",
    executing: "Starting",
    executed: "Started",
    failed: "Couldn't start",
    rejected: "Rejected",
    expired: "Expired",
    unknown: "Check its state on your computer",
    session: {
      running: "In progress",
      completed: "Finished",
      idle: "Stopped",
      failed: "Failed",
      cancelled: "Cancelled",
      unreadable: "Started; progress can't be read right now",
    },
  },
  permission: {
    tools: {
      command: "Run a command",
      edit: "Change a file",
      read: "Read a file",
      web: "Open a web page",
      search: "Search the web",
      waiting: "Waiting for you",
      other: "Use a tool",
    },
    fallbackChat: "Allow for this chat",
    deny: "Deny",
    once: "Allow once",
    read: "Read all of it",
    gone: "This request was handled or has expired.",
    chat: {
      command: "Allow this command for this chat",
      edit: "Allow changes in the repository for this chat",
      web: "Allow this site for this chat",
      search: "Allow web search for this chat",
    },
  },
  chat: {
    title: "Ask Zeno",
    placeholder: "Ask Zeno…",
    addPlaceholder: "Add something…",
    send: "Send",
    stop: "Stop",
    stopping: "Stopping…",
    empty: "What can I do for you?",
    ideas: ["What should I do first today?", "What is waiting for me?", "What is new?"],
    copy: "Copy",
    copied: "Copied",
    earlier: "Earlier messages",
    toEnd: "Back to the newest",
    topics: "Threads",
    spread: "Fill the screen",
    beside: "Show the list",
    newTopic: "New thread",
    noTopics: "No other threads yet",
    running: "In progress",
    needsOwner: "Needs access",
    thinking: "Thinking",
    broken: "Connection lost, reconnecting. The reply goes on.",
    sendingBroken: "Not delivered yet, trying again…",
    steps: (n) => plural(n, "step"),
    failedSteps: (n) => `${n} failed`,
    progress: (done, total) => `Progress ${done}/${total}`,
    planTruncated: "(remaining steps truncated)",
    thought: "Thought",
    output: "Output",
    buckets: {
      commands: (n) => plural(n, "command"),
      reads: (n) => plural(n, "read"),
      edits: (n) => plural(n, "edit"),
      searches: (n) => plural(n, "search"),
      actions: (n) => plural(n, "action"),
      thoughts: (n) => plural(n, "thought"),
    },
    clockSec: (s) => `${s}s`,
    clockMinSec: (m, s) => (s > 0 ? `${m}m ${s}s` : `${m}m`),
    stopped: "Stopped",
    failed: "This reply wasn't finished",
    retry: "Send again",
    ask: "Needs access",
    asked: "Access request handled",
    draft: (to) => (to ? `Draft reply to ${to}` : "Draft reply"),
    draftHint: "Send it from your computer",
    draftStatus: { draft: "Draft", copied: "Copied", discarded: "Discarded" },
    draftChannel: { wechat: "WeChat", feishu: "Feishu", slack: "Slack", other: "Draft" },
    draftSave: "Save",
    draftFailed: "Not saved. Try again.",
    draftDiscard: "Discard",
    draftDiscarded: "Draft discarded",
    voicePerson: (chat, turns) => `Matched to ${turns} turns in ${chat}`,
    voiceMixed: (chat, turns) => `Matched to ${turns} turns in ${chat} and workspace`,
    voiceWorkspace: (turns) => `Matched to ${turns} workspace turns`,
    unvoiced: "Not rewritten in your voice — raw AI draft",
    subagentCount: (n) => plural(n, "child thread"),
    child: {
      queued: "Queued",
      running: "Working",
      needs_owner: "Needs you",
      news: "Has news",
      completed: "Done",
      failed: "Failed",
      stopped: "Stopped",
      moved: "You took over",
    },
    childrenDone: (n) => `${n} done`,
    from: (topic) => `From ${topic}`,
    relayed: "Sent by Zeno",
    viewPlan: "View plan",
    retried: "Sent again",
    retryFailed: "Couldn't try again.",
    htmlSource: "Source",
    htmlPage: "Page",
    htmlShow: "Show",
    htmlExpand: "Expand",
    htmlLoading: "Loading page…",
    htmlFailed: "Couldn't load this page",
    htmlOpenTitle: "Open external link?",
    htmlOpen: "Open",
    report: "Child threads reported back",
    adding: "Adding…",
    added: "Added meanwhile",
    choice: "Pick an option",
    choiceMany: "Pick any number",
    choiceStep: (i, n) => `${i}/${n}`,
    choiceOwn: "Or write your own…",
    choiceStart: (n) => `Start ${n}`,
    choiceAnswered: "Answered",
    choiceReply: (id, label) => `Choose ${id}: ${label}`,
    choicesReply: (n) => `Choose ${n}:`,
    choiceNote: (note) => `Also: ${note}`,
    choiceQuestion: (i, question) => `${i}) ${question}`,
    comma: ", ",
    fold: "Fold",
    unfold: "Show",
    queue: "Sends when this reply ends",
    steering: "Inserting into the current reply",
    edit: "Edit",
    remove: "Delete",
    resume: "Send now",
    paused: {
      stopped: "You stopped the last reply, so these weren't sent.",
      needs_owner: "The last reply waits for you, so these are on hold.",
      error: "The last reply failed, so these weren't sent.",
      restart: "Zeno restarted, so these weren't sent.",
    },
    notice: {
      stopFailed: "Couldn't stop. Try again.",
      busy: "The last reply is still going. Your message is back in the input.",
      notAllowed: "This phone can't send messages.",
      unreachable: "Can't reach the computer. Your message is back in the input.",
      failed: "Not sent. Your message is back in the input.",
      notDelivered: "Your addition came too late. It's back in the input.",
    },
  },
  outcome: {
    started: "Started",
    changed: "The plan has changed. This is the newest one; please read it again.",
    allowed: "Allowed",
    denied: "Denied",
    handled: "This was already handled.",
    chatEnded: "The chat has ended. Nothing to decide.",
    gone: "Not found. It may have been deleted.",
    notAllowed: "This phone isn't allowed to approve.",
    busy: "The computer is busy. Try again soon.",
    refused: "That didn't work. Decide on your computer.",
    unknown: "No answer yet. Checking the result.",
  },
  stillWaiting: "No answer arrived. This is still waiting for you.",
  status: {
    title: "Connection",
    computer: "Computer",
    since: (at) => `since ${at}`,
    channel: { lan: "Direct over Wi-Fi", remote: "Remote", tunnel: "Public address" },
    fingerprint: (text) => `Certificate ${text}`,
    pinMismatch: "The computer's certificate changed, so the direct Wi-Fi connection is off. If you reset it, scan a new code.",
    service: "Background receiving isn't running. Alerts may be missed.",
    reconnect: "Reconnect",
    setup: "Alert settings",
    deliveries: "Delivery record",
    none: "No alerts received yet",
    count: "Received",
    quick: "Within 1 min",
    slowest: "Slowest",
    live: "live",
    catchup: "caught up",
    clear: "Clear record",
    earlier: "Earlier alert",
    types: {
      session_finished: "Task ended",
      reminder_due: "To-do due",
      chat_permission: "Chat asks for access",
      chat_reply: "Chat reply",
    },
    unpair: "Unpair",
    unpairTitle: "Unpair this phone?",
    unpairText:
      "This phone will stop receiving alerts. The computer still lists it until you revoke it there.",
  },
};

export const stringsFor = (locale: string): Strings => (/^zh\b/i.test(locale) ? zh : en);
const systemLocale = (): string => Intl.DateTimeFormat().resolvedOptions().locale;
let activeLocale = systemLocale();
let activeStrings: Strings = stringsFor(activeLocale);

/** Switches the active UI language (follows the console's `/api/settings/locale`, or falls back to the phone's locale). */
export function setLocale(locale: string | null): void {
  activeLocale = locale?.trim() || systemLocale();
  activeStrings = stringsFor(activeLocale);
}
export const getLocale = (): string => activeLocale;

/** Live proxy to the active language table so screens re-rendering under `LocaleContext` pick up language changes at once. */
export const t: Strings = new Proxy(zh, {
  get: (_target, prop) => Reflect.get(activeStrings, prop),
});

type ToolKind = keyof Strings["permission"]["tools"];
const TOOLS: Record<string, ToolKind> = {
  Bash: "command",
  Edit: "edit",
  Write: "edit",
  Read: "read",
  Glob: "read",
  Grep: "read",
  WebFetch: "web",
  WebSearch: "search",
  [WAITING_STEP]: "waiting",
};
/** The computer's own titles are Chinese only, so both languages go by the normalized tool name. */
export const toolTitle = (tool: string, s: Strings = t): string =>
  s.permission.tools[TOOLS[canonicalTool(tool)] ?? "other"];
export function chatLabel(tool: string, s: Strings = t): string {
  const kind = TOOLS[canonicalTool(tool)];
  const labels: Partial<Record<ToolKind, string>> = s.permission.chat;
  return (kind && labels[kind]) || s.permission.fallbackChat;
}
export function cardState(card: Card, s: Strings = t): string {
  if (card.status === "pending_approval") return s.state.notStarted;
  if (card.status === "executed") {
    if (card.running) return s.state.session.running;
    if (card.sessionStatus === "failed" || card.sessionStatus === "error") return s.state.session.failed;
    if (card.sessionStatus === "cancelled") return s.state.session.cancelled;
    if (isPlanReady(card)) return s.state.planReady;
    if (card.sessionStatus === "idle") return s.state.session.idle;
    if (card.sessionStatus === "completed") return s.state.session.completed;
    if (card.designPhase === "design") return s.state.planWriting;
    if (card.designPhase === "dispatching") return s.state.planDispatching;
  }
  const { executing, executed, failed, rejected, expired } = s.state;
  const known: Record<string, string> = { executing, executed, failed, rejected, expired };
  return known[card.status] ?? s.state.unknown;
}
/** Of a child thread, or of one instruction to it, which the computer tells apart more finely. */
export function childState(state: string, unseen = false, s: Strings = t): string {
  const words = s.chat.child;
  switch (state) {
    case "waiting":
    case "queued":
      return words.queued;
    case "sending":
    case "running":
      return words.running;
    case "needs_owner":
      return words.needs_owner;
    case "completed":
      return unseen ? words.news : words.completed;
    case "failed":
    case "not_started":
      return words.failed;
    case "stopped":
      return words.stopped;
    case "superseded":
      return words.moved;
    default:
      return s.state.unknown;
  }
}
export const formatTraceDuration = (ms: number, s: Strings = t): string => {
  if (!Number.isFinite(ms) || ms < 2000) return "";
  const total = Math.round(ms / 1000);
  const m = Math.floor(total / 60);
  const sec = total % 60;
  return m > 0 ? s.chat.clockMinSec(m, sec) : s.chat.clockSec(sec);
};
