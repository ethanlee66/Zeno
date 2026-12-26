/** Outbox reply drafts (`GET /api/outbox`, `POST /api/outbox/update`) and reply-voice attribution. */

import { list, obj, str } from "./model.ts";

export interface DraftVoice {
  level: "person" | "mixed" | "workspace";
  chat: string;
  turns: number;
}

export interface OutboxDraft {
  id: string;
  domain: string;
  channel: string;
  to: string;
  text: string;
  intent: string;
  todoId: string | null;
  status: "draft" | "copied" | "discarded";
  voice: DraftVoice | null;
  unvoiced: boolean;
  updatedAt: number;
}

function parseVoice(raw: unknown): DraftVoice | null {
  const v = obj(raw);
  const level = str(v.level);
  if (level !== "person" && level !== "mixed" && level !== "workspace") return null;
  const turns = typeof v.turns === "number" && v.turns > 0 ? Math.floor(v.turns) : 0;
  if (!turns) return null;
  return { level, chat: str(v.chat), turns };
}

export function parseOutboxDraft(raw: unknown): OutboxDraft | null {
  const d = obj(raw);
  const id = str(d.id);
  if (!id) return null;
  const rawStatus = str(d.status);
  const status: OutboxDraft["status"] =
    rawStatus === "copied" || rawStatus === "discarded" ? rawStatus : "draft";
  return {
    id,
    domain: str(d.domain),
    channel: str(d.channel) || "other",
    to: str(d.to),
    text: str(d.text),
    intent: str(d.intent),
    todoId: str(d.todo_id) || null,
    status,
    voice: parseVoice(d.voice),
    unvoiced: d.unvoiced === true,
    updatedAt: Date.parse(str(d.updated_at)) || 0,
  };
}

export const parseOutboxDrafts = (raw: unknown): OutboxDraft[] =>
  list(raw).flatMap((item) => parseOutboxDraft(item) ?? []);

/** Drafts the owner changed on this phone. A chat keeps a draft as it was written, so reading it again would bring the old
 *  text back. In memory only. */
const changed = new Map<string, OutboxDraft>();
const listeners = new Set<() => void>();
export function watchDrafts(listener: () => void): () => void {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}
export function rememberDraft(draft: OutboxDraft): void {
  changed.set(draft.id, draft);
  listeners.forEach((l) => l());
}
export function forgetDrafts(): void {
  changed.clear();
  listeners.forEach((l) => l());
}
export function newestDraft(draft: OutboxDraft): OutboxDraft {
  const known = changed.get(draft.id);
  return known && known.updatedAt >= draft.updatedAt ? known : draft;
}
