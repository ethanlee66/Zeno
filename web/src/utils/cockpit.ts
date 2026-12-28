import type { DomainId, DomainScope, MergeHint, OverviewResponse, TodoItem } from "../types";
import { getLocale, tr } from "../i18n";
import { isWechatMessageId, WECHAT_ID_PREFIX } from "./messageIds";
import { cleanUrl, stripMarkdownToPlain, stripMetaTokens } from "./richText";
import { hasTag } from "./tags";
import { agentPhase, isDueTodayOpen, isOverdueOpen, isSnoozedNow, localDateStr, matchesAttention, type AttentionKind } from "./todoMeta";

export type Segment = "queue" | "snoozed" | "done";
export const SEGMENT_ORDER: Segment[] = ["queue", "snoozed", "done"];
export const scopeDomains = (scope: DomainScope, domainIds: DomainId[]): DomainId[] => (scope === "all" ? domainIds : [scope]);

export interface TodoEntity { kind: "todo"; key: string; todo: TodoItem; }
/** The queue's groups in display order; every open to-do is in exactly one.
 *  `handoffRows`: finished or failed agent turns (until closed,
 *  snoozed, continued or moved back to to-dos). `runningRows`: an agent is working on it right now.
 *  `todoRows`: every other open to-do (former in-progress and up-next unified). */
export interface QueueModel { handoffRows: TodoEntity[]; runningRows: TodoEntity[]; todoRows: TodoEntity[]; }

export const todoEntityKey = (t: Pick<TodoItem, "domain" | "id">) => `t:${t.domain}:${t.id}`;
/** Merge-watch hint for an open 进行中 todo (never for done / rejected / other sections). */
export const mergeHintFor = (data: Pick<OverviewResponse, "merge_hints">, t: TodoItem | null | undefined): MergeHint | null =>
  t && t.section_key === "active" && !t.done && !t.rejected ? data.merge_hints?.[t.domain]?.[t.id] ?? null : null;

type TodosByDomain = Record<DomainId, TodoItem[] | undefined>;

const normalizeSimilarityText = (raw: string) =>
  stripMarkdownToPlain(raw)
    .replace(/^(?:\d{1,2}-\d{1,2}\s+)?\d{1,2}:\d{2}(?:[–-]\d{1,2}:\d{2})?\s*/, "")
    .replace(/[（(][^）)]{1,16}[）)]$/g, "") // i18n-ignore: parses AI-written todo markdown
    .replace(/[\s，。、；：！？,.;:!?「」『』“”"'"`'~～·•—\-()（）【】[\]]+/g, "") // i18n-ignore: parses AI-written todo markdown
    .toLowerCase();

function bigramOverlap(na: string, nb: string): number {
  if (!na || !nb) return 0;
  if (na.length < 2 || nb.length < 2) return na === nb ? 1 : 0;
  const toSet = (s: string) => { const out = new Set<string>(); for (let i = 0; i < s.length - 1; i++) out.add(s.slice(i, i + 2)); return out; };
  const [sa, sb] = [toSet(na), toSet(nb)];
  let hits = 0;
  for (const g of sa) if (sb.has(g)) hits++;
  const denom = Math.min(sa.size, sb.size);
  return denom > 0 ? hits / denom : 0;
}

export function areSimilarTexts(a: string, b: string, threshold = 0.45): boolean {
  const [na, nb] = [normalizeSimilarityText(a), normalizeSimilarityText(b)];
  if (!na || !nb) return false;
  const [shorter, longer] = na.length <= nb.length ? [na, nb] : [nb, na];
  return (shorter.length >= 6 && longer.includes(shorter)) || bigramOverlap(na, nb) >= threshold;
}

const PRIO_RANK: Record<string, number> = { P0: 0, P1: 1, P2: 2, P3: 3 };
const SECTION_RANK: Record<string, number> = { active: 0, triage: 1, later: 2 };
const dueRank = (t: TodoItem | null | undefined, now: Date) => (!t ? 2 : isOverdueOpen(t, now) ? 0 : isDueTodayOpen(t, now) ? 1 : 2);
const urgencyTier = (p: string | undefined, t: TodoItem | null | undefined, now: Date) => {
  const dr = dueRank(t, now);
  return dr === 0 ? 0 : p === "P0" ? 1 : p === "P1" ? 2 : dr === 1 ? 3 : 4;
};

export const compareTodosByPriority = (a: TodoItem, b: TodoItem, now: Date): number =>
  (PRIO_RANK[a.priority] ?? 4) - (PRIO_RANK[b.priority] ?? 4) || dueRank(a, now) - dueRank(b, now) ||
  (SECTION_RANK[a.section_key ?? ""] ?? 3) - (SECTION_RANK[b.section_key ?? ""] ?? 3) || a.line - b.line;

export const compareOpenTodos = (a: TodoItem, b: TodoItem, now: Date): number =>
  urgencyTier(a.priority, a, now) - urgencyTier(b.priority, b, now) || compareTodosByPriority(a, b, now);

/** `tag`: only todos carrying that `#tag` label (case-insensitive); null = no tag filter. */
export const scopedTodos = (todos: TodosByDomain, scope: DomainScope, domainIds: DomainId[], tag: string | null = null): TodoItem[] =>
  scopeDomains(scope, domainIds).flatMap((d) => todos[d] ?? []).filter((t) => !tag || hasTag(t, tag));

const ENTITIES = new WeakMap<TodoItem, TodoEntity>();
/** The same object for the same to-do, so its row does not render again when the queue is rebuilt. */
function toEntity(todo: TodoItem): TodoEntity {
  let entity = ENTITIES.get(todo);
  if (!entity) { entity = { kind: "todo", key: todoEntityKey(todo), todo }; ENTITIES.set(todo, entity); }
  return entity;
}

export const countQueueOpen = (q: QueueModel): number => q.handoffRows.length + q.runningRows.length + q.todoRows.length;

export function buildQueue(
  { todos, todo_workbenches: workbenches }: Pick<OverviewResponse, "todos" | "todo_workbenches">,
  scope: DomainScope,
  domainIds: DomainId[],
  attention: AttentionKind | null,
  now: Date,
  tag: string | null = null,
): QueueModel {
  const matches = (t: TodoItem) => !attention || matchesAttention(t, attention, now);
  const scoped = scopedTodos(todos, scope, domainIds, tag).filter((t) => !t.done && !t.rejected && matches(t));
  const open = scoped.filter((t) => !isSnoozedNow(t, now)).sort((a, b) => compareOpenTodos(a, b, now));
  const workbenchOf = (t: TodoItem) => workbenches?.[t.domain]?.[t.id];
  const finishedAt = (t: TodoItem) => Date.parse(workbenchOf(t)?.finished_at ?? "") || 0;
  const inPhase = (phase: ReturnType<typeof agentPhase>) => open.filter((t) => agentPhase(t, workbenchOf(t)) === phase);
  // Newest first, and not by seen / unseen: opening a reply must not move its row.
  const finished = inPhase("finished").sort((a, b) => finishedAt(b) - finishedAt(a));
  return {
    handoffRows: finished.map(toEntity),
    runningRows: inPhase("running").map(toEntity),
    todoRows: inPhase(null).map(toEntity),
  };
}

export const buildSnoozed = (todos: TodosByDomain, scope: DomainScope, domainIds: DomainId[], now: Date, tag: string | null = null): TodoEntity[] =>
  scopedTodos(todos, scope, domainIds, tag).filter((t) => isSnoozedNow(t, now))
    .sort((a, b) => (a.snooze || "").localeCompare(b.snooze || ""))
    .map(toEntity);

export function buildDone(todos: TodosByDomain, scope: DomainScope, domainIds: DomainId[], sessionDone: Set<string>, now: Date, tag: string | null = null): TodoEntity[] {
  const iso = localDateStr(now);
  const md = iso.slice(5);
  const rank = (t: TodoItem) => {
    if (sessionDone.has(todoEntityKey(t))) return 0;
    const blob = `${t.text} ${t.details.join(" ")}`;
    return blob.includes(iso) || blob.includes(md) ? 1 : 2;
  };
  return scopedTodos(todos, scope, domainIds, tag).filter((t) => t.done)
    .sort((a, b) => rank(a) - rank(b) || a.line - b.line)
    .map(toEntity);
}

export const cleanTodoTitle = (raw: string) => raw.trim().replace(/\*\*([^*]+?)[：:]\*\*[：:]?$/, "**$1**").replace(/[：:]\s*$/, ""); // i18n-ignore: parses AI-written todo markdown
export const rowTitle = (raw: string) => stripMarkdownToPlain(cleanTodoTitle(raw)).replace(/\s+/g, " ") || raw;

const CHAT_PREFIX_RE = /群|私聊|微信|飞书|企业微信|企微|钉钉|Slack|CNB|GitHub|GitLab/i; // i18n-ignore: parses AI-written todo markdown
const OPEN_BRACKETS = new Set(["“", "「", "『", "（", "(", "《", "【", "["]); // i18n-ignore: parses AI-written todo markdown
const CLOSE_BRACKETS = new Set(["”", "」", "』", "）", ")", "》", "】", "]"]); // i18n-ignore: parses AI-written todo markdown

function findTopLevelColonSplit(text: string): { prefix: string; body: string } | null {
  let depth = 0;
  for (let i = 0; i < Math.min(text.length, 38); i++) {
    const ch = text[i];
    if (ch !== "“" && OPEN_BRACKETS.has(ch)) { depth++; continue; }
    if (ch !== "”" && CLOSE_BRACKETS.has(ch)) { if (depth > 0) depth--; continue; }
    if (depth === 0 && i >= 2 && i <= 34 && (ch === "：" || (ch === ":" && i + 1 < text.length && /\s/.test(text[i + 1])))) { // i18n-ignore: parses AI-written todo markdown
      const [prefix, body] = [text.slice(0, i).trim(), text.slice(i + 1).trim()];
      if (prefix && body) return { prefix, body };
    }
  }
  return null;
}

const ROW_DISPLAY_CACHE = new Map<string, { title: string; context: string }>();
const ROW_DISPLAY_CACHE_MAX = 1000;

export function parseRowDisplay(raw: string): { title: string; context: string } {
  const cached = ROW_DISPLAY_CACHE.get(raw);
  if (cached) return cached;
  const result = computeRowDisplay(raw);
  if (ROW_DISPLAY_CACHE.size >= ROW_DISPLAY_CACHE_MAX) ROW_DISPLAY_CACHE.clear();
  ROW_DISPLAY_CACHE.set(raw, result);
  return result;
}

function computeRowDisplay(raw: string): { title: string; context: string } {
  let plain = rowTitle(raw);
  let statusNote = "";
  const statusDetail = plain.match(/[（(]已批准进行中\s*[·•]\s*([^）)]+)[）)]\s*$/); // i18n-ignore: parses AI-written todo markdown
  if (statusDetail) { statusNote = statusDetail[1].trim(); plain = plain.slice(0, statusDetail.index).trim(); }
  else plain = plain.replace(/[（(]已批准进行中[）)]\s*$/, "").trim(); // i18n-ignore: parses AI-written todo markdown
  const joinCtx = (s: string) => (statusNote ? `${s} · ${statusNote}` : s);

  const dashIdx = plain.indexOf(" — ");
  if (dashIdx > 0 && dashIdx <= 28) {
    const [left, right] = [plain.slice(0, dashIdx).trim(), plain.slice(dashIdx + 3).trim()];
    if (right.length >= 6) return { title: right, context: joinCtx(left) };
  }
  const split = findTopLevelColonSplit(plain);
  if (split) {
    if (CHAT_PREFIX_RE.test(split.prefix) && split.body.length >= 6) {
      const ctx = split.prefix.replace(/^(?:微信|飞书|企业微信|企微|钉钉|Slack\s?)(?:群|频道|私聊)?[「『]([^」』]+)[」』]$/, "$1").replace(/^(?:微信|飞书|企业微信|企微|钉钉|Slack\s?)(?:群|频道|私聊)\s+/, "").trim(); // i18n-ignore: parses AI-written todo markdown
      return { title: split.body, context: joinCtx(ctx) };
    }
    if (split.prefix.length >= 8 && split.prefix.length <= 30 && split.body.length >= 16) {
      return { title: split.prefix, context: joinCtx(split.body) };
    }
  }
  return { title: plain || raw, context: statusNote };
}

export interface DetailSections { background: string[]; sources: string[]; links: Array<{ label: string; url: string }>; }
const ADVICE_RE = /^(?:\*\*)?(?:建议|Suggestion|Advice)(?:\*\*)?[：:]\s*/i; // i18n-ignore: parses AI-written todo markdown
const AI_RE = /^(?:\*\*)?(?:(?:建议\s*[&＆]\s*)?AI\s*(?:可预执行|已预执行|预执行|预协助|can pre-run|pre-ran|assist)(?:[（(][^）)]*[）)])?)(?:\*\*)?[：:]\s*/; // i18n-ignore: parses AI-written todo markdown
const SOURCE_RE = /^(?:\*\*)?(?:来源|Source)(?:\*\*)?[：:]\s*/i; // i18n-ignore: parses AI-written todo markdown
const BG_RE = /^(?:\*\*)?(?:背景|Context|Background)(?:\*\*)?[：:]\s*/i; // i18n-ignore: parses AI-written todo markdown
const LABELED_URL_RE = /^([^：:]{1,16})[：:]\s*`?(https?:\/\/[^\s`'"<>）)]+)`?[；;。]?$/; // i18n-ignore: parses AI-written todo markdown

function pushRichUnique(list: string[], candidate: string, threshold = 0.42) {
  const cleanPlain = stripMarkdownToPlain(candidate);
  if (!cleanPlain) return;
  const idx = list.findIndex((ex) => areSimilarTexts(ex, candidate, threshold));
  if (idx === -1) list.push(candidate);
  else if (cleanPlain.length > stripMarkdownToPlain(list[idx]).length) list[idx] = candidate;
}

export function buildDetailSections(todoDetails: string[]): DetailSections {
  const out: DetailSections = { background: [], sources: [], links: [] };
  const seenUrls = new Set<string>();
  for (const raw of todoDetails) {
    const line = raw.replace(/^\s*(?:-\s*|\*\s+)/, "").trim();
    if (!line) continue;
    const labeled = line.match(LABELED_URL_RE);
    if (labeled) {
      const url = cleanUrl(labeled[2]);
      if (!seenUrls.has(url)) { seenUrls.add(url); out.links.push({ label: labeled[1].replace(/\*\*/g, "").trim(), url }); }
      continue;
    }
    const clean = stripMetaTokens(line);
    if (!clean || ADVICE_RE.test(clean) || AI_RE.test(clean)) continue;
    const isSource = SOURCE_RE.test(clean);
    const body = stripMetaTokens(clean.replace(isSource ? SOURCE_RE : BG_RE, ""));
    if (body) pushRichUnique(isSource ? out.sources : out.background, body);
  }
  return out;
}

export interface TimelineEntry { time: string; body: string; emphasis: boolean; }
export type ParsedBackground = { mode: "timeline"; entries: TimelineEntry[] } | { mode: "prose"; paragraphs: string[] };
const TIME_PREFIX_RE = /^(?:\*\*)?((?:(?:20\d{2}-)?\d{1,2}-\d{1,2}\s+)?\d{1,2}:\d{2}(?:\s*[–-]\s*\d{1,2}:\d{2})?)(?:\*\*)?/;

function splitTopLevelSemicolons(text: string): string[] {
  const parts: string[] = [];
  let depth = 0; let inQuote = false; let start = 0;
  for (let i = 0; i < text.length; i++) {
    const ch = text[i];
    if (ch === '"' && text[i - 1] !== "\\") { inQuote = !inQuote; continue; }
    if (inQuote) continue;
    if (OPEN_BRACKETS.has(ch)) { depth++; continue; }
    if (CLOSE_BRACKETS.has(ch)) { if (depth > 0) depth--; continue; }
    if (depth === 0 && (ch === "；" || (ch === ";" && !/^https?:\/\//i.test(text.slice(start, i))))) { // i18n-ignore: parses AI-written todo markdown
      const seg = text.slice(start, i).trim();
      if (seg) parts.push(seg);
      start = i + 1;
    }
  }
  const tail = text.slice(start).trim();
  if (tail) parts.push(tail);
  return parts;
}

export function parseBackgroundTimeline(lines: string[]): ParsedBackground {
  const rawSegments = lines.flatMap((l) => (l.trim() ? splitTopLevelSemicolons(l.trim()) : []));
  if (rawSegments.length < 2) return { mode: "prose", paragraphs: lines };
  const entries: TimelineEntry[] = rawSegments.map((seg) => {
    let s = seg.trim(); let emphasis = false;
    const wrapped = s.match(/^\*\*((?:(?!\*\*).)+)\*\*([。！？.!?]?)$/); // i18n-ignore: parses AI-written todo markdown
    if (wrapped) { emphasis = true; s = `${wrapped[1].trim()}${wrapped[2]}`; }
    const progress = s.match(/^(?:最新进展|进展更新|进展|闭环)[：:]\s*(.+)$/); // i18n-ignore: parses AI-written todo markdown
    if (progress) { emphasis = true; s = progress[1].trim(); }
    const tm = s.match(TIME_PREFIX_RE);
    if (tm) {
      const rest = s.slice(tm[0].length).replace(/^[\s：:·•—-]+/, "").trim(); // i18n-ignore: parses AI-written todo markdown
      if (rest) return { time: tm[1].replace(/\s*-\s*/, "–").replace(/\s+/g, " ").trim(), body: rest, emphasis };
    }
    return { time: "", body: s, emphasis };
  });
  const timedCount = entries.filter((e) => Boolean(e.time)).length;
  return timedCount >= 2 || (timedCount >= 1 && entries.length >= 2) ? { mode: "timeline", entries } : { mode: "prose", paragraphs: lines };
}

/** Lines triage and sessions add after the to-do was made, as the backend writes them. */
const LATER_RE = /^(?:\*\*)?(?:更新|闭环|重开|最新进展|进展更新|进展|工作台进展|Update|Workbench)\s*(?:[（(]|(?:\*\*)?[：:])/i; // i18n-ignore: parses AI-written todo markdown

/** Splits the to-do's lines into later progress, which stays in sight, and the background the card already sums up. */
export function splitProgress(lines: string[]): { progress: string[]; background: string[] } {
  const progress: string[] = [], background: string[] = [];
  for (const line of lines) (LATER_RE.test(line) || parseBackgroundTimeline([line]).mode === "timeline" ? progress : background).push(line);
  return { progress, background };
}

export type CardSourceChannel = "wechat" | "feishu" | "wecom" | "dingtalk" | "slack" | "mail" | "github" | "cnb" | "gitlab" | "local" | null;
export interface CardSourceInfo {
  label: string;
  channelLabel: string;
  peer: string;
  channel: CardSourceChannel;
  coversContext: boolean;
  sourceDate?: string;
  mentionsAttachment?: boolean;
}

export function sourceChannelFromId(id: string | null | undefined): CardSourceChannel {
  if (!id) return null;
  if (isWechatMessageId(id)) return "wechat";
  if (id.startsWith("om_")) return "feishu";
  if (id.startsWith("wecom:")) return "wecom";
  if (id.startsWith("slack:")) return "slack";
  if (id.startsWith("mail:")) return "mail";
  if (id.startsWith("dingtalk:") || id.startsWith("dt:")) return "dingtalk";
  return null;
}

const RAW_SOURCE_ID_RE = new RegExp(`^(?:${WECHAT_ID_PREFIX}|om_|mail:|slack:|wecom:|dingtalk:|dt:|oc_[0-9a-f]{10,}$|ou_[0-9a-f]{10,}$)`, "i");
const PAREN_META_RE = new RegExp(String.raw`[（(][^）)]*(?:\d{2,4}[-/:]\d{2}|桶|${WECHAT_ID_PREFIX}|om_|mail:|slack:|wecom:|dingtalk:|dt:)[^）)]*[）)]`, "g"); // i18n-ignore: parses AI-written todo markdown

function peerFromSourceBody(body: string, prefixRe: RegExp): string {
  const after = body.replace(prefixRe, "").trim();
  if (!after) return "";
  for (const m of after.matchAll(/`([^`]+)`/g)) {
    const candidate = m[1].trim();
    if (candidate && !RAW_SOURCE_ID_RE.test(candidate)) return candidate;
  }
  const segs = stripMetaTokens(after)
    .replace(/^[·•]\s*/, "")
    .split(/\s*[·•]\s*/)
    .map((seg) => seg
      .replace(/\*\*|`/g, "")
      .replace(PAREN_META_RE, "")
      .replace(/\s*(?:\/|[&＆])\s*.*$/, "") // i18n-ignore: parses AI-written todo markdown
      .trim())
    .filter((seg) => Boolean(seg) && !RAW_SOURCE_ID_RE.test(seg) && !/^(?:\d{4}-)?\d{1,2}-\d{1,2}(?:\s+\d{1,2}:\d{2})?$/.test(seg));
  return segs[0] ?? "";
}

type ChannelName = keyof ReturnType<typeof tr>["todos"]["channel"];
// `re` / `prefixRe` match the (Chinese) source markers the AI writes into todo markdown; `name` / `fallback` are display labels.
const CHANNEL_RULES: Array<{ re: RegExp; prefixRe: RegExp; name: ChannelName | string; fallback?: ChannelName; channel: CardSourceChannel; tailPath?: boolean }> = [
  { re: /^微信|^WeChat\b/i, prefixRe: /^(?:微信(?:群|私聊)?|WeChat)/i, name: "wechat", channel: "wechat" }, // i18n-ignore: source marker in todo markdown
  { re: /^飞书|^Lark\b|^Feishu\b/i, prefixRe: /^(?:飞书(?:群|私聊)?|Lark|Feishu)/i, name: "feishu", channel: "feishu" }, // i18n-ignore: source marker in todo markdown
  { re: /^企业微信|^企微|^WeCom\b/i, prefixRe: /^(?:(?:企业微信|企微)(?:群|私聊)?|WeCom)/i, name: "wecom", channel: "wecom" }, // i18n-ignore: source marker in todo markdown
  { re: /^钉钉|^DingTalk\b/i, prefixRe: /^(?:钉钉(?:群|私聊)?|DingTalk)/i, name: "dingtalk", channel: "dingtalk" }, // i18n-ignore: source marker in todo markdown
  { re: /^Slack\b/i, prefixRe: /^Slack(?:\s?(?:频道|群聊|私聊)|群)?/i, name: "slack", channel: "slack" }, // i18n-ignore: source marker in todo markdown
  { re: /^邮件|^Mail\b/i, prefixRe: /^(?:邮件|Mail)/i, name: "mail", channel: "mail" }, // i18n-ignore: source marker in todo markdown
  { re: /^GitHub\b/i, prefixRe: /^GitHub/i, name: "GitHub", channel: "github", tailPath: true },
  { re: /^CNB\b/i, prefixRe: /^CNB/i, name: "CNB", channel: "cnb", tailPath: true },
  { re: /^GitLab\b/i, prefixRe: /^GitLab/i, name: "GitLab", channel: "gitlab", tailPath: true },
  { re: /^本地仓库|^Local\s*repo\b/i, prefixRe: /^(?:本地仓库|Local\s*repo)/i, name: "repo", fallback: "localRepo", channel: "local", tailPath: true }, // i18n-ignore: source marker in todo markdown
];
const channelName = (name: string): string => {
  const labels = tr().todos.channel;
  return name in labels ? labels[name as ChannelName] : name;
};

const SOURCE_DATE_RE = /(?:(20\d{2})[-/])?(0?[1-9]|1[0-2])[-/](0?[1-9]|[12]\d|3[01])(?:\s+\d{1,2}:\d{2})?/;
const ATTACHMENT_MENTION_RE = /\[(?:文件|图片)\]|<(?:file|image)\b|!\[[^\]]*\]\((?:img_v\d+_|image_)/i; // i18n-ignore: raw message markers

function extractSourceDate(rawSource: string, lines: string[]): string | undefined {
  const formatMatch = (m: RegExpMatchArray): string => {
    const mm = m[2].padStart(2, "0");
    const dd = m[3].padStart(2, "0");
    return m[1] ? `${m[1]}-${mm}-${dd}` : `${mm}-${dd}`;
  };
  if (rawSource) {
    const m = rawSource.match(SOURCE_DATE_RE);
    if (m) return formatMatch(m);
  }
  for (const raw of lines) {
    const m = raw.match(SOURCE_DATE_RE);
    if (m) return formatMatch(m);
  }
  return undefined;
}

const CARD_SOURCE_CACHE = new WeakMap<string[], { locale: string; context: string; idsKey: string; result: CardSourceInfo }>();

export function extractCardSource(lines: string[], sourceIds: string[], context = ""): CardSourceInfo {
  const locale = getLocale();
  const idsKey = sourceIds.length === 0 ? "" : sourceIds.length === 1 ? sourceIds[0] : sourceIds.join("\0");
  const hit = CARD_SOURCE_CACHE.get(lines);
  if (hit && hit.locale === locale && hit.context === context && hit.idsKey === idsKey) return hit.result;
  const result = computeCardSource(lines, sourceIds, context);
  CARD_SOURCE_CACHE.set(lines, { locale, context, idsKey, result });
  return result;
}

function computeCardSource(lines: string[], sourceIds: string[], context = ""): CardSourceInfo {
  const ctxNorm = context.trim().toLowerCase();
  const covers = (label: string, peer = "") => Boolean(ctxNorm) && (label.toLowerCase().includes(ctxNorm) || (Boolean(peer) && ctxNorm.includes(peer.toLowerCase())));
  const rawSource = lines.map((l) => l.replace(/^\s*(?:-\s*|\*\s+)/, "").trim()).find((l) => SOURCE_RE.test(l))?.replace(SOURCE_RE, "").trim() ?? "";
  const sourceDate = extractSourceDate(rawSource, lines);
  const mentionsAttachment = lines.some((l) => ATTACHMENT_MENTION_RE.test(l));

  const trimmedCtx = context.trim();
  if (rawSource) {
    const rule = CHANNEL_RULES.find((r) => r.re.test(rawSource));
    if (rule) {
      let peer = peerFromSourceBody(rawSource, rule.prefixRe);
      if (rule.tailPath && peer.includes("/")) peer = peer.split("/").filter(Boolean).pop() ?? peer;
      if (!peer && trimmedCtx) peer = trimmedCtx;
      const appName = channelName(rule.fallback ?? rule.name);
      const label = peer ? `${channelName(rule.name)} · ${peer}` : appName;
      return { label, channelLabel: appName, peer, channel: rule.channel, coversContext: covers(label, peer), sourceDate, mentionsAttachment };
    }
  }
  const ch = tr().todos.channel;
  const fromId = (channel: NonNullable<CardSourceChannel>, name: string): CardSourceInfo => ({
    label: trimmedCtx ? `${name} · ${trimmedCtx}` : name,
    channelLabel: name,
    peer: trimmedCtx,
    channel,
    coversContext: Boolean(trimmedCtx),
    sourceDate,
    mentionsAttachment,
  });
  for (const id of sourceIds) {
    const matched = sourceChannelFromId(id);
    if (matched === "wechat") return fromId("wechat", ch.wechat);
    if (matched === "feishu") return fromId("feishu", ch.feishu);
    if (matched === "wecom") return fromId("wecom", ch.wecom);
    if (matched === "slack") return fromId("slack", ch.slack);
    if (matched === "mail") return fromId("mail", ch.mail);
    if (matched === "dingtalk") return fromId("dingtalk", ch.dingtalk);
  }
  return trimmedCtx
    ? { label: trimmedCtx, channelLabel: "", peer: trimmedCtx, channel: null, coversContext: true, sourceDate, mentionsAttachment }
    : { label: "", channelLabel: "", peer: "", channel: null, coversContext: false, sourceDate, mentionsAttachment };
}
