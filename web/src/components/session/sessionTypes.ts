import type { DomainRepo, ReplyImage, TaskInputRef } from "../../types";
import type { FilePreviewItem } from "../../utils/filePreviewBus";
import type { OwnerMessage } from "./ownerText";
import type { SteeredPart, TurnPart } from "./turnParts";

export type SessionWorkspaceChoice =
  | { kind: "repo"; repo: DomainRepo }
  | { kind: "session_dir" };

export interface SessionTurnItem {
  turn: number;
  userText: string;
  saidBy: OwnerMessage["by"];
  assistantText: string;
  images?: ReplyImage[];
  /** What happened up to each message the owner sent while the turn ran; the other fields tell what came after. */
  before: SteeredPart[];
  toolCalls: TurnPart["toolCalls"];
  thoughts: TurnPart["thoughts"];
  previewItems: FilePreviewItem[];
  turnError?: string;
  durationSeconds?: number;
  startedAt?: string;
  /** The owner may change the message and send it again. */
  editable?: boolean;
  /** When the message was sent. */
  userAt?: string;
  /** The turn's own message and files; missing when only a shortened copy of the message is known. */
  resend?: ResendTurn;
}

export interface ResendTurn {
  text: string;
  inputs: TaskInputRef[];
}

/** A turn of a session. */
export interface TurnRef { proposalId: string; turn: number; }

/** A sent message the owner wants to change. */
export interface EditableTurn extends TurnRef, ResendTurn {
  at: string;
  keepsWork: boolean;
}

export interface AgentSessionHandle {
  focus: () => void;
  prefill: (prompt: string) => void;
}
