/** To-do texts are written by AI and by hand in markdown; this reads them as the console does. */

import { LABELS, cleanUrl, inline, siteOf, type Piece } from "./inline.ts";

const ID = String.raw`(?:om_[a-zA-Z0-9_]+|wx[34]:[0-9a-zA-Z_-]+|slack:[A-Za-z0-9_-]+|mail:[0-9a-f]{12})`;
const TOKEN = String.raw`(?:due|snooze|status)\s*[:：]\s*(?:\d{4}-\d{2}-\d{2}(?:T\d{1,2}:\d{2})?|[A-Za-z_]+)`;
const either = (inner: string) =>
  String.raw`[（(]\s*(?:对应\s*)?\x60?${inner}\x60?(?:\s*[·•/,–-]\s*\x60?${inner}\x60?)*\s*[）)]`;
/** Zeno's own marks: due and snooze times and message ids. The screens show what they mean. */
const MARKS = [
  new RegExp(either(TOKEN), "gi"),
  new RegExp(String.raw`\s*[·•/,]?\s*\x60?(?<![A-Za-z0-9_])${TOKEN}\x60?`, "gi"),
  new RegExp(either(ID), "g"),
  new RegExp(String.raw`\s*[·•/–-]?\s*\x60?(?<![A-Za-z0-9_])${ID}\x60?`, "g"),
  /\s*[·•/]\s*(?=[）)]|$)/g,
  /[（(]\s*[）)]/g,
];
const withoutMarks = (text: string): string =>
  MARKS.reduce((s, re) => s.replace(re, ""), text)
    .replace(/\s+([。；，,.;!?])/g, "$1")
    .replace(/\s{2,}/g, " ")
    .trim();

/** One line of plain text for a list. Never empty when the source was not. */
export function plain(raw: string): string {
  const text = withoutMarks(raw)
    .replace(LABELS, "$1")
    .replace(/\*\*\*([^*]+)\*\*\*/g, "$1")
    .replace(/\*\*([^*]+)\*\*/g, "$1")
    .replace(/~~([^~]+)~~/g, "$1")
    .replace(/(?<!\*)\*([^*\n]+)\*(?!\*)/g, "$1")
    .replace(/`([^`]+)`/g, "$1")
    .replace(/(?:https?|file):\/\/[^\s)）]+/g, "")
    .replace(/\s+/g, " ")
    .replace(/[：:]\s*$/, "")
    .trim();
  return text || raw.trim();
}

/** A text for reading, with bold, code and links told apart. */
export const pieces = (raw: string): Piece[] => inline(withoutMarks(raw) || raw.trim());

/** `time`: what stands in front of an entry, e.g. `12-24 09:30`; empty when it has none. */
export interface Entry {
  time: string;
  text: string;
  strong: boolean;
}
/** What happened later. `day` is `2026-12-24` or `12-24`, `time` the clock time if it is known. */
export interface Update {
  day: string;
  time: string;
  text: string;
}
export interface Details {
  entries: Entry[];
  /** The newest first; they are written in the order they happen. */
  updates: Update[];
  sources: string[];
  links: { label: string; url: string }[];
}

const OPEN = "“「『（(《【[";
const CLOSE = "”」』）)》】]";
/** `;` between brackets or quotes does not separate. */
function parts(line: string): string[] {
  const out: string[] = [];
  let depth = 0;
  let quoted = false;
  let start = 0;
  const cut = (end: number) => {
    const part = line.slice(start, end).trim();
    if (part) out.push(part);
    start = end + 1;
  };
  for (let i = 0; i < line.length; i++) {
    const ch = line.charAt(i);
    if (ch === '"') quoted = !quoted;
    if (quoted) continue;
    if (OPEN.includes(ch)) depth++;
    else if (CLOSE.includes(ch)) depth = Math.max(0, depth - 1);
    else if (depth === 0 && (ch === "；" || (ch === ";" && !/https?:\/\/\S*$/i.test(line.slice(start, i)))))
      cut(i);
  }
  cut(line.length);
  return out;
}

const TIME = /^(?:\*\*)?((?:(?:20\d{2}-)?\d{1,2}-\d{1,2}\s+)?\d{1,2}:\d{2}(?:\s*[–-]\s*\d{1,2}:\d{2})?)(?:\*\*)?/;
function entryOf(part: string): Entry {
  const bold = /^\*\*((?:(?!\*\*).)+)\*\*([。！？.!?]?)$/.exec(part);
  let text = bold ? `${bold[1]}${bold[2]}` : part;
  const news = /^(?:最新进展|进展更新|进展|闭环)[：:]\s*(.+)$/.exec(text);
  if (news?.[1]) text = news[1];
  const strong = Boolean(bold ?? news);
  const time = TIME.exec(text);
  const rest = time && text.slice(time[0].length).replace(/^[\s：:·•—-]+/, "");
  return time?.[1] && rest ? { time: time[1], text: rest, strong } : { time: "", text, strong };
}

/** The same thing said twice, once shorter: only the longer one stays. */
function addUnique(list: string[], text: string): void {
  const bare = (s: string) => plain(s).replace(/[\s，。、；：！？,.;:!?]+/g, "").toLowerCase();
  const key = bare(text);
  const at = list.findIndex((x) => bare(x).includes(key) || key.includes(bare(x)));
  if (at < 0) list.push(text);
  else if (key.length > bare(list[at] ?? "").length) list[at] = text;
}

const DATED =
  /^(?:\*\*)?(更新|闭环|重开|工作台进展|Update|Workbench)\s*[（(]((?:20\d{2}-)?\d{1,2}-\d{1,2})(?:\s+(\d{1,2}:\d{2}))?[）)](?:\*\*)?\s*[：:]\s*(.+)$/is;
const CLOCK = /^(\d{1,2}:\d{2})(?![\d:])\s*[，,：:·-]?\s*(?=\S)/;
/** A line that starts with what it is and its day, e.g. `更新（2026-12-24）：10:41 已回复`. */
function updateOf(line: string): Update | null {
  const m = DATED.exec(line);
  if (!m?.[1] || !m[2] || !m[4]) return null;
  const clock = m[3] ? null : CLOCK.exec(m[4]);
  const said = clock ? m[4].slice(clock[0].length) : m[4];
  // Closing or opening again is news in itself; that something is an update shows from its place.
  const text = /^(?:更新|Update)$/i.test(m[1]) ? said : `${m[1]}：${said}`;
  return { day: m[2], time: m[3] ?? clock?.[1] ?? "", text };
}

/** Updates of one day under one date, in the order given. */
export function byDay(updates: Update[]): { day: string; updates: Update[] }[] {
  const days = new Map<string, Update[]>();
  for (const u of updates) days.set(u.day, [...(days.get(u.day) ?? []), u]);
  return [...days].map(([day, list]) => ({ day, updates: list }));
}

const HEAD = (names: string) => new RegExp(String.raw`^(?:\*\*)?(?:${names})(?:\*\*)?[：:](?:\*\*)?\s*`, "i");
const SOURCE = HEAD("来源|Source");
const BACKGROUND = HEAD("背景|Context|Background");
/** What Zeno would do about it; the console leaves these out as well. */
const ADVICE = HEAD(
  String.raw`建议|Suggestion|Advice|(?:建议\s*[&＆]\s*)?AI\s*(?:可预执行|已预执行|预执行|预协助|can pre-run|pre-ran|assist)(?:[（(][^）)]*[）)])?`,
);
const NOTE = /^(?:工作台进展\s*[（(]|Workbench\s*\()/i;
const LABELED = /^([^：:]{1,16})[：:]\s*`?(https:\/\/[^\s`'"<>）)]+)`?[；;。]?$/;

/** `hasTask`: leaves out Zeno's one-line note about the task, which has its own place on the screen. */
export function details(lines: string[], hasTask: boolean): Details {
  const background: string[] = [];
  const out: Details = { entries: [], updates: [], sources: [], links: [] };
  for (const raw of lines) {
    const line = raw.replace(/^\s*(?:-\s*|[*•]\s+)/, "").trim();
    const link = LABELED.exec(line);
    const url = link?.[2] && cleanUrl(link[2]);
    if (link?.[1] && url && siteOf(url)) {
      if (!out.links.some((l) => l.url === url)) {
        out.links.push({ label: link[1].replace(/\*\*/g, "").trim(), url });
      }
      continue;
    }
    const text = withoutMarks(line);
    if (!text || ADVICE.test(text) || (hasTask && NOTE.test(text))) continue;
    const body = text.replace(SOURCE, "").replace(BACKGROUND, "").trim();
    if (body) addUnique(SOURCE.test(text) ? out.sources : background, body);
  }
  for (const line of background) {
    const update = updateOf(line);
    if (update) out.updates.unshift(update);
    else out.entries.push(...parts(line).map(entryOf));
  }
  return out;
}
