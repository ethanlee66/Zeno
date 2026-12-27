import { getRecordingPermissionsAsync, requestRecordingPermissionsAsync, useAudioRecorder } from "expo-audio";
import { createContext, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { AppState } from "react-native";
import link from "../../modules/zeno-link/src/ZenoLink";
import { Resting } from "../motion";
import { transcribe, useCanTranscribe } from "./computer";
import { Dictation, IDLE, appended, type DictationState } from "./dictation.ts";
import { SPEECH, discard, microphone } from "./microphone";
import { MicButton, Strip } from "./parts";

/** Told whether the owner is dictating into an input below it, so the screen can keep that input. */
export const Dictating = createContext<((isDictating: boolean) => void) | null>(null);

/** Speaking instead of typing. The computer turns the recording into text, which goes behind what is in the input. */
export function useVoice({ text, onText, off, wait }: {
  text: string;
  onText: (text: string) => void;
  /** There is no input. */
  off: boolean;
  /** The text is on its way out: what was said comes in after that. */
  wait: boolean;
}): { button: ReactNode; strip: ReactNode } {
  const canTranscribe = useCanTranscribe();
  const isResting = useContext(Resting);
  const recorder = useAudioRecorder(SPEECH);
  const [state, setState] = useState<DictationState>(IDLE);
  const input = useRef({ text, onText, wait });
  const kept = useRef("");
  useEffect(() => {
    input.current = { text, onText, wait };
    if (wait || !kept.current) return;
    onText(appended(text, kept.current));
    kept.current = "";
  });
  const dictation = useMemo(() => {
    const record = microphone(recorder);
    return new Dictation(
      {
        allowed: async () => (await getRecordingPermissionsAsync()).granted,
        ask: async () => (await requestRecordingPermissionsAsync()).granted,
        record: async () => {
          const take = await record();
          link.haptic("tick");
          return take;
        },
        transcribe,
        discard,
        write: (added) => {
          const now = input.current;
          if (now.wait) kept.current = appended(kept.current, added);
          else now.onText(appended(now.text, added));
        },
        now: Date.now,
        later: (ms, run) => {
          const timer = setTimeout(run, ms);
          return () => clearTimeout(timer);
        },
      },
      setState,
    );
  }, [recorder]);
  useEffect(() => {
    const sub = AppState.addEventListener("change", (s) => {
      if (s !== "active") dictation.hide();
    });
    return () => {
      sub.remove();
      dictation.leave();
    };
  }, [dictation]);
  useEffect(() => {
    if (isResting || off) dictation.hide();
  }, [isResting, off, dictation]);
  const isDictating = state.phase !== "idle";
  const tell = useContext(Dictating);
  // An effect: the text is in the input before the screen hears that it is over.
  useEffect(() => {
    if (!isDictating) return;
    tell?.(true);
    return () => tell?.(false);
  }, [tell, isDictating]);
  return {
    button: (canTranscribe || state.phase !== "idle") && <MicButton dictation={dictation} state={state} disabled={wait} />,
    strip: <Strip dictation={dictation} state={state} />,
  };
}
