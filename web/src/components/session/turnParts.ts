import type { SessionMessageItem, SessionSnapshotData } from "../../sessionDetailTypes";
import type { ChatThoughtRecord, ChatToolRecord } from "../../types";
import { WAITING_STEP } from "../ask/agentTraceHelpers";
import type { TimelineItem, TimelineToolStep } from "../sessionDetailHelpers";
import { stripNextInput } from "./nextInput";

/** What the agent did and said in one stretch of a turn. */
export interface TurnPart {
  toolCalls: ChatToolRecord[];
  thoughts: ChatThoughtRecord[];
  text: string;
}

/** The stretch before a message the owner sent while the turn ran, with that message. */
export interface SteeredPart extends TurnPart {
  id: string;
  said: string;
  at?: string;
}

const toolRecord = (s: TimelineToolStep): ChatToolRecord => ({
  id: s.id,
  name: s.name,
  status: s.status === "done" ? "complete" : s.status,
  summary: s.summary || undefined,
  arguments: s.arguments,
  order: s.seq,
  at: s.startedTs || undefined,
  duration_ms: s.durationMs,
});

/** Splits a turn at the messages that joined it. `answers`: the stored replies between them, by {@link answersOf}. */
export function splitTurn(items: TimelineItem[], answers: string[] = []): { before: SteeredPart[]; last: TurnPart } {
  const before: SteeredPart[] = [];
  let part: TurnPart = { toolCalls: [], thoughts: [], text: "" };
  for (const it of items) {
    if (it.kind === "tool") {
      part.toolCalls.push(toolRecord(it));
    } else if (it.kind === "thinking") {
      part.thoughts.push({ id: it.id, text: it.text, order: it.seq, at: it.ts || undefined });
    } else if (it.kind === "text") {
      part.text = part.text ? `${part.text}\n\n${it.text}` : it.text;
    } else if (it.kind === "steer") {
      before.push({ ...part, text: answers[before.length] || part.text, id: it.id, said: it.text, at: it.ts || undefined });
      part = { toolCalls: [], thoughts: [], text: "" };
    }
  }
  return { before, last: part };
}

/** The replies of one turn in front of each message that joined it. The reply after the last one is not among them. */
export function answersOf(messages: SessionMessageItem[]): string[] {
  const answers: string[] = [];
  let text: string[] = [];
  for (const m of messages) {
    if (m.role === "assistant") {
      text.push(stripNextInput(m.text));
    } else if (m.steer) {
      answers.push(text.join("\n\n"));
      text = [];
    }
  }
  return answers;
}

/** The step of a running session that waits for the owner, as a chat stores it. */
export const waitingCall = (snapshot: SessionSnapshotData | null): ChatToolRecord | undefined =>
  snapshot?.waiting_for_owner
    ? { id: WAITING_STEP, name: WAITING_STEP, status: "running", arguments: snapshot.link ? { url: snapshot.link } : undefined }
    : undefined;
