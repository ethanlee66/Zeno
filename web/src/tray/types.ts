import type { DesktopAction, DomainScope, TodoWorkbenchSummary } from "../types";

/** What the desktop app hands to the panel: `Attention` of `desktop/src/main/attention.ts`. */
export type WaitingKind = "permission" | "plan" | "question" | "finished" | "failed";
export interface WaitingItem {
  kind: WaitingKind; title: string; at: number | null; action: DesktopAction; domain: DomainScope; proposalId: string | null;
  /** Workbench fields of a to-do; they name the turn when it is moved back to the to-dos. */
  turn: Partial<Pick<TodoWorkbenchSummary, "proposal_id" | "proposal_status" | "session_status" | "finished_at">> | null;
}
export interface RunningItem { title: string; action: DesktopAction; domain: DomainScope; proposalId: string | null }
/** `time`: "HH:MM" when it is due today at a time. */
export interface DueItem { title: string; overdue: boolean; time: string | null; action: DesktopAction }
export interface AlertItem { title: string; action: DesktopAction | null }
export interface Attention { alerts: AlertItem[]; waiting: WaitingItem[]; running: RunningItem[]; due: DueItem[] }

export interface TrayPanelBridge {
  onAttention: (cb: (attention: Attention | null) => void) => () => void;
  onShow: (cb: () => void) => () => void;
  refresh: () => void;
  setHeight: (px: number) => void;
  /** Shows the console there and hides the panel. */
  open: (action?: DesktopAction) => void;
  hide: () => void;
}
