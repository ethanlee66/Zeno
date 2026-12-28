import type { UpdateEvent, UpdateState } from "./updaterRules";

/** The last time the owner had the update window in front of them, and for which version. */
export interface UpdateReminder { version: string; at: number }

/** "Remind me later", also across restarts. */
export const REMIND_AFTER_MS = 24 * 60 * 60 * 1_000;

/** Whether the update window comes up by itself. An owner who asked for the check already has the window. */
export function shouldPromptUpdate(
  event: UpdateEvent,
  state: UpdateState,
  reminder: UpdateReminder | undefined,
  now: number,
): boolean {
  if (!state.pending) return false;
  if (event.type === "downloaded") return true;
  if (event.origin === "owner") return false;
  if (!reminder || reminder.version !== state.latestVersion) return true;
  // A clock that was set back must not silence the reminder.
  return now < reminder.at || now - reminder.at >= REMIND_AFTER_MS;
}

export interface UpdatePrompterOptions {
  getState: () => UpdateState;
  getReminder: () => UpdateReminder | undefined;
  setReminder: (reminder: UpdateReminder) => void;
  isWindowShown: () => boolean;
  /** Leaves the keyboard where it is; false when the page could not be shown. */
  openWindow: () => Promise<boolean>;
  notify: (state: UpdateState) => void;
  now?: () => number;
}

/** The only place that decides how an update reaches the owner: the window, and a notification only if that fails. */
export class UpdatePrompter {
  constructor(private readonly opts: UpdatePrompterOptions) {}

  private now(): number { return this.opts.now?.() ?? Date.now(); }

  async handle(event: UpdateEvent): Promise<void> {
    if (this.opts.isWindowShown()) return;
    if (!shouldPromptUpdate(event, this.opts.getState(), this.opts.getReminder(), this.now())) return;
    if (!await this.opts.openWindow()) this.opts.notify(this.opts.getState());
    this.seen();
  }

  /** The owner has seen what is pending: the next reminder counts from now. */
  seen(): void {
    const { pending, latestVersion } = this.opts.getState();
    if (pending && latestVersion) this.opts.setReminder({ version: latestVersion, at: this.now() });
  }
}
