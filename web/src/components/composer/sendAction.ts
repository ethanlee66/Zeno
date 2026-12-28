/** What Enter does during a reply that takes messages live; ⌘/Ctrl+Enter does the other. */
export type SteerMode = "steer" | "queue";
export type SendAction = "save" | "send" | "queue" | "steer" | "interrupt";

export interface SendSituation {
  editing: boolean;
  running: boolean;
  /** The engine can take a message into the reply it is writing. */
  steerLive: boolean;
  mode: SteerMode;
  hasAttachments: boolean;
}

/** What Enter and the send button do right now; `alt`: with ⌘/Ctrl held. */
export function sendAction({ editing, running, steerLive, mode, hasAttachments }: SendSituation, alt: boolean): SendAction {
  if (editing) return "save";
  if (!running) return "send";
  if (!steerLive) return alt ? "interrupt" : "queue";
  // Only text goes into a running reply.
  return (mode === "steer") !== alt && !hasAttachments ? "steer" : "queue";
}
