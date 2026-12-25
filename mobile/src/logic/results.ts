import { obj, list, parseCard, parseGroup, str, type Card, type Group, type Json } from "./model.ts";

/** An answer of the computer, or `null` when none arrived (timeout, lost connection): the action may still have happened. */
export type Reply = { status: number; body: Json } | null;

/** `unknown`: no usable answer, only a fresh look at the item tells. `handled`: decided before, here or elsewhere. */
export type Outcome =
  | "started"
  | "starting"
  | "startFailed"
  | "changed"
  | "grouped"
  | "rejected"
  | "allowed"
  | "denied"
  | "partial"
  | "noneStarted"
  | "handled"
  | "chatEnded"
  | "gone"
  | "notAllowed"
  | "busy"
  | "refused"
  | "unknown";
/** `reason`: the computer's own words for a refusal. */
export interface Verdict {
  outcome: Outcome;
  reason?: string;
  card?: Card;
  group?: Group;
  startedCount?: number;
  failedCount?: number;
}

function common({ status, body }: NonNullable<Reply>): Verdict {
  if (status === 401 || status === 403) return { outcome: "notAllowed" };
  if (status === 404) return { outcome: "gone" };
  if (status === 429 || status === 503) return { outcome: "busy" };
  if (status >= 400 && status < 500) {
    return { outcome: "refused", reason: str(body.error).trim() || undefined };
  }
  return { outcome: "unknown" };
}

export function approveCardVerdict(reply: Reply): Verdict {
  if (!reply) return { outcome: "unknown" };
  const { status, body } = reply;
  const card = parseCard(body.proposal) ?? undefined;
  const as = (outcome: Outcome): Verdict => ({ outcome, card });
  if (status === 200) return as("started");
  if (status === 409) {
    switch (body.code) {
      case "already_executed":
        return as("started");
      case "executing":
        return as("starting");
      case "hash_mismatch":
        return as("changed");
      case "group_member":
        return as("grouped");
      default:
        return as("handled");
    }
  }
  if (status === 500 && card?.status === "failed") return as("startFailed");
  return { ...common(reply), card };
}

export function rejectCardVerdict(reply: Reply): Verdict {
  if (!reply) return { outcome: "unknown" };
  const card = parseCard(reply.body.proposal) ?? undefined;
  if (reply.status === 200) return { outcome: "rejected", card };
  if (reply.status === 409) return { outcome: "handled", card };
  return { ...common(reply), card };
}

export function approveGroupVerdict(reply: Reply): Verdict {
  if (!reply) return { outcome: "unknown" };
  const { status, body } = reply;
  const group = parseGroup(body.task_group) ?? undefined;
  if (status === 409) return { outcome: group?.approved ? "started" : "handled", group };
  if (status !== 200) return { ...common(reply), group };
  // `ok` of the whole answer only says the request was processed; each card has its own result.
  const results = list(body.results).map(obj);
  const running = results.filter(
    (r) => r.ok === true || (r.code === "skipped" && ["executed", "executing"].includes(str(r.status))),
  ).length;
  const dropped = results.filter(
    (r) => r.code === "skipped" && ["rejected", "expired"].includes(str(r.status)),
  ).length;
  const failedCount = results.length - running - dropped + (group?.reviewState === "not_approved" ? 1 : 0);
  let outcome: Outcome = "started";
  if (running === 0) outcome = "noneStarted";
  else if (failedCount > 0) outcome = "partial";
  return {
    outcome,
    group,
    startedCount: running,
    failedCount,
  };
}

export function rejectGroupVerdict(reply: Reply): Verdict {
  if (!reply) return { outcome: "unknown" };
  const group = parseGroup(reply.body.task_group) ?? undefined;
  if (reply.status === 200) return { outcome: "rejected", group };
  if (reply.status === 409) return { outcome: "handled", group };
  return { ...common(reply), group };
}

export type Decision = "allow_once" | "allow_session" | "deny";
export function decideVerdict(reply: Reply, decision: Decision): Verdict {
  if (!reply) return { outcome: "unknown" };
  if (reply.status === 200) return { outcome: decision === "deny" ? "denied" : "allowed" };
  if (reply.status === 404 || reply.status === 409) return { outcome: "handled" };
  if (reply.status === 403) {
    return { outcome: reply.body.code === "scope_required" ? "notAllowed" : "chatEnded" };
  }
  return common(reply);
}

/** `unreadable`: the computer could not tell. */
export type SessionPhase = "running" | "completed" | "idle" | "failed" | "cancelled" | "unreadable";
export interface SessionView {
  phase: SessionPhase;
  summary: string;
  error: string;
}
export function sessionView(reply: Reply): SessionView {
  if (reply?.status !== 200) return { phase: "unreadable", summary: "", error: "" };
  const snap = obj(reply.body.snapshot);
  const state = str(snap.state);
  const known = ["running", "completed", "idle", "failed", "cancelled"].includes(state);
  return {
    phase: known ? (state as SessionPhase) : "unreadable",
    summary: str(reply.body.summary),
    error: str(snap.error),
  };
}
