import type { ActionProposal, ReplyImage, TaskInputRef } from "./types";

export interface SessionEventRecord {
  seq: number;
  turn: number;
  ts: string;
  kind: "turn_start" | "tool_start" | "tool_done" | "text" | "thinking" | "error" | "turn_end" | "steer" | "rewind" | string;
  /** `rewind`: the turns from this one on were removed. */
  from_turn?: number;
  step_id?: string;
  name?: string;
  arguments?: Record<string, unknown>;
  summary?: string;
  text?: string;
  ok?: boolean;
  duration_ms?: number;
}

export interface SessionProgressSummary {
  step_count: number;
  active_steps: number;
  completed_steps: number;
  current_label?: string;
  current_detail?: string;
  started_at?: string;
  elapsed_seconds?: number;
}

/** The predicted next input of the owner; `text` is one line to send. */
export interface SessionNextInput {
  kind: "accept" | "continue" | "check" | "explain" | "verify" | "release";
  text: string;
}

export interface SessionMessageItem {
  role: string;
  text: string;
  turn?: number;
  /** The owner may change this message and send it again; everything after it is then removed. */
  editable?: boolean;
  /** Went into the turn while it ran. */
  steer?: boolean;
  inputs?: TaskInputRef[];
  images?: ReplyImage[];
  /** Who wrote a user message: `owner` / `suggested` / `zeno`. */
  via?: string;
  at?: string;
  next?: SessionNextInput;
}

export interface SessionSnapshotData {
  state?: string;
  status?: string;
  /** The running turn needs an answer or an approval, given in the runner's own app (`link`). */
  waiting_for_owner?: boolean;
  started_at?: string;
  updated_at?: string;
  messages?: SessionMessageItem[];
  link?: string;
  provider?: string;
  model?: string;
  branch?: string;
  worktree_path?: string;
  error?: string;
  progress?: SessionProgressSummary;
}

export interface SessionEventsResponse {
  ok: boolean;
  error?: string;
  session_id: string;
  runner_id: string;
  supports_events: boolean;
  turn_count: number;
  snapshot: SessionSnapshotData;
  events: SessionEventRecord[];
  proposal?: ActionProposal;
  summary?: string | null;
}
