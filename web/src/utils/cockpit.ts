import type { ActionProposal, BriefData, BriefDecision, DomainId, DomainScope, MergeHint, OverviewResponse, TodoItem, TriageItem } from "../types";
import { tr } from "../i18n";
import { cleanUrl, stripMarkdownToPlain, stripMetaTokens } from "./richText";
import { isDueTodayOpen, isOverdueOpen, isSnoozedNow, localDateStr, matchesAttention, type AttentionKind } from "./todoMeta";

export type Segment = "queue" | "snoozed" | "done";
export const SEGMENT_ORDER: Segment[] = ["queue", "snoozed", "done"];
export const scopeDomains = (scope: DomainScope, domainIds: DomainId[]): DomainId[] => (scope === "all" ? domainIds : [scope]);
export const inScope = (domain: DomainId | null, scope: DomainScope): boolean => scope === "all" || (domain !== null && domain === scope);

export interface BriefEntity { kind: "brief"; key: string; item: TriageItem; domain: DomainId | null; todo: TodoItem | null; decision: BriefDecision | null; settled: boolean; }
export interface TodoEntity { kind: "todo"; key: string; todo: TodoItem; }
export interface ProposalEntity { kind: "proposal"; key: string; proposal: ActionProposal; todo: TodoItem | null; }
export type ActiveEntity = BriefEntity | TodoEntity;
/** `awaitingRows`: open todos whose full-auto task session delivered and passed review (「待你确认交付」). */
export interface QueueModel { pendingBrief: BriefEntity[]; awaitingRows: TodoEntity[]; activeRows: ActiveEntity[]; todoRows: TodoEntity[]; settledBrief: BriefEntity[]; }

export const todoEntityKey = (t: Pick<TodoItem, "domain" | "id">) => `t:${t.domain}:${t.id}`;
export const briefEntityKey = (it: TriageItem) => `b:${it.key || `#${it.index}`}`;
export const proposalEntityKey = (p: Pick<ActionProposal, "domain" | "id">) => `p:${p.domain}:${p.id}`;
export const entityTodo = (e: ActiveEntity): TodoItem => e.todo!;
/** Merge-watch hint for an open 进行中 todo (never for done / rejected / other sections). */
export const mergeHintFor = (data: Pick<OverviewResponse, "merge_hints">, t: TodoItem | null | undefined): MergeHint | null =>
  t && t.section_key === "active" && !t.done && !t.rejected ? data.merge_hints?.[t.domain]?.[t.id] ?? null : null;

type TodosByDomain = Record<DomainId, TodoItem[] | undefined>;

const normalizeSimilarityText = (raw: string) =>
  stripMarkdownToPlain(raw)
    .replace(/^(?:\d{1,2}-\d{1,2}\s+)?\d{1,2}:\d{2}(?:[–-]\d{1,2}:\d{2})?\s*/, "")
    .replace(/[（(][^）)]{1,16}[）)]$/g, "") // i18n-ignore: parses AI-written todo/brief markdown
    .replace(/[\s，。、；：！？,.;:!?「」『』“”"'"`'~～·•—\-()（）【】[\]]+/g, "") // i18n-ignore: parses AI-written todo/brief markdown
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

export function linkBriefTodos(items: TriageItem[], todos: TodosByDomain): Map<string, TodoItem> {
  const links = new Map<string, TodoItem>();
  const claimed = new Set<string>();
  const claim = (k: string, t: TodoItem) => { links.set(k, t); claimed.add(todoEntityKey(t)); };

  for (const it of items) {
    if (!it.domain || !it.todo_id) continue;
    const t = (todos[it.domain] ?? []).find((x) => x.id === it.todo_id);
    if (t && !claimed.has(todoEntityKey(t))) claim(briefEntityKey(it), t);
  }

  const domainFreq = new Map<DomainId, Map<string, number>>();
  const freqOf = (d: DomainId) => {
    let f = domainFreq.get(d);
    if (!f) {
      f = new Map();
      for (const t of todos[d] ?? []) for (const sid of new Set(t.source_ids ?? [])) f.set(sid, (f.get(sid) ?? 0) + 1);
      domainFreq.set(d, f);
    }
    return f;
  };

  for (const it of items) {
    const k = briefEntityKey(it);
    const ids = new Set(it.source_ids ?? []);
    if (!it.domain || links.has(k) || !ids.size) continue;
    const freq = freqOf(it.domain);
    const wantDue = `${it.title}\n${(it.bullets ?? []).join("\n")}`.match(/due\s*[:：]\s*(\d{4}-\d{2}-\d{2})/i)?.[1] ?? null; // i18n-ignore: parses AI-written todo/brief markdown
    const normTitle = normalizeSimilarityText(it.title);
    let best: TodoItem | null = null;
    let bestScore = -Infinity;

    for (const cand of todos[it.domain] ?? []) {
      if (claimed.has(todoEntityKey(cand))) continue;
      let excl = 0; let hits = 0;
      for (const sid of new Set(cand.source_ids ?? [])) {
        if (!ids.has(sid)) continue;
        hits++;
        if (freq.get(sid) === 1) excl++;
      }
      if (!hits) continue;
      let score = excl * 1000 + hits * 100 + Math.floor(bigramOverlap(normTitle, normalizeSimilarityText(cand.text)) * 100) + (!cand.done && !cand.rejected ? 5 : 0);
      if (wantDue && cand.due) score += cand.due.slice(0, 10) === wantDue ? 250 : -150;
      if (score > bestScore) { bestScore = score; best = cand; }
    }
    if (best) claim(k, best);
  }
  return links;
}

const PRIO_RANK: Record<string, number> = { P0: 0, P1: 1, P2: 2, P3: 3 };
const SECTION_RANK: Record<string, number> = { active: 0, triage: 1, later: 2 };
const dueRank = (t: TodoItem | null | undefined, now: Date) => (!t ? 2 : isOverdueOpen(t, now) ? 0 : isDueTodayOpen(t, now) ? 1 : 2);
const urgencyTier = (p: string | undefined, t: TodoItem | null | undefined, now: Date) => {
  const dr = dueRank(t, now);
  return dr === 0 ? 0 : p === "P0" ? 1 : p === "P1" ? 2 : dr === 1 ? 3 : 4;
};
const domainRank = (d: DomainId | null, ids: DomainId[]) => { const i = d ? ids.indexOf(d) : -1; return i < 0 ? ids.length : i; };

export const compareTodosByPriority = (a: TodoItem, b: TodoItem, now: Date): number =>
  (PRIO_RANK[a.priority] ?? 4) - (PRIO_RANK[b.priority] ?? 4) || dueRank(a, now) - dueRank(b, now) ||
  (SECTION_RANK[a.section_key ?? ""] ?? 3) - (SECTION_RANK[b.section_key ?? ""] ?? 3) || a.line - b.line;

export const compareOpenTodos = (a: TodoItem, b: TodoItem, now: Date): number =>
  urgencyTier(a.priority, a, now) - urgencyTier(b.priority, b, now) || compareTodosByPriority(a, b, now);

export function compareBriefEntities(a: BriefEntity, b: BriefEntity, mode: "urgency" | "priority" | "domain", domainIds: DomainId[], now: Date): number {
  const [pa, pb] = [a.item.priority || a.todo?.priority || "", b.item.priority || b.todo?.priority || ""];
  return (mode === "domain" ? domainRank(a.domain, domainIds) - domainRank(b.domain, domainIds) : 0) ||
    (mode !== "priority" ? urgencyTier(pa, a.todo, now) - urgencyTier(pb, b.todo, now) : 0) ||
    (PRIO_RANK[pa] ?? 4) - (PRIO_RANK[pb] ?? 4) || dueRank(a.todo, now) - dueRank(b.todo, now) || a.item.index - b.item.index;
}

export function compareActiveEntities(a: ActiveEntity, b: ActiveEntity, mode: "urgency" | "priority" | "domain", domainIds: DomainId[], now: Date): number {
  const [ta, tb] = [entityTodo(a), entityTodo(b)];
  return (mode === "domain" ? domainRank(ta.domain, domainIds) - domainRank(tb.domain, domainIds) : 0) ||
    (mode === "priority" ? compareTodosByPriority(ta, tb, now) : compareOpenTodos(ta, tb, now));
}

export const scopedTodos = (todos: TodosByDomain, scope: DomainScope, domainIds: DomainId[]): TodoItem[] =>
  scopeDomains(scope, domainIds).flatMap((d) => todos[d] ?? []);

export const countQueueOpen = (q: QueueModel): number => q.pendingBrief.length + q.awaitingRows.length + q.activeRows.length + q.todoRows.length;

export function buildQueue(
  brief: BriefData, todos: TodosByDomain, scope: DomainScope, domainIds: DomainId[],
  localDecisions: Record<string, BriefDecision>, attention: AttentionKind | null, now: Date
): QueueModel {
  const scopedItems = (brief.triage_items ?? []).filter((it) => inScope(it.domain, scope));
  const links = linkBriefTodos(scopedItems, todos);
  const claimed = new Set(Array.from(links.values()).map(todoEntityKey));
  const pendingBrief: BriefEntity[] = [];
  const activeBriefs: BriefEntity[] = [];
  const settledBrief: BriefEntity[] = [];

  for (const item of scopedItems) {
    const key = briefEntityKey(item);
    const todo = links.get(key) ?? null;
    const rawDec = (item.key && localDecisions[item.key]) || item.decision?.decision || null;
    const todoSnoozed = Boolean(todo && isSnoozedNow(todo, now));
    const todoClosed = Boolean(todo?.done || todo?.rejected);
    const decision: BriefDecision | null =
      rawDec === null && todo && !todoClosed && !todoSnoozed && todo.section_key === "active" ? "approved" : rawDec;
    const entity: BriefEntity = { kind: "brief", key, item, domain: item.domain, todo, decision, settled: Boolean(decision || todoClosed || todoSnoozed) };
    if (attention && (!todo || !matchesAttention(todo, attention, now))) continue;
    // A delivery waiting for the owner's confirmation is listed (once) in its own group, as a todo row.
    if (todo && !todoClosed && todo.awaiting_confirmation && (!attention || matchesAttention(todo, attention, now))) continue;
    if (decision === null && !todoClosed && !todoSnoozed) pendingBrief.push(entity);
    else if (decision === "approved" && todo && !todoClosed && !todoSnoozed) activeBriefs.push(entity);
    else settledBrief.push(entity);
  }

  const toEntity = (todo: TodoItem): TodoEntity => ({ kind: "todo", key: todoEntityKey(todo), todo });
  const scoped = scopedTodos(todos, scope, domainIds);
  const awaitingRows = scoped
    .filter((t) => !t.done && !t.rejected && t.awaiting_confirmation && (!attention || matchesAttention(t, attention, now)))
    .sort((a, b) => compareOpenTodos(a, b, now)).map(toEntity);
  const openUnclaimed = scoped.filter(
    (t) => !t.done && !t.rejected && !t.awaiting_confirmation && !isSnoozedNow(t, now) && !claimed.has(todoEntityKey(t)) && (!attention || matchesAttention(t, attention, now))
  );
  const activeRows: ActiveEntity[] = [...activeBriefs, ...openUnclaimed.filter((t) => t.section_key === "active").map(toEntity)]
    .sort((a, b) => compareOpenTodos(entityTodo(a), entityTodo(b), now));
  const todoRows = openUnclaimed.filter((t) => t.section_key !== "active").sort((a, b) => compareOpenTodos(a, b, now)).map(toEntity);
  return { pendingBrief, awaitingRows, activeRows, todoRows, settledBrief };
}

// A todo with a task session card still awaiting approval (or failed) is represented by that card row;
// hide its brief/todo rows so the same item is not listed (and counted) twice.
export function withoutProposalTodos(q: QueueModel, proposals: ActionProposal[]): QueueModel {
  const held = new Set(proposals
    .filter((p) => p.todo_id && (p.status === "pending_approval" || p.status === "failed"))
    .map((p) => todoEntityKey({ domain: p.domain, id: p.todo_id! })));
  if (!held.size) return q;
  const keep = (t: TodoItem | null | undefined) => !t || !held.has(todoEntityKey(t));
  return {
    ...q,
    pendingBrief: q.pendingBrief.filter((e) => keep(e.todo)),
    activeRows: q.activeRows.filter((e) => keep(entityTodo(e))),
    todoRows: q.todoRows.filter((e) => keep(e.todo)),
  };
}

export const buildSnoozed = (todos: TodosByDomain, scope: DomainScope, domainIds: DomainId[], now: Date): TodoEntity[] =>
  scopedTodos(todos, scope, domainIds).filter((t) => isSnoozedNow(t, now))
    .sort((a, b) => (a.snooze || "").localeCompare(b.snooze || ""))
    .map((todo) => ({ kind: "todo", key: todoEntityKey(todo), todo }));

export function buildDone(todos: TodosByDomain, scope: DomainScope, domainIds: DomainId[], sessionDone: Set<string>, now: Date): TodoEntity[] {
  const iso = localDateStr(now);
  const md = iso.slice(5);
  const rank = (t: TodoItem) => {
    if (sessionDone.has(todoEntityKey(t))) return 0;
    const blob = `${t.text} ${t.details.join(" ")}`;
    return blob.includes(iso) || blob.includes(md) ? 1 : 2;
  };
  return scopedTodos(todos, scope, domainIds).filter((t) => t.done)
    .sort((a, b) => rank(a) - rank(b) || a.line - b.line)
    .map((todo) => ({ kind: "todo", key: todoEntityKey(todo), todo }));
}

const TRIAGE_STATUS_TAG_RE = /[（(](?:已批准进行中(?:\s*[·•]\s*[^）)]+)?|待确认日程|今日待办|今日行程|明日行程|下周行程|待回复确认|待确认)[）)]\s*$/; // i18n-ignore: parses AI-written todo/brief markdown
export function cleanBriefHeading(raw: string): string {
  let out = raw.trim();
  while (TRIAGE_STATUS_TAG_RE.test(out)) out = out.replace(TRIAGE_STATUS_TAG_RE, "").trim();
  return stripMetaTokens(out);
}
export const cleanTodoTitle = (raw: string) => raw.trim().replace(/\*\*([^*]+?)[：:]\*\*[：:]?$/, "**$1**").replace(/[：:]\s*$/, ""); // i18n-ignore: parses AI-written todo/brief markdown
export const rowTitle = (raw: string) => stripMarkdownToPlain(cleanTodoTitle(raw)).replace(/\s+/g, " ") || raw;

const CHAT_PREFIX_RE = /群|私聊|微信|飞书|CNB/; // i18n-ignore: parses AI-written todo/brief markdown
const OPEN_BRACKETS = new Set(["“", "「", "『", "（", "(", "《", "【", "["]); // i18n-ignore: parses AI-written todo/brief markdown
const CLOSE_BRACKETS = new Set(["”", "」", "』", "）", ")", "》", "】", "]"]); // i18n-ignore: parses AI-written todo/brief markdown

function findTopLevelColonSplit(text: string): { prefix: string; body: string } | null {
  let depth = 0;
  for (let i = 0; i < Math.min(text.length, 38); i++) {
    const ch = text[i];
    if (ch !== "“" && OPEN_BRACKETS.has(ch)) { depth++; continue; }
    if (ch !== "”" && CLOSE_BRACKETS.has(ch)) { if (depth > 0) depth--; continue; }
    if (depth === 0 && i >= 2 && i <= 34 && (ch === "：" || (ch === ":" && i + 1 < text.length && /\s/.test(text[i + 1])))) { // i18n-ignore: parses AI-written todo/brief markdown
      const [prefix, body] = [text.slice(0, i).trim(), text.slice(i + 1).trim()];
      if (prefix && body) return { prefix, body };
    }
  }
  return null;
}

export function parseRowDisplay(raw: string): { title: string; context: string } {
  let plain = rowTitle(raw);
  let statusNote = "";
  const statusDetail = plain.match(/[（(]已批准进行中\s*[·•]\s*([^）)]+)[）)]\s*$/); // i18n-ignore: parses AI-written todo/brief markdown
  if (statusDetail) { statusNote = statusDetail[1].trim(); plain = plain.slice(0, statusDetail.index).trim(); }
  else plain = plain.replace(/[（(]已批准进行中[）)]\s*$/, "").trim(); // i18n-ignore: parses AI-written todo/brief markdown
  const joinCtx = (s: string) => (statusNote ? `${s} · ${statusNote}` : s);

  const dashIdx = plain.indexOf(" — ");
  if (dashIdx > 0 && dashIdx <= 28) {
    const [left, right] = [plain.slice(0, dashIdx).trim(), plain.slice(dashIdx + 3).trim()];
    if (right.length >= 6) return { title: right, context: joinCtx(left) };
  }
  const split = findTopLevelColonSplit(plain);
  if (split) {
    if (CHAT_PREFIX_RE.test(split.prefix) && split.body.length >= 6) {
      const ctx = split.prefix.replace(/^(?:微信|飞书)(?:群|私聊)?[「『]([^」』]+)[」』]$/, "$1").replace(/^(?:微信|飞书)(?:群|私聊)\s+/, "").trim(); // i18n-ignore: parses AI-written todo/brief markdown
      return { title: split.body, context: joinCtx(ctx) };
    }
    if (split.prefix.length >= 8 && split.prefix.length <= 30 && split.body.length >= 16) {
      return { title: split.prefix, context: joinCtx(split.body) };
    }
  }
  return { title: plain || raw, context: statusNote };
}

export interface DetailSections { background: string[]; advice: string[]; ai: string[]; sources: string[]; links: Array<{ label: string; url: string }>; }
const ADVICE_RE = /^(?:\*\*)?(?:建议|Suggestion|Advice)(?:\*\*)?[：:]\s*/i; // i18n-ignore: parses AI-written todo/brief markdown
const AI_RE = /^(?:\*\*)?(?:(?:建议\s*[&＆]\s*)?AI\s*(?:可预执行|已预执行|预执行|预协助|can pre-run|pre-ran|assist)(?:[（(][^）)]*[）)])?)(?:\*\*)?[：:]\s*/; // i18n-ignore: parses AI-written todo/brief markdown
const SOURCE_RE = /^(?:\*\*)?(?:来源|Source)(?:\*\*)?[：:]\s*/i; // i18n-ignore: parses AI-written todo/brief markdown
const BG_RE = /^(?:\*\*)?(?:背景|Context|Background)(?:\*\*)?[：:]\s*/i; // i18n-ignore: parses AI-written todo/brief markdown
const LABELED_URL_RE = /^([^：:]{1,16})[：:]\s*`?(https?:\/\/[^\s`'"<>）)]+)`?[；;。]?$/; // i18n-ignore: parses AI-written todo/brief markdown
const TRIVIAL_AI_FILLER_RE = /^(?:记录完成状态|记录日历提醒|标记完成|已记录)[。.]?$/; // i18n-ignore: parses AI-written todo/brief markdown

function pushRichUnique(list: string[], candidate: string, threshold = 0.42) {
  const cleanPlain = stripMarkdownToPlain(candidate);
  if (!cleanPlain) return;
  const idx = list.findIndex((ex) => areSimilarTexts(ex, candidate, threshold));
  if (idx === -1) list.push(candidate);
  else if (cleanPlain.length > stripMarkdownToPlain(list[idx]).length) list[idx] = candidate;
}

export function buildDetailSections(briefBullets: string[], todoDetails: string[]): DetailSections {
  const out: DetailSections = { background: [], advice: [], ai: [], sources: [], links: [] };
  const seenUrls = new Set<string>();
  const buckets: Array<[RegExp, string[]]> = [[ADVICE_RE, out.advice], [AI_RE, out.ai], [SOURCE_RE, out.sources]];
  for (const raw of [...briefBullets, ...todoDetails]) {
    const line = raw.replace(/^\s*(?:-\s*|\*\s+)/, "").trim();
    if (!line) continue;
    const labeled = line.match(LABELED_URL_RE);
    if (labeled) {
      const url = cleanUrl(labeled[2]);
      if (!seenUrls.has(url)) { seenUrls.add(url); out.links.push({ label: labeled[1].replace(/\*\*/g, "").trim(), url }); }
      continue;
    }
    const clean = stripMetaTokens(line);
    if (!clean) continue;
    const [re, target] = buckets.find(([r]) => r.test(clean)) ?? [BG_RE, out.background];
    const body = stripMetaTokens(clean.replace(re, ""));
    if (body) pushRichUnique(target, body);
  }
  if (out.advice.length > 0) {
    out.ai = out.ai.filter((ai) => !TRIVIAL_AI_FILLER_RE.test(stripMarkdownToPlain(ai)) && !out.advice.some((adv) => areSimilarTexts(ai, adv, 0.4)));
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
    if (depth === 0 && (ch === "；" || (ch === ";" && !/^https?:\/\//i.test(text.slice(start, i))))) { // i18n-ignore: parses AI-written todo/brief markdown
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
    const wrapped = s.match(/^\*\*((?:(?!\*\*).)+)\*\*([。！？.!?]?)$/); // i18n-ignore: parses AI-written todo/brief markdown
    if (wrapped) { emphasis = true; s = `${wrapped[1].trim()}${wrapped[2]}`; }
    const progress = s.match(/^(?:最新进展|进展更新|进展|闭环)[：:]\s*(.+)$/); // i18n-ignore: parses AI-written todo/brief markdown
    if (progress) { emphasis = true; s = progress[1].trim(); }
    const tm = s.match(TIME_PREFIX_RE);
    if (tm) {
      const rest = s.slice(tm[0].length).replace(/^[\s：:·•—-]+/, "").trim(); // i18n-ignore: parses AI-written todo/brief markdown
      if (rest) return { time: tm[1].replace(/\s*-\s*/, "–").replace(/\s+/g, " ").trim(), body: rest, emphasis };
    }
    return { time: "", body: s, emphasis };
  });
  const timedCount = entries.filter((e) => Boolean(e.time)).length;
  return timedCount >= 2 || (timedCount >= 1 && entries.length >= 2) ? { mode: "timeline", entries } : { mode: "prose", paragraphs: lines };
}

export const titleTime = (title: string) => title.match(/(\d{1,2}-\d{1,2}\s+)?\d{1,2}:\d{2}/)?.[0].replace(/\s+/g, " ") ?? "";

export type CardSourceChannel = "wechat" | "feishu" | "mail" | "cnb" | "gitlab" | "local" | "brief" | null;
export interface CardSourceInfo { label: string; channel: CardSourceChannel; coversContext: boolean; }

function peerFromSourceBody(body: string, prefixRe: RegExp): string {
  const after = body.replace(prefixRe, "").trim();
  if (!after) return "";
  const tick = after.match(/^(?:[·•]\s*)?`([^`]+)`/);
  if (tick && !/^(?:wx3:|om_|mail:)/i.test(tick[1])) return tick[1].trim();
  const firstSeg = stripMetaTokens(after).replace(/^[·•]\s*/, "").trim().split(/\s*[·•]\s*/)[0] ?? "";
  return firstSeg.replace(/\*\*|`/g, "").replace(/[（(][^）)]*(?:\d{2,4}[-/:]\d{2}|桶|wx3:|om_|mail:)[^）)]*[）)]/g, "") // i18n-ignore: parses AI-written todo/brief markdown
    .replace(/\s*[·•]\s*(?:\d{4}-)?\d{2}-\d{2}.*$/, "").replace(/\s*(?:\/|[&＆])\s*.*$/, "").trim(); // i18n-ignore: parses AI-written todo/brief markdown
}

type ChannelName = keyof ReturnType<typeof tr>["todos"]["channel"];
// `re` / `prefixRe` match the (Chinese) source markers the AI writes into todo markdown; `name` / `fallback` are display labels.
const CHANNEL_RULES: Array<{ re: RegExp; prefixRe: RegExp; name: ChannelName | string; fallback?: ChannelName; channel: CardSourceChannel; tailPath?: boolean }> = [
  { re: /^微信/, prefixRe: /^微信(?:群|私聊)?/, name: "wechat", channel: "wechat" }, // i18n-ignore: source marker in todo markdown
  { re: /^飞书/, prefixRe: /^飞书(?:群|私聊)?/, name: "feishu", channel: "feishu" }, // i18n-ignore: source marker in todo markdown
  { re: /^邮件/, prefixRe: /^邮件/, name: "mail", channel: "mail" }, // i18n-ignore: source marker in todo markdown
  { re: /^CNB/i, prefixRe: /^CNB/i, name: "CNB", channel: "cnb", tailPath: true },
  { re: /^GitLab/i, prefixRe: /^GitLab/i, name: "GitLab", channel: "gitlab", tailPath: true },
  { re: /^本地仓库/, prefixRe: /^本地仓库/, name: "repo", fallback: "localRepo", channel: "local", tailPath: true }, // i18n-ignore: source marker in todo markdown
];
const channelName = (name: string): string => {
  const labels = tr().todos.channel;
  return name in labels ? labels[name as ChannelName] : name;
};

export function extractCardSource(lines: string[], sourceIds: string[], context = ""): CardSourceInfo {
  const ctxNorm = context.trim().toLowerCase();
  const covers = (label: string, peer = "") => Boolean(ctxNorm) && (label.toLowerCase().includes(ctxNorm) || (Boolean(peer) && ctxNorm.includes(peer.toLowerCase())));
  const rawSource = lines.map((l) => l.replace(/^\s*(?:-\s*|\*\s+)/, "").trim()).find((l) => SOURCE_RE.test(l))?.replace(SOURCE_RE, "").trim() ?? "";

  if (rawSource) {
    const rule = CHANNEL_RULES.find((r) => r.re.test(rawSource));
    if (rule) {
      let peer = peerFromSourceBody(rawSource, rule.prefixRe);
      if (rule.tailPath && peer.includes("/")) peer = peer.split("/").filter(Boolean).pop() ?? peer;
      const label = peer ? `${channelName(rule.name)} · ${peer}` : channelName(rule.fallback ?? rule.name);
      return { label, channel: rule.channel, coversContext: covers(label, peer) };
    }
  }
  const ch = tr().todos.channel;
  const withCtx = (name: string) => (context ? `${name} · ${context}` : name);
  if (sourceIds.some((id) => id.startsWith("wx3:"))) return { label: withCtx(ch.wechat), channel: "wechat", coversContext: Boolean(context) };
  if (sourceIds.some((id) => id.startsWith("om_"))) return { label: withCtx(ch.feishu), channel: "feishu", coversContext: Boolean(context) };
  if (sourceIds.some((id) => id.startsWith("mail:"))) return { label: withCtx(ch.mail), channel: "mail", coversContext: Boolean(context) };
  const fromBriefTriage = rawSource.startsWith("【待确认】") || /^Needs decision\b/i.test(rawSource); // i18n-ignore: brief triage marker written by the AI
  if (fromBriefTriage) return { label: ch.brief, channel: "brief", coversContext: false };
  return context ? { label: context, channel: null, coversContext: true } : { label: "", channel: null, coversContext: false };
}

export interface CardAiAction { kind: "draft" | "plan" | "ask"; label: string; prompt?: string; }
export function suggestCardAiAction(title: string, details: string[], extraHints: string[] = []): CardAiAction {
  const hint = [
    ...details.map((r) => r.replace(/^\s*(?:-\s*|\*\s+)/, "").trim()).filter((l) => ADVICE_RE.test(l) || AI_RE.test(l)),
    ...extraHints,
  ].map(stripMarkdownToPlain).join(" ");
  const signal = `${title} ${hint}`;
  const ai = tr().todos.ai;
  if (/回复|答复|拟稿|起草|通知|催办|同步.*结果|确认.*方式|给.*发/.test(signal)) { // i18n-ignore: keyword detection on todo text
    return { kind: "draft", label: ai.draft, prompt: ai.draftPrompt(title) };
  }
  if (/清单|议题|方案|评估|排查|修复|准备|筹备|整理|梳理|规划|预约|预订|行程|备忘/.test(signal)) { // i18n-ignore: keyword detection on todo text
    return { kind: "plan", label: ai.plan, prompt: ai.planPrompt(title) };
  }
  return { kind: "ask", label: ai.ask };
}
