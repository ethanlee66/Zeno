/** What the computer sends, read defensively: a missing or odd field never crashes a screen and never looks safer than it is. */

import type { Topic } from "./chat.ts";
import type { Choice } from "./engine.ts";
import { inline } from "./inline.ts";
import { parseRich, readingText } from "./rich.ts";
import { decodeLogo } from "../logo/logoStyle.ts";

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
  createdAt: number;
  updatedAt: string;
  updatedAtMs: number;
  inferred: boolean;
  domainReason: string;
  lastError: string;
  rejectReason: string;
  started: boolean;
  running: boolean;
  /** Normalized session outcome from receipt: `completed`, `failed`, `cancelled`, `running`, or empty. */
  sessionStatus: string;
  /** When the session finished (ms since epoch), or 0 when not recorded. */
  finishedAt: number;
  /** Short conclusion extracted when the session finished. */
  resultSummary: string;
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
  /** What its session runs with. */
  engine: Choice | null;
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
  permissions: Permission[];
  topics?: Topic[];
  workspaces: Workspace[];
  /** As the console writes it down. */
  logo: string | null;
  locale?: string | null;
  startedAt: number;
}

export type Item =
  | { kind: "permission"; id: string; permission: Permission }
  | { kind: "card"; id: string; card: Card }
  | { kind: "topic"; id: string; topic: Topic };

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

/** The program, model and effort a started task runs with; `null` when the computer did not say. */
function parseTaskChoice(receipt: Json, payload: Json): Choice | null {
  const provider = str(receipt.provider) || str(payload.provider);
  const runnerId = str(receipt.runner_id) || provider;
  if (!runnerId) return null;
  const [option] = Object.entries(obj(payload.model_options));
  return {
    runnerId,
    provider: provider || runnerId,
    model: str(receipt.model) || str(payload.model),
    effortId: option?.[0] ?? "",
    effort: str(option?.[1]),
  };
}

/** One line of markdown without its marks. The computer may have cut it, which leaves half of a pair. */
export const plainLine = (text: string): string =>
  inline(text.trim().replace(/^(?:[-*+>]|\d+\.)\s+/, ""), false)
    .map((p) => p.text)
    .join("")
    .replace(/\*\*|`/g, "")
    .trim();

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
    createdAt: time(c.created_at),
    updatedAt: str(c.updated_at),
    updatedAtMs: time(c.updated_at),
    inferred: c.inferred_domain === true,
    domainReason: str(c.domain_reason),
    lastError: str(c.last_error),
    rejectReason: str(c.reject_reason),
    started: Boolean(str(receipt.session_id)),
    running: c.session_active === true,
    sessionStatus: str(receipt.session_status).trim().toLowerCase(),
    finishedAt: time(receipt.finished_at),
    resultSummary: plainLine(str(receipt.result_summary)),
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
    engine: parseTaskChoice(receipt, p),
  };
}
export const parseCards = (raw: unknown): Card[] => list(raw).map(parseCard).filter(present);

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

/** The console's logo, whose background is the theme colour; null when it never saved one or this app cannot draw it. */
export const parseLogo = (raw: unknown): string | null => {
  const { logo } = obj(raw);
  return typeof logo === "string" && decodeLogo(logo) ? logo : null;
};

/** The console's locale (`zh-CN` or `en`); null when not provided or unrecognised. */
export const parseLocale = (raw: unknown): string | null => {
  const loc = str(obj(raw).locale).trim();
  return loc === "zh-CN" || loc === "en" ? loc : null;
};

const HAS_SESSION: readonly string[] = ["executing", "executed", "failed"];
const PLAN_BLOCKED_SESSION_STATUSES: readonly string[] = ["failed", "error", "cancelled"];
/** Started, so there is a conversation to show. */
export const hasTalk = (c: Card): boolean => c.started && HAS_SESSION.includes(c.status);
/** A started session whose plan is ready and waits for owner approval or revision. */
export const isPlanReady = (c: Card): boolean =>
  c.status === "executed"
  && !c.running
  && c.designPhase === "design_ready"
  && !PLAN_BLOCKED_SESSION_STATUSES.includes(c.sessionStatus);
/** Everything waiting for the owner: tool approvals by urgency, plans, then chat choice questions, newest first. */
export function waitingItems(s: Snapshot, now: number): Item[] {
  const permissions = s.permissions
    .filter((p) => p.deadline > now)
    .sort((a, b) => a.deadline - b.deadline)
    .map((permission): Item => ({ kind: "permission", id: permission.id, permission }));
  const plans = s.cards
    .filter(isPlanReady)
    .sort((a, b) => b.createdAt - a.createdAt)
    .map((card): Item => ({ kind: "card", id: card.id, card }));
  const topics = (s.topics ?? [])
    .filter((topic) => topic.pendingQuestion)
    .sort((a, b) => b.updatedAt - a.updatedAt)
    .map((topic): Item => ({ kind: "topic", id: topic.id, topic }));
  return [...permissions, ...plans, ...topics];
}
export const runningCards = (s: Snapshot): Card[] =>
  s.cards.filter((c) => c.status === "executing" || (c.status === "executed" && c.running));

/** Running chat topics not already surfaced in `waitingItems` (pending choice or active permission). */
export function runningTopics(s: Snapshot, now: number): Topic[] {
  const activePermissions = new Set(s.permissions.filter((p) => p.deadline > now).map((p) => p.sessionId));
  return (s.topics ?? [])
    .filter((t) => t.running && !t.pendingQuestion && !activePermissions.has(t.id))
    .sort((a, b) => b.updatedAt - a.updatedAt);
}

export type CardOutcome = "completed" | "failed" | "cancelled";

/** How a finished task ended. */
export function cardOutcome(c: Card): CardOutcome {
  if (c.status === "failed" || c.sessionStatus === "failed" || c.sessionStatus === "error") return "failed";
  if (c.sessionStatus === "cancelled") return "cancelled";
  return "completed";
}

/** Timestamp used to sort and display finished tasks, preferring the recorded completion time. */
export const finishedTime = (c: Card): number => c.finishedAt || c.updatedAtMs || c.createdAt;

/** Executed (and no longer running or waiting for plan approval) or failed tasks; excludes legacy unstarted drafts. */
export const isFinishedCard = (c: Card): boolean =>
  c.status === "failed" || (c.status === "executed" && !c.running && !isPlanReady(c));

/** Completed, failed and cancelled dispatched tasks, newest finished first. */
export const finishedCards = (s: Snapshot): Card[] =>
  s.cards
    .filter(isFinishedCard)
    .sort((a, b) => finishedTime(b) - finishedTime(a) || b.createdAt - a.createdAt);

/** Adaptive master-list width in split-pane layout (keeps titles legible on foldables without starving the detail pane). */
export const listPaneWidth = (screenWidth: number): number =>
  Math.max(340, Math.min(420, Math.round(screenWidth * 0.44)));

export interface PaneLayout {
  /** Whether the list and detail pane are shown side-by-side. */
  split: boolean;
  /** Width of the list (`Under`): full screen unless a detail pane is open on a wide screen. */
  listWidth: number;
  /** Width of an open detail pane (`Pane`): remaining space when split, full screen otherwise. */
  paneWidth: number;
  /** Wide-screen horizontal offset for an open detail pane and the split divider. */
  paneEdge: number;
  /** Whether the list is visible and reachable beneath any open detail pane. */
  listShown: boolean;
  /** Whether the vertical split divider between list and detail is visible. */
  showDivider: boolean;
}

/** Adaptive split/full layout for the master list and detail pane. Wide screens with no open detail expand the list to full width. */
export function paneLayout(screenWidth: number, wide: boolean, hasDetail: boolean, full: boolean): PaneLayout {
  const splitWidth = wide ? listPaneWidth(screenWidth) : screenWidth;
  const split = wide && hasDetail && !full;
  return {
    split,
    listWidth: wide && hasDetail ? splitWidth : screenWidth,
    paneWidth: split ? screenWidth - splitWidth : screenWidth,
    paneEdge: split ? splitWidth : 0,
    listShown: !hasDetail || split,
    showDivider: split,
  };
}

export const findCard = (s: Snapshot, id: string): Card | null =>
  s.cards.find((c) => c.id === id) ?? null;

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

export function putCard(s: Snapshot, card: Card): Snapshot {
  // A decision's answer does not say whether the session runs; keep what the list said.
  const swap = (c: Card) => (c.id === card.id ? { ...card, running: card.running || c.running } : c);
  const cards = s.cards.some((c) => c.id === card.id) ? s.cards.map(swap) : [card, ...s.cards];
  return { ...s, cards };
}
