import type { ChatThoughtRecord, ChatToolRecord, DomainRepo } from "../../types";
import type { FilePreviewItem } from "../../utils/filePreviewBus";

export type SessionWorkspaceChoice =
  | { kind: "repo"; repo: DomainRepo }
  | { kind: "session_dir" };

export interface SessionTurnItem {
  turn: number;
  userText: string;
  assistantText: string;
  toolCalls: ChatToolRecord[];
  thoughts?: ChatThoughtRecord[];
  previewItems: FilePreviewItem[];
  turnError?: string;
  durationSeconds?: number;
  startedAt?: string;
}

export interface AgentSessionHandle {
  focus: () => void;
  prefill: (prompt: string) => void;
}
