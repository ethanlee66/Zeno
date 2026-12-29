import type { Inbox } from "./hooks";
import type { TodoStore } from "./logic/todoStore.ts";

/** What is open above the list; the last entry is on screen. */
export type Route =
  /** A session. `readOnly`: from an old record in a chat. */
  | { kind: "card"; id: string; readOnly?: boolean }
  /** A topic that Zeno opened from a chat, or a to-do it handed work to. */
  | { kind: "child"; id: string }
  | { kind: "permission"; id: string }
  /** `domain`: only for a topic that is not on the computer yet. */
  | { kind: "chat"; id: string; domain?: string }
  | { kind: "topics" }
  | { kind: "todo"; id: string; domain: string }
  | { kind: "todoList"; which: "snoozed" | "done" }
  | { kind: "taskHistory" }
  | { kind: "status" }
  | { kind: "setup" };
export const routeKey = (r: Route): string => ("id" in r ? `${r.kind}:${r.id}` : r.kind);

/** `push` goes back to a screen that is open already. `close` removes exactly this screen, whatever is on top by then. */
export interface Nav {
  push: (r: Route) => void;
  back: () => void;
  close: (r: Route) => void;
  replace: (from: Route, to: Route) => void;
}
/** What every detail screen needs. */
export interface Desk {
  inbox: Inbox;
  todos: TodoStore;
  nav: Nav;
  canApprove: boolean;
  canSend: boolean;
  /** Tool approvals whose long input was opened. */
  opened: ReadonlySet<string>;
  markOpened: (key: string) => void;
}
