import { useRef, useState } from "react";
import { tr } from "../../i18n";
import { errMsg } from "../../utils/common";
import type { ToastOptions } from "../../utils/toast";
import type { ToastFn } from "../../utils/useTodoActions";
import { createDictation, IDLE, type Dictation, type DictationNotice } from "./dictation";
import { record } from "./microphone";
import { transcribeVoiceAudio } from "./voiceApi";
import { ensureVoiceStatus, getVoiceState } from "./voiceStore";

const NOTICE_TONES: Record<DictationNotice, ToastOptions["tone"]> = {
  recordFailed: "error", transcribeFailed: "error", emptyAudio: "warning", emptyTranscript: "warning", cloudFallback: undefined,
};

async function check(): Promise<void> {
  // Ask again after a "no": the language data or the CLI may have arrived since.
  const status = await ensureVoiceStatus(!getVoiceState().status?.stt.available);
  if (status && !status.stt.available) throw new Error(status.stt.reason || tr().ask.voice.sttUnavailable);
}

async function transcribe(audio: Blob, signal: AbortSignal) {
  const res = await transcribeVoiceAudio(audio, audio.type, signal);
  const cloud = Boolean(res.cloud_fallback);
  // The other engine has taken over since the status was read, e.g. because the language data has arrived.
  if (!cloud && res.provider !== getVoiceState().status?.stt.provider) void ensureVoiceStatus(true);
  return { text: res.text ?? "", cloud };
}

/** The one that had the microphone last. */
let latest: Dictation | null = null;
/** Ask Zeno can open over a task session: the recording there ends, and its text still goes in the box there. */
function takeOver(next: Dictation): void {
  if (latest !== next) latest?.interrupt();
  latest = next;
}

/** Ends a recording under way; its text still goes in its message box, and is not sent. */
export const interruptRecording = (): void => latest?.interrupt();

/** Connects the dictation to this browser's microphone, the server and the toasts. */
export function useVoiceRecorder({ onTranscribed, onToast }: {
  onTranscribed: (text: string, interrupted: boolean) => void;
  onToast: ToastFn;
}) {
  const callbacksRef = useRef({ onTranscribed, onToast });
  callbacksRef.current = { onTranscribed, onToast };
  const [state, setState] = useState(IDLE);
  const [dictation] = useState(() => {
    const created: Dictation = createDictation({
      check: () => { takeOver(created); return check(); },
      record, transcribe,
      write: (text, interrupted) => callbacksRef.current.onTranscribed(text, interrupted),
      tell: (notice, error) => callbacksRef.current.onToast(errMsg(error, tr().ask.voice[notice]), { tone: NOTICE_TONES[notice] }),
    }, setState);
    return created;
  });
  return { ...state, dictation };
}
