import type { AudioRecorder, RecordingOptions } from "expo-audio";
import { Directory, File, Paths } from "expo-file-system";
import type { Take } from "./dictation.ts";

/** Speech: small, and every computer reads it. */
export const SPEECH: RecordingOptions = {
  extension: ".m4a",
  sampleRate: 44_100,
  numberOfChannels: 1,
  bitRate: 64_000,
  android: { outputFormat: "mpeg4", audioEncoder: "aac" },
  ios: { audioQuality: 64, linearPCMBitDepth: 16, linearPCMIsBigEndian: false, linearPCMIsFloat: false },
  web: {},
};

function remove(what: File | Directory): void {
  try {
    if (what.exists) what.delete();
  } catch {
    // In the cache: Android clears it in the end.
  }
}
export const discard = (file: string): void => remove(new File(file));

let isSwept = false;
/** Recordings of a run that was closed before it could delete them. */
function sweep(): void {
  if (!isSwept) remove(new Directory(Paths.cache, "Audio"));
  isSwept = true;
}

/** Starts one recording at a time: the next waits until the last has let go of the recorder. */
export function microphone(recorder: AudioRecorder): () => Promise<Take> {
  let free: Promise<void> = Promise.resolve();
  return async () => {
    const before = free;
    let letGo = () => {};
    free = new Promise((done) => {
      letGo = done;
    });
    await before;
    const stop = async () => {
      try {
        await recorder.stop();
      } finally {
        letGo();
      }
    };
    let file: string | null = null;
    try {
      sweep();
      await recorder.prepareToRecordAsync();
      file = recorder.uri;
      recorder.record();
      if (!file || !recorder.isRecording) throw new Error("not recording");
    } catch (e) {
      await stop().catch(() => {});
      if (file) discard(file);
      throw e;
    }
    const made = file;
    return {
      stop: async () => {
        try {
          await stop();
        } catch (e) {
          // The screen has closed and released the recorder, which turns it off as well.
          discard(made);
          throw e;
        }
        return made;
      },
    };
  };
}
