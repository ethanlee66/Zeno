import type { ChatThoughtRecord, ChatToolRecord, DomainRepo, ReplyImage, TaskInputRef } from "../../types";
import type { FilePreviewItem } from "../../utils/filePreviewBus";
import type { OwnerMessage } from "./ownerText";

export type SessionWorkspaceChoice =
  | { kind: "repo"; repo: DomainRepo }
  | { kind: "session_dir" };

export interface SessionTurnItem {
  turn: number;
  userText: string;
  saidBy: OwnerMessage["by"];
  assistantText: string;
  images?: ReplyImage[];
  toolCalls: ChatToolRecord[];
  thoughts?: ChatThoughtRecord[];
  previewItems: FilePreviewItem[];
  turnError?: string;
  durationSeconds?: number;
  startedAt?: string;
  /** The turn's own message and files; missing when only a shortened copy of the message is known. */
  resend?: ResendTurn;
}

export interface ResendTurn {
  text: string;
  inputs: TaskInputRef[];
}

export interface AgentSessionHandle {
  focus: () => void;
  prefill: (prompt: string) => void;
}
