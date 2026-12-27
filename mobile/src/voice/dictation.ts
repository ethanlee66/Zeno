/** Released sooner than this, the recording goes on until the next tap. */
export const HOLD_MS = 300;
export const MAX_MS = 5 * 60_000;
/** Shorter than this nothing can have been said, and the phone may not even have written a file. */
const MIN_MS = 300;
const HINT_MS = 5000;

/** `asking`: the system's permission dialog is up. `reading`: the computer turns the recording into text. */
export type Phase = "idle" | "asking" | "starting" | "recording" | "reading" | "failed";
/** `again`: allowed now, press once more. */
export type Hint = "again" | "denied" | "noMicrophone" | "unheard" | "cloud";
export interface DictationState {
  phase: Phase;
  /** When the recording began. */
  since: number;
  /** The finger has moved off the button; letting go drops the recording. */
  away: boolean;
  /** Only while `idle`. */
  hint: Hint | null;
  /** The computer's own words on why it `failed`, if any. */
  detail: string;
}

/** A recording under way. */
export interface Take {
  /** Turns the microphone off, whatever happens. Resolves to the file. */
  stop: () => Promise<string>;
}
export type Heard = { text: string; cloud: boolean } | { failed: string };
export interface DictationWire {
  allowed: () => Promise<boolean>;
  /** Shows the system's dialog. */
  ask: () => Promise<boolean>;
  record: () => Promise<Take>;
  transcribe: (file: string) => Promise<Heard>;
  discard: (file: string) => void;
  write: (text: string) => void;
  now: () => number;
  /** Returns what calls it off. */
  later: (ms: number, run: () => void) => () => void;
}

export const IDLE: DictationState = { phase: "idle", since: 0, away: false, hint: null, detail: "" };

/** From the finger on the button to the text in the input. */
export class Dictation {
  state: DictationState = IDLE;
  private readonly wire: DictationWire;
  private readonly onChange: (state: DictationState) => void;
  /** Counts up whenever what is under way stops mattering; whoever comes back to another number only cleans up. */
  private run = 0;
  private take: Take | null = null;
  private file: string | null = null;
  /** When the finger came down, null once it no longer matters. */
  private pressedAt: number | null = null;
  /** Finished before it had started. */
  private ending = false;
  private stopTimer: () => void = () => {};

  constructor(wire: DictationWire, onChange: (state: DictationState) => void) {
    this.wire = wire;
    this.onChange = onChange;
  }

  /** `at`: any clock, as long as `release` uses the same. */
  press(at: number): void {
    const { phase } = this.state;
    if (phase === "starting" || phase === "recording") {
      this.pressedAt = null;
      this.finish();
    } else if (phase === "idle") {
      this.pressedAt = at;
      void this.begin();
    }
  }
  move(away: boolean): void {
    if (this.pressedAt !== null && away !== this.state.away) this.set({ ...this.state, away });
  }
  release(at: number): void {
    if (this.pressedAt === null) return;
    const held = at - this.pressedAt;
    this.pressedAt = null;
    if (this.state.away) this.cancel();
    else if (held >= HOLD_MS) this.finish();
  }
  /** A tap without a finger, e.g. from the screen reader. */
  toggle(): void {
    this.press(0);
    this.pressedAt = null;
  }

  finish(): void {
    if (this.state.phase === "starting") this.ending = true;
    else if (this.state.phase === "recording") void this.end();
  }
  retry(): void {
    if (this.state.phase === "failed" && this.file) void this.read(this.file);
  }
  /** Also drops a recording that could not be read. The permission dialog can't be called off. */
  cancel(): void {
    if (this.state.phase !== "asking") this.leave();
  }
  /** The app or the screen is not in front any more, or the system took the finger: what was said so far counts, unless
   *  the finger was already away. The permission dialog does that too. */
  hide(): void {
    if (this.state.phase === "starting" || this.state.away) this.leave();
    else this.finish();
  }
  /** Drops everything. */
  leave(): void {
    this.run++;
    this.pressedAt = null;
    const { take, file } = this;
    this.take = null;
    this.file = null;
    if (take) void this.drop(take);
    if (file) this.wire.discard(file);
    this.show({});
  }

  private async begin(): Promise<void> {
    const run = ++this.run;
    this.ending = false;
    this.show({ phase: "starting" });
    try {
      if (!(await this.wire.allowed())) {
        if (run === this.run) await this.ask(run);
        return;
      }
      if (run !== this.run) return;
      const take = await this.wire.record();
      if (run !== this.run) {
        void this.drop(take);
        return;
      }
      this.take = take;
      this.show({ phase: "recording", since: this.wire.now(), away: this.state.away });
      if (this.ending) void this.end();
    } catch {
      if (run === this.run) this.show({ hint: "noMicrophone" });
    }
  }
  /** The dialog takes the finger off the button, so recording starts with the next press. */
  private async ask(run: number): Promise<void> {
    this.pressedAt = null;
    this.show({ phase: "asking" });
    const granted = await this.wire.ask();
    if (run === this.run) this.show({ hint: granted ? "again" : "denied" });
  }

  private async end(): Promise<void> {
    const { take, run } = this;
    if (!take) return;
    this.take = null;
    this.pressedAt = null;
    const isShort = this.wire.now() - this.state.since < MIN_MS;
    this.show({ phase: "reading" });
    let file: string;
    try {
      file = await take.stop();
    } catch {
      if (run === this.run) this.show({ hint: "noMicrophone" });
      return;
    }
    if (run !== this.run || isShort) {
      this.wire.discard(file);
      if (run === this.run) this.show({ hint: "unheard" });
      return;
    }
    this.file = file;
    await this.read(file);
  }
  private async read(file: string): Promise<void> {
    const { run } = this;
    this.show({ phase: "reading" });
    const heard = await this.wire.transcribe(file).catch(() => ({ failed: "" }));
    if (run !== this.run) return;
    if ("failed" in heard) {
      this.show({ phase: "failed", detail: heard.failed });
      return;
    }
    this.file = null;
    this.wire.discard(file);
    const text = heard.text.trim();
    if (!text) {
      this.show({ hint: "unheard" });
      return;
    }
    this.wire.write(text);
    this.show({ hint: heard.cloud ? "cloud" : null });
  }
  private async drop(take: Take): Promise<void> {
    try {
      this.wire.discard(await take.stop());
    } catch {
      // The microphone is off and there is no file.
    }
  }

  /** The start of a phase, with the time it may last. */
  private show(next: Partial<DictationState>): void {
    this.stopTimer();
    this.stopTimer = () => {};
    this.set({ ...IDLE, ...next });
    const { phase, hint } = this.state;
    if (phase === "recording") this.stopTimer = this.wire.later(MAX_MS, () => this.finish());
    else if (hint && hint !== "denied") this.stopTimer = this.wire.later(HINT_MS, () => this.show({}));
  }
  private set(state: DictationState): void {
    this.state = state;
    this.onChange(state);
  }
}

/** Chinese, Japanese and Korean writing with its punctuation, which takes no spaces. */
const UNSPACED = /[\u2e80-\u9fff\uac00-\ud7af\uf900-\ufaff\uff00-\uffef]/;
/** `added` behind what is already in the input. */
export function appended(before: string, added: string): string {
  const last = before.at(-1) ?? " ";
  const first = added[0] ?? " ";
  const isTight = /\s/.test(last) || /[\s.,;:!?)\]}]/.test(first) || UNSPACED.test(last) || UNSPACED.test(first);
  return `${before}${isTight ? "" : " "}${added}`;
}
