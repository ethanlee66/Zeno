/** What the computer sends, read defensively: a missing or odd field never crashes a screen and never looks safer than it is. */

import { parseRich, readingText } from "./rich.ts";
import { isAccent, type Accent } from "./tokens.ts";

export type Json = Record<string, unknown>;

/** `copy`: a separate git copy. `folder`: works directly in the owner's folder. `own`: the task's own folder. */
export type Target = "copy" | "folder" | "own";
export interface CardInput {
  name: string;
  thirdParty: boolean;
  crossDomain: boolean;
  sourceDomain: string | null;
}
export interface MissingInput {
  name: string;
  pick: boolean;
}
/** A file the session left for the owner. `stored`: kept by the computer, so it can be fetched. */
export interface Delivered {
  index: number;
  name: string;
  size: number | null;
  stored: boolean;
  /** It looks like it contains a key or a password. */
  secret: boolean;
}
export interface Card {
  id: string;
  domain: string;
  status: string;
  hash: string;
  createdAt: number;
  updatedAt: string;
  groupId: string | null;
  inferred: boolean;
  domainReason: string;
  queued: boolean;
  autoNote: string;
  waitingInputs: boolean;
  lastError: string;
  started: boolean;
  running: boolean;
  title: string;
  prompt: string;
  reason: string;
  acceptance: string[];
  repoName: string;
  repoPath: string;
  branch: string;
  target: Target;
  model: string;
  planFirst: boolean;
  inputs: CardInput[];
  missing: MissingInput[];
  todoId: string | null;
  /** `design`, `design_ready` (waits for the owner), `dispatching`, `implementing`; empty without a plan first. */
  designPhase: string;
  delivery: Delivered[];
  /** Its folder was cleaned up; the session can't go on. */
  reclaimed: boolean;
}
export interface Group {
  id: string;
  domain: string;
  status: string;
  title: string;
  createdAt: number;
  approved: boolean;
  summary: string;
  reviewId: string | null;
  reviewState: string;
  children: Card[];
  review: Card | null;
}
export interface Permission {
  id: string;
  sessionId: string;
  domain: string;
  tool: string;
  input: string;
  chatAllowed: boolean;
  deadline: number;
}
export interface Workspace {
  id: string;
  label: string;
  color: string | null;
}
export interface Snapshot {
  cards: Card[];
  groups: Group[];
  permissions: Permission[];
  workspaces: Workspace[];
  accent: Accent | null;
  startedAt: number;
}

export type Item =
  | { kind: "permission"; id: string; permission: Permission }
  | { kind: "group"; id: string; group: Group }
  | { kind: "card"; id: string; card: Card };

export const obj = (v: unknown): Json => (v && typeof v === "object" && !Array.isArray(v) ? (v as Json) : {});
export const str = (v: unknown): string => (typeof v === "string" ? v : "");
export const list = (v: unknown): unknown[] => (Array.isArray(v) ? v : []);
const time = (v: unknown): number => {
  const t = Date.parse(str(v));
  return Number.isNaN(t) ? 0 : t;
};
const present = <T,>(v: T | null): v is T => v !== null;

/** A card without its own folder has no path yet or one under Zeno's `session-workspaces`; any other folder is the owner's. */
function targetOf(kind: string, path: string): Target {
  if (kind === "worktree") return "copy";
  if (kind === "session_dir" && (!path || /[\\/]session-workspaces([\\/]|$)/.test(path))) return "own";
  return "folder";
}

const parseDelivery = (raw: unknown): Delivered[] =>
  list(obj(raw).files)
    .map(obj)
    .filter((f) => str(f.name))
    .map((f) => {
      const index = typeof f.index === "number" && Number.isInteger(f.index) && f.index > 0 ? f.index : 0;
      return {
        index,
        name: str(f.name),
        size: typeof f.size === "number" ? f.size : null,
        stored: f.stored === true && index > 0,
        secret: f.suspected_secret === true,
      };
    });

export function parseCard(raw: unknown): Card | null {
  const c = obj(raw);
  const p = obj(c.payload);
  const receipt = obj(c.receipt);
  const id = str(c.id);
  if (!id) return null;
  const repoPath = str(p.repo_path);
  return {
    id,
    domain: str(c.domain),
    status: str(c.status),
    hash: str(c.content_hash),
    createdAt: time(c.created_at),
    updatedAt: str(c.updated_at),
    groupId: str(c.group_id) || null,
    inferred: c.inferred_domain === true,
    domainReason: str(c.domain_reason),
    queued: c.auto_state === "queued",
    autoNote: str(c.auto_note),
    waitingInputs: Boolean(c.waiting_inputs),
    lastError: str(c.last_error),
    started: Boolean(str(receipt.session_id)),
    running: c.session_active === true,
    title: str(p.title),
    prompt: str(p.prompt),
    reason: str(p.reason),
    acceptance: list(p.acceptance).map(str).filter(Boolean),
    repoName: str(p.repo_name),
    repoPath,
    branch: str(p.branch),
    target: targetOf(str(p.workspace_kind), repoPath),
    model: str(p.model),
    planFirst: p.design_first === true,
    inputs: list(p.inputs)
      .map(obj)
      .map((i) => ({
        name: str(i.name) || str(i.path),
        thirdParty: i.third_party === true,
        crossDomain: i.cross_domain === true,
        sourceDomain: str(i.source_domain) || null,
      })),
    missing: list(p.source_attachments)
      .map(obj)
      .map((n) => ({ name: str(n.name), pick: n.status === "pending_pick" })),
    todoId: str(c.todo_id) || null,
    designPhase: str(receipt.design_phase),
    delivery: parseDelivery(receipt.delivery),
    reclaimed: Boolean(str(receipt.workspace_reclaimed_at)),
  };
}
export const parseCards = (raw: unknown): Card[] => list(raw).map(parseCard).filter(present);

export function parseGroup(raw: unknown): Group | null {
  const v = obj(raw);
  const g = obj(v.group);
  const id = str(g.id);
  if (!id) return null;
  return {
    id,
    domain: str(g.domain),
    status: str(g.status),
    title: str(g.title) || str(g.goal),
    createdAt: time(g.created_at),
    approved: Boolean(str(g.approved_at)),
    summary: str(g.summary),
    reviewId: str(g.review_id) || null,
    reviewState: str(g.review_state),
    children: parseCards(v.children),
    review: parseCard(v.review),
  };
}
export const parseGroups = (raw: unknown): Group[] => list(raw).map(parseGroup).filter(present);

/** `at`: when the request was sent, so the countdown errs on the short side. */
export const parsePermissions = (raw: unknown, at: number): Permission[] =>
  list(raw)
    .map(obj)
    .filter((p) => str(p.request_id) && str(p.session_id))
    .map((p) => ({
      id: str(p.request_id),
      sessionId: str(p.session_id),
      domain: str(p.domain),
      tool: str(p.tool),
      input: str(p.full_input),
      chatAllowed: p.allow_session_available === true,
      deadline: at + (typeof p.expires_in_seconds === "number" ? p.expires_in_seconds : 0) * 1000,
    }));

export const parseWorkspaces = (raw: unknown): Workspace[] =>
  list(raw)
    .map(obj)
    .filter((d) => str(d.id))
    .map((d) => ({
      id: str(d.id),
      label: str(d.short_label) || str(d.label) || str(d.id),
      color: /^#[0-9a-f]{6}$/i.test(str(d.color)) ? str(d.color) : null,
    }));

/** The console's accent colour; null when it never saved one or does not say. */
export const parseAccent = (raw: unknown): Accent | null => {
  const a = obj(raw).accent;
  return isAccent(a) ? a : null;
};

export const isPending = (c: Card): boolean => c.status === "pending_approval";
const HAS_SESSION: readonly string[] = ["executing", "executed", "failed"];
/** Started, so there is a conversation to show. */
export const hasTalk = (c: Card): boolean => c.started && HAS_SESSION.includes(c.status);
export const isWaiting = (c: Card): boolean => isPending(c) && !c.queued;
export const groupCards = (g: Group): Card[] => (g.review ? [...g.children, g.review] : g.children);

/** Groups of waiting cards that the group list does not hold (it is capped), to be fetched one by one. */
export function missingGroupIds(cards: Card[], groups: Group[]): string[] {
  const known = new Set(groups.map((g) => g.id));
  return [
    ...new Set(
      cards
        .filter(isWaiting)
        .map((c) => c.groupId)
        .filter((id): id is string => Boolean(id) && !known.has(id ?? "")),
    ),
  ];
}

/** The pending group that decides about this card, if any. */
export const pendingGroupOf = (s: Snapshot, card: Card): Group | null =>
  s.groups
    .filter((g) => g.status === "pending")
    .find((g) => g.id === card.groupId || groupCards(g).some((c) => c.id === card.id)) ?? null;

/** Everything waiting for the owner: tool approvals by urgency, then groups and cards, newest first. */
export function waitingItems(s: Snapshot, now: number): Item[] {
  const reviews = new Set(s.groups.map((g) => g.reviewId));
  const permissions = s.permissions
    .filter((p) => p.deadline > now)
    .sort((a, b) => a.deadline - b.deadline)
    .map((permission): Item => ({ kind: "permission", id: permission.id, permission }));
  const groups = s.groups
    .filter((g) => g.status === "pending")
    .map((group) => ({ at: group.createdAt, item: { kind: "group", id: group.id, group } as Item }));
  const cards = s.cards
    .filter((c) => isWaiting(c) && !reviews.has(c.id) && !pendingGroupOf(s, c))
    .map((card) => ({ at: card.createdAt, item: { kind: "card", id: card.id, card } as Item }));
  const newestFirst = [...groups, ...cards].sort((a, b) => b.at - a.at).map((r) => r.item);
  return [...permissions, ...newestFirst];
}
export const runningCards = (s: Snapshot): Card[] =>
  s.cards.filter((c) => c.status === "executing" || (c.status === "executed" && c.running));

export const findCard = (s: Snapshot, id: string): Card | null =>
  s.cards.find((c) => c.id === id) ?? s.groups.flatMap(groupCards).find((c) => c.id === id) ?? null;

/** Identifies the exact version on screen; a different value means the owner has to look again. */
export const cardVersion = (c: Card): string => `${c.id}:${c.hash}`;
export const groupVersion = (g: Group): string =>
  groupCards(g).filter(isPending).map(cardVersion).sort().join("|");

/** The hash of every card the approval would start; a card without one is left out and the group is not approvable. */
export const expectedHashes = (g: Group): Record<string, string> =>
  Object.fromEntries(
    groupCards(g)
      .filter((c) => isPending(c) && c.hash)
      .map((c) => [c.id, c.hash]),
  );

export const canApproveCard = (c: Card): boolean => isWaiting(c) && !c.waitingInputs && Boolean(c.hash);
export function canApproveGroup(g: Group): boolean {
  const pending = groupCards(g).filter(isPending);
  return (
    g.status === "pending" && g.children.some(isPending) && pending.every((c) => c.hash && !c.waitingInputs)
  );
}

const COLUMNS = 44;
const MAX_LINES = 12;
/** More than about 12 lines on a phone. Decided from the text alone: only a text that is long by this rule is ever cut. */
export function isLong(text: string): boolean {
  let lines = 0;
  for (const line of text.split("\n")) {
    let width = 0;
    for (const ch of line) width += (ch.codePointAt(0) ?? 0) > 0x2e7f ? 2 : 1;
    lines += Math.max(1, Math.ceil(width / COLUMNS));
    if (lines > MAX_LINES) return true;
  }
  return false;
}
/** The same rule for text shown by `Rich`: counted as it is read, without the frame lines the app replaces. */
export const isLongRich = (text: string): boolean => isLong(readingText(parseRich(text)));
/** Cards whose long task text was not opened in this version yet. */
export const unread = (cards: Card[], opened: ReadonlySet<string>): Card[] =>
  cards.filter((c) => isPending(c) && isLongRich(c.prompt) && !opened.has(cardVersion(c)));

const RELEASE = /合并|推送|发布(?!会)|上线|\b(merg|push|releas|deploy)/i;
/** The text asks for (or mentions) merging, pushing or releasing, which the approval may then also allow. */
export const mentionsRelease = (c: Card): boolean =>
  RELEASE.test([c.title, c.prompt, c.reason, ...c.acceptance].join("\n"));

export function putCard(s: Snapshot, card: Card): Snapshot {
  // A decision's answer does not say whether the session runs; keep what the list said.
  const swap = (c: Card) => (c.id === card.id ? { ...card, running: card.running || c.running } : c);
  const cards = s.cards.some((c) => c.id === card.id) ? s.cards.map(swap) : [card, ...s.cards];
  return {
    ...s,
    cards,
    groups: s.groups.map((g) => ({
      ...g,
      children: g.children.map(swap),
      review: g.review && swap(g.review),
    })),
  };
}
export function putGroup(s: Snapshot, group: Group): Snapshot {
  const groups = s.groups.some((g) => g.id === group.id)
    ? s.groups.map((g) => (g.id === group.id ? group : g))
    : [group, ...s.groups];
  return groupCards(group).reduce(putCard, { ...s, groups });
}

/** What the list shows, to tell a changed list from a refreshed one. */
export function listKey(s: Snapshot, now: number): string {
  const waiting = waitingItems(s, now).map((i) => `${i.kind}:${i.id}`);
  const running = runningCards(s).map((c) => c.id);
  return [...waiting, "|", ...running].join(" ");
}
