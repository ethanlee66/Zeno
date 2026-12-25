import type { Inbox } from "./hooks";
import type { TodoStore } from "./logic/todoStore.ts";

/** What is open above the list; the last entry is on screen.
 *  `seen`: the version the owner is looking at (`cardVersion` / `groupVersion`). */
export type Route =
  | { kind: "card"; id: string; readOnly?: boolean; seen?: string }
  | { kind: "group"; id: string; seen?: string }
  | { kind: "permission"; id: string }
  /** `domain`: only for a topic that is not on the computer yet. */
  | { kind: "chat"; id: string; domain?: string }
  | { kind: "topics" }
  | { kind: "todo"; id: string; domain: string }
  | { kind: "todoList"; which: "snoozed" | "done" }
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
  /** Versions of cards whose long task text was opened (`cardVersion`), and tool approvals whose long input was. */
  opened: ReadonlySet<string>;
  markOpened: (version: string) => void;
}
