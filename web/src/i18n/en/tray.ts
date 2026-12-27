import type { Messages } from "../zh-CN";

const tray = {
  waiting: (n) => (n === 1 ? "waits for you" : "wait for you"),
  clear: "All done",
  noneWaiting: "Nothing waits for you",
  kinds: { permission: "Needs your approval", plan: "Plan to approve", question: "Asks you something", finished: "Finished", failed: "Failed" },
  openZeno: "Open Zeno",
  overdue: (n) => `${n} overdue`,
  dueTick: (time, title) => `${time} ${title}`,
  more: (n) => `${n} more`,
  loadFailed: "Could not load the details",
  actionFailed: "That did not work, please try again",
  retry: "Retry",
  permission: {
    allow: "Allow",
    allowSession: "Allow in this chat",
    deny: "Deny",
    readAll: "Open to read it all",
    timeLeft: (clock) => `Denied in ${clock}`,
    open: "Open",
  },
  question: { open: "Open to answer", own: "Something else…" },
  plan: { read: "Open the plan", approve: "Go ahead", approved: "Approved, work has started" },
  finished: { see: "See the result", done: "Mark as done", back: "Back to to-dos", got: "Got it", isDone: "Marked as done", undo: "Undo" },
  failed: { see: "See why" },
  running: {
    label: "Working",
    steps: (n, clock) => (n ? `Step ${n} · ${clock}` : clock),
    thinking: "Thinking",
    responding: "Writing the reply",
  },
  fix: "Fix",
  add: { placeholder: "New to-do", aria: "New to-do", added: "Added", addedTo: (workspace) => `Added to ${workspace}` },
} satisfies Messages["tray"];

export default tray;
