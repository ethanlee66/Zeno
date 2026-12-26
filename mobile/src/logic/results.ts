import { obj, str, type Card, type Json } from "./model.ts";

/** An answer of the computer, or `null` when none arrived (timeout, lost connection): the action may still have happened. */
export type Reply = { status: number; body: Json } | null;

/** `unknown`: no usable answer, only a fresh look at the item tells. `handled`: decided before, here or elsewhere. */
export type Outcome =
  | "started"
  | "changed"
  | "allowed"
  | "denied"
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
}

/** Of an answer that says nothing about the item itself. */
export function common({ status, body }: NonNullable<Reply>): Verdict {
  if (status === 401 || status === 403) return { outcome: "notAllowed" };
  if (status === 404) return { outcome: "gone" };
  if (status === 429 || status === 503) return { outcome: "busy" };
  if (status >= 400 && status < 500) {
    return { outcome: "refused", reason: str(body.error).trim() || undefined };
  }
  return { outcome: "unknown" };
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
const SESSION_PHASE: Record<string, SessionPhase> = {
  running: "running",
  working: "running",
  in_progress: "running",
  executing: "running",
  queued: "running",
  pending: "running",
  waiting: "running",
  starting: "running",
  completed: "completed",
  done: "completed",
  finished: "completed",
  idle: "idle",
  failed: "failed",
  error: "failed",
  cancelled: "cancelled",
  canceled: "cancelled",
  aborted: "cancelled",
  stopped: "cancelled",
};
export function sessionView(reply: Reply): SessionView {
  if (reply?.status !== 200) return { phase: "unreadable", summary: "", error: "" };
  const snap = obj(reply.body.snapshot);
  const state = str(snap.state).trim().toLowerCase();
  return {
    phase: SESSION_PHASE[state] ?? "unreadable",
    summary: str(reply.body.summary),
    error: str(snap.error),
  };
}
