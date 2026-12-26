/** The rows of a reply: what Zeno handed out in it (`spawns` of a message, `GET /api/chat/spawns`). */

import type { Route } from "../nav.ts";
import { isUnderway, type Child } from "./children.ts";
import { list, obj, str, type Json } from "./model.ts";

export interface Helper {
  /** Of the instruction; of the session for records from before there were child topics. */
  id: string;
  title: string;
  domain: string;
  /** `null` for old records: those are only read. */
  childId: string | null;
  /** The session; `null` until it has started. */
  taskId: string | null;
}
export interface SpawnStatus extends Helper {
  /** The computer's word for it; `unknown` when it said nothing about it. */
  state: string;
  reason: string;
  startedAt: number;
  finishedAt: number;
  latestText: string;
}

const time = (v: unknown): number => Date.parse(str(v)) || 0;

function parseHelper(raw: Json): Helper | null {
  const dispatchId = str(raw.dispatch_id);
  const taskId = str(raw.proposal_id) || null;
  const id = dispatchId || taskId;
  if (!id) return null;
  const childId = dispatchId ? str(raw.child_id) || null : null;
  return { id, title: str(raw.title), domain: str(raw.domain), childId, taskId };
}
export const parseHelpers = (raw: unknown): Helper[] => list(raw).flatMap((s) => parseHelper(obj(s)) ?? []);

export const parseSpawnStatuses = (raw: unknown): SpawnStatus[] =>
  list(raw)
    .map(obj)
    .flatMap((c) => {
      const helper = parseHelper(c);
      if (!helper) return [];
      return {
        ...helper,
        state: str(c.state) || "unknown",
        reason: str(c.reason).trim(),
        startedAt: time(c.started_at),
        finishedAt: time(c.finished_at),
        latestText: str(c.latest_text).trim(),
      };
    });

/** Where a row leads: its topic, or for an old record the session as it was. */
export function routeOf({ childId, taskId }: Pick<Helper, "childId" | "taskId">): Route | null {
  if (childId) return { kind: "child", id: childId };
  return taskId ? { kind: "card", id: taskId, readOnly: true } : null;
}

/** The rows in the order of the reply, with what the computer said about them. `heard` null: not asked yet. */
export function spawnRows(helpers: readonly Helper[], heard: readonly SpawnStatus[] | null): SpawnStatus[] {
  const isNamed = (s: SpawnStatus) => helpers.some((h) => h.id === s.id);
  const isAgain = (s: SpawnStatus) => s.childId !== null && helpers.some((h) => h.childId === s.childId);
  const rows = helpers.map((h): SpawnStatus => {
    // Given once more it has a new id, and takes the place of the first try.
    const again = heard?.findLast((s) => !isNamed(s) && s.childId !== null && s.childId === h.childId);
    const found = again ?? heard?.find((s) => s.id === h.id);
    if (found) return { ...found, title: found.title || h.title, domain: found.domain || h.domain };
    return { ...h, state: "unknown", reason: "", startedAt: 0, finishedAt: 0, latestText: "" };
  });
  return [...rows, ...(heard ?? []).filter((s) => !isNamed(s) && !isAgain(s))];
}

const POLL_MS = 5000;
const MOST_MS = 60_000;
/** When to ask again; `null`: nothing goes on by itself any more. `failures`: how often in a row no answer came. */
export function nextAsk(heard: readonly SpawnStatus[] | null, failures: number): number | null {
  if (failures > 0) return Math.min(POLL_MS * 2 ** failures, MOST_MS);
  return heard?.some((s) => isUnderway(s.state)) ? POLL_MS : null;
}

/** Topic states by id. */
export type Seen = ReadonlyMap<string, string>;
export const statesOf = (topics: readonly Child[]): Seen => new Map(topics.map((x) => [x.id, x.state]));

/** Whether a topic went on after its row had settled, e.g. because its plan was approved on the computer. `before`: the
 *  states when the rows were last asked about, so that one change is a reason to ask only once. `seen` takes their place:
 *  the topic list is read less often than the rows, so it also takes in what the list caught up with. */
export function followTopics(heard: readonly SpawnStatus[] | null, before: Seen, topics: readonly Child[]): { moved: boolean; seen: Seen } {
  const now = statesOf(topics);
  const seen = new Map(before);
  let moved = false;
  // Of several tries in one topic the last counts.
  const rows = new Map((heard ?? []).flatMap((s) => (s.childId ? [[s.childId, s.state] as const] : [])));
  for (const [id, row] of rows) {
    const state = now.get(id);
    if (state === undefined) continue;
    // The topic calls it failed as well when the work never started.
    if (state === (row === "not_started" ? "failed" : row)) seen.set(id, state);
    else if (state !== before.get(id)) moved = true;
  }
  // Rows that are asked about anyway find out by themselves.
  return { moved: moved && nextAsk(heard, 0) === null, seen };
}
