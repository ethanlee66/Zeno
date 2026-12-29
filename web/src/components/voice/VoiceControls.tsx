import { useCallback, useRef, type ReactNode } from "react";
import { LoaderCircle, Mic, RotateCcw, Square, X } from "lucide-react";
import { useT } from "../../i18n";
import { cn } from "../../utils/cn";
import type { ToastFn } from "../../utils/useTodoActions";
import { Tooltip } from "../ui";
import { appended, type Dictation, type VoiceRecordPhase } from "./dictation";
import { bindDictationKeys, dictationShortcutHint, overlayAbove } from "./dictationShortcut";
import { useVoiceRecorder } from "./useVoiceRecorder";
import { getVoiceState, toggleVoiceAutoSend, useDictationOffered, useVoiceStore } from "./voiceStore";

const formatRecordDuration = (seconds: number) => `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;

interface DictationControlsProps {
  phase: VoiceRecordPhase;
  seconds: number;
  dictation: Dictation;
  /** Offers to send what was heard straight away. */
  withAutoSend?: boolean;
}

/** The microphone button; while it records or transcribes, the progress of that. */
function DictationControls({ phase, seconds, dictation, withAutoSend = false }: DictationControlsProps) {
  const t = useT().ask.voice;
  const voice = useVoiceStore();
  const micUnavailable = voice.status && !voice.status.stt.available
    ? (voice.status.stt.reason || t.sttUnavailable)
    : undefined;

  const starting = phase === "starting";
  const shortcut = dictationShortcutHint();
  let micTip = voice.status ? `${t.micStartTip} · ${t.sttEngine[voice.status.stt.provider]}` : t.micStartTip;
  let micShortcut: string | undefined = shortcut;
  if (starting) {
    micTip = t.micStartingTip;
    micShortcut = "Esc";
  } else if (micUnavailable) {
    micTip = micUnavailable;
    micShortcut = undefined;
  }

  if (phase === "recording") {
    return (
      <div
        role="status"
        aria-live="polite"
        className="inline-flex h-8 shrink-0 items-center gap-1.5 rounded-full border border-rose-200/90 bg-red-tint pl-2.5 pr-1 text-xs text-red"
      >
        <span aria-hidden="true" className="size-2 shrink-0 animate-pulse rounded-full bg-red" />
        <span className="font-medium tabular-nums">{formatRecordDuration(seconds)}</span>
        {withAutoSend && (
          <Tooltip content={voice.autoSend ? t.autoSendOnTip : t.autoSendOffTip}>
            <button
              type="button"
              aria-pressed={voice.autoSend}
              onClick={() => toggleVoiceAutoSend()}
              className={cn(
                "rounded-full px-2 py-0.5 text-2xs font-medium transition focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none",
                voice.autoSend
                  ? "bg-red text-white"
                  : "bg-surface/80 text-ink-2 hover:bg-surface hover:text-ink",
              )}
            >
              {t.autoSend}
            </button>
          </Tooltip>
        )}
        <Tooltip content={t.cancelRecord} shortcut="Esc">
          <button
            type="button"
            onClick={dictation.cancel}
            aria-label={t.cancelRecord}
            className="flex size-6 shrink-0 items-center justify-center rounded-full text-red/80 transition hover:bg-rose-200/60 hover:text-red focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
          >
            <X className="h-3.5 w-3.5" aria-hidden="true" />
          </button>
        </Tooltip>
        <Tooltip content={t.stopRecordTip} shortcut={shortcut}>
          <button
            type="button"
            onClick={dictation.stop}
            aria-label={t.stopRecord}
            className="flex size-6 shrink-0 items-center justify-center rounded-full bg-red text-white transition hover:opacity-90 active:scale-[0.94] focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
          >
            <Square className="h-2.5 w-2.5 fill-current" aria-hidden="true" />
          </button>
        </Tooltip>
      </div>
    );
  }

  if (phase === "transcribing" || phase === "failed") {
    const failed = phase === "failed";
    const dropTip = failed ? t.discardRecording : t.cancelTranscribe;
    return (
      <div
        role="status"
        aria-live="polite"
        className="inline-flex h-8 shrink-0 items-center gap-1.5 rounded-full border border-line bg-inset pl-2.5 pr-1 text-xs text-ink-2"
      >
        {!failed && <LoaderCircle className="h-3.5 w-3.5 shrink-0 animate-spin text-ink-2" aria-hidden="true" />}
        <span className="whitespace-nowrap">{failed ? t.transcribeFailedShort : t.transcribing}</span>
        {failed && (
          <Tooltip content={t.retryTranscribe}>
            <button
              type="button"
              onClick={dictation.retry}
              aria-label={t.retryTranscribe}
              className="flex size-6 shrink-0 items-center justify-center rounded-full text-ink-2 transition hover:bg-hover-2 hover:text-ink focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
            >
              <RotateCcw className="h-3.5 w-3.5" aria-hidden="true" />
            </button>
          </Tooltip>
        )}
        <Tooltip content={dropTip} shortcut="Esc">
          <button
            type="button"
            onClick={dictation.cancel}
            aria-label={dropTip}
            className="flex size-6 shrink-0 items-center justify-center rounded-full text-ink-3 transition hover:bg-hover-2 hover:text-ink focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
          >
            <X className="h-3.5 w-3.5" aria-hidden="true" />
          </button>
        </Tooltip>
      </div>
    );
  }

  return (
    <Tooltip content={micTip} shortcut={micShortcut}>
      <button
        type="button"
        aria-label={starting ? t.micStartingTip : t.micAria}
        aria-busy={starting}
        onClick={starting ? dictation.cancel : () => void dictation.start()}
        className={cn(
          "flex size-8 shrink-0 items-center justify-center rounded-full transition active:scale-[0.94] focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none",
          micUnavailable
            ? "text-ink-3 hover:bg-hover-2"
            : "text-ink-2 hover:bg-hover-2 hover:text-ink",
        )}
      >
        {starting
          ? <LoaderCircle className="h-4 w-4 animate-spin" aria-hidden="true" />
          : <Mic className="h-4 w-4" aria-hidden="true" />}
      </button>
    </Tooltip>
  );
}

/** Dictation for the composer that holds the element with `attach`: its shortcut and the microphone live exactly as long as
 *  that is on screen. */
function useComposerDictation(options: Parameters<typeof useVoiceRecorder>[0]) {
  const { dictation, ...state } = useVoiceRecorder(options);
  const composerRef = useRef<HTMLDivElement | null>(null);
  const attach = useCallback((el: HTMLDivElement | null) => {
    composerRef.current = el;
    if (!el) return;
    const unbind = bindDictationKeys(el, dictation);
    return () => { unbind(); dictation.cancel(); };
  }, [dictation]);
  /** Whether the composer is what the owner is looking at, e.g. not under Ask Zeno's drawer. */
  const isOnTop = () => composerRef.current !== null && !overlayAbove(composerRef.current);
  return { ...state, dictation, attach, isOnTop };
}

/** Takes no room where there is no dictation; a recording under way stays visible whatever the status says by then. */
function DictationSlot({ attach, phase, children }: {
  attach: (el: HTMLDivElement | null) => void;
  phase: VoiceRecordPhase;
  children: ReactNode;
}) {
  const isShown = useDictationOffered() || phase !== "idle";
  return <div ref={attach} className={isShown ? "flex shrink-0 items-center" : "hidden"}>{isShown && children}</div>;
}

export interface AskVoiceComposerBridgeProps {
  input: string;
  attachmentsCount: number;
  streaming: boolean;
  setInput: (next: string) => void;
  onAutoSend: (text: string) => void;
  onFocusInput: () => void;
  onToast: ToastFn;
}

/** Connects dictation to Ask Zeno composer input + optional auto-send. */
export function AskVoiceComposerBridge({
  input, attachmentsCount, streaming, setInput, onAutoSend, onFocusInput, onToast,
}: AskVoiceComposerBridgeProps) {
  const stateRef = useRef({ input, attachmentsCount, streaming, setInput, onAutoSend, onFocusInput });
  stateRef.current = { input, attachmentsCount, streaming, setInput, onAutoSend, onFocusInput };
  const { phase, seconds, dictation, attach } = useComposerDictation({
    onTranscribed: (text, interrupted) => {
      const cur = stateRef.current;
      if (!interrupted && getVoiceState().autoSend && !cur.input.trim() && cur.attachmentsCount === 0 && !cur.streaming) {
        cur.onAutoSend(text);
        return;
      }
      cur.setInput(appended(cur.input, text));
      cur.onFocusInput();
    },
    onToast,
  });
  return (
    <DictationSlot attach={attach} phase={phase}>
      <DictationControls phase={phase} seconds={seconds} dictation={dictation} withAutoSend />
    </DictationSlot>
  );
}

/** Dictation for the message box of a task session. The text only goes in the box: a message there starts work. */
export function SessionDictation({ setText, onFocusInput, onToast }: {
  setText: (next: (prev: string) => string) => void;
  onFocusInput: () => void;
  onToast: ToastFn;
}) {
  const { phase, seconds, dictation, attach, isOnTop } = useComposerDictation({
    onTranscribed: (text) => {
      setText((prev) => appended(prev, text));
      if (isOnTop()) onFocusInput();
    },
    onToast,
  });
  return (
    <DictationSlot attach={attach} phase={phase}>
      <DictationControls phase={phase} seconds={seconds} dictation={dictation} />
    </DictationSlot>
  );
}
