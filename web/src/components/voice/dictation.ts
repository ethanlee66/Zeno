/** `starting`: the microphone is not on yet. `failed`: the recording is kept for another try. */
export type VoiceRecordPhase = "idle" | "starting" | "recording" | "transcribing" | "failed";
export interface DictationState { phase: VoiceRecordPhase; seconds: number }

/** What the owner gets told; the names of its texts in `ask.voice`. */
export type DictationNotice = "recordFailed" | "emptyAudio" | "transcribeFailed" | "emptyTranscript" | "cloudFallback";

/** A recording under way. */
export interface Take {
  stop: () => void;
  /** Resolves when the recording ends, which it also does by itself at a limit. */
  audio: Promise<Blob>;
}

export interface DictationWire {
  /** Throws the reason why dictation is not possible now. */
  check: () => Promise<void>;
  /** Turns the microphone off when `signal` aborts, however far it has got. */
  record: (signal: AbortSignal, onSeconds: (seconds: number) => void) => Promise<Take>;
  transcribe: (audio: Blob, signal: AbortSignal) => Promise<{ text: string; cloud: boolean }>;
  /** `interrupted`: something else ended the recording, so the owner may not have been done. */
  write: (text: string, interrupted: boolean) => void;
  tell: (notice: DictationNotice, error?: unknown) => void;
}

export const IDLE: DictationState = { phase: "idle", seconds: 0 };

/** From the first press to the text in the input. */
export function createDictation(wire: DictationWire, onChange: (state: DictationState) => void) {
  let state = IDLE;
  /** One per recording; aborted when it stops mattering, and whatever still arrives for it is dropped. */
  let run = new AbortController();
  let take: Take | null = null;
  let audio: Blob | null = null;
  let stopEarly = false;
  let interrupted = false;

  function show(phase: VoiceRecordPhase, seconds = 0) {
    state = { phase, seconds };
    onChange(state);
  }

  /** Also drops a recording that could not be transcribed. */
  function cancel() {
    if (state.phase === "idle") return;
    run.abort();
    take = audio = null;
    show("idle");
  }

  async function start() {
    if (state.phase !== "idle") return;
    run = new AbortController();
    const { signal } = run;
    stopEarly = interrupted = false;
    show("starting");
    let sound: Blob;
    try {
      await wire.check();
      if (signal.aborted) return;
      const opened = await wire.record(signal, (seconds) => {
        if (!signal.aborted && state.phase === "recording") show("recording", seconds);
      });
      if (signal.aborted) return;
      take = opened;
      if (stopEarly) opened.stop();
      else show("recording");
      sound = await opened.audio;
      if (signal.aborted) return;
    } catch (err) {
      if (signal.aborted) return;
      cancel();
      wire.tell("recordFailed", err);
      return;
    }
    take = null;
    if (sound.size > 0) {
      await transcribe(sound);
    } else {
      show("idle");
      wire.tell("emptyAudio");
    }
  }

  function stop() {
    if (state.phase === "starting") stopEarly = true;
    else if (state.phase === "recording") take?.stop();
  }

  /** A stop that the owner did not ask for. */
  function interrupt() {
    if (state.phase !== "starting" && state.phase !== "recording") return;
    interrupted = true;
    stop();
  }

  async function transcribe(sound: Blob) {
    const { signal } = run;
    audio = sound;
    show("transcribing");
    let heard: { text: string; cloud: boolean };
    try {
      heard = await wire.transcribe(sound, signal);
    } catch (err) {
      if (signal.aborted) return;
      show("failed");
      wire.tell("transcribeFailed", err);
      return;
    }
    if (signal.aborted) return;
    audio = null;
    show("idle");
    if (heard.cloud) wire.tell("cloudFallback");
    const text = heard.text.trim();
    if (text) wire.write(text, interrupted);
    else wire.tell("emptyTranscript");
  }

  function retry() {
    if (state.phase === "failed" && audio) void transcribe(audio);
  }

  return { phase: () => state.phase, start, stop, interrupt, cancel, retry };
}

export type Dictation = ReturnType<typeof createDictation>;

/** Chinese, Japanese and Korean writing with its punctuation, which takes no spaces. */
const UNSPACED = /[\u2e80-\u9fff\uac00-\ud7af\uf900-\ufaff\uff00-\uffef]/;
/** `added` behind what is already in the input. */
export function appended(before: string, added: string): string {
  const last = before.at(-1) ?? " ";
  const first = added[0] ?? " ";
  const isTight = /\s/.test(last) || /[\s.,;:!?)\]}]/.test(first) || UNSPACED.test(last) || UNSPACED.test(first);
  return `${before}${isTight ? "" : " "}${added}`;
}
