export interface OwnerMessage {
  text: string;
  /** `chat`: Ask Zeno passed it on. `event`: Zeno itself wrote it, for example after a plan was approved. */
  by: "owner" | "chat" | "event";
}

// These match the backend's prompt wrappers (`session.ade.*`, `session.dispatch.*`, `design.*`).
const OWNER = [
  /(?:^|\n)主人针对本条待办[^\n]*的当前指令：\n([\s\S]*?)\n\n（(?:提示|注意)：当前会话已挂载/, // i18n-ignore
  /(?:^|\n)Owner instruction for this todo[^\n]*:\n([\s\S]*?)\n\n\(Note: `zeno-mcp` is bound/,
];
const PASSED_ON = [
  /(?:^|\n)针对本条待办[^\n]*由 Zeno 转达[^\n]*：\n([\s\S]*?)\n\n（注意：当前会话已挂载/, // i18n-ignore
  /(?:^|\n)Current instruction for this todo[^\n]*Zeno passed it on[^\n]*:\n([\s\S]*?)\n\n\(Note: `zeno-mcp` is bound/,
  /(?:^|\n)（由 Zeno 转达，[^\n]*）\n([\s\S]*?)(?:\n\n## |$)/, // i18n-ignore
  /(?:^|\n)\(Passed on by Zeno,[^\n]*\)\n([\s\S]*?)(?:\n\n## |$)/,
];
const EVENT = /^## (.+?) \[ref:\w+\]/;
const EVENT_NOTE = [
  /(?:修改意见：|previous design:)\n([\s\S]*?)\n\n(?:请据此|Update the design)/, // i18n-ignore
  /### (?:主人补充说明|Additional notes from the owner)\n([\s\S]*?)\n\n### /, // i18n-ignore
];

const firstMatch = (patterns: RegExp[], raw: string) => patterns.map((p) => p.exec(raw)?.[1]?.trim()).find((m) => m !== undefined);

/** What was said, without the rules and background the backend puts around it. External runners echo all of it. */
export function readOwnerMessage(raw: string, via?: string): OwnerMessage {
  const event = EVENT.exec(raw);
  if (event && via !== "zeno_chat") return { text: [event[1], firstMatch(EVENT_NOTE, raw)].filter(Boolean).join("\n"), by: "event" };
  const owner = firstMatch(OWNER, raw);
  if (owner !== undefined) return { text: owner, by: "owner" };
  const passedOn = firstMatch(PASSED_ON, raw);
  if (passedOn !== undefined) return { text: passedOn, by: "chat" };
  return { text: raw, by: via === "zeno_chat" ? "chat" : "owner" };
}
