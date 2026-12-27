import { tr } from "../../i18n";
import type { Take } from "./dictation";
import { VOICE_MAX_AUDIO_BYTES } from "./voiceApi";

// The Mac's own recognizer can't open webm, nor plain audio/mp4, which Chromium fills with opus.
const MIME_CANDIDATES: ReadonlyArray<{ mime: string; contentType: string }> = [
  { mime: "audio/mp4;codecs=mp4a.40.2", contentType: "audio/mp4" },
  { mime: "audio/ogg;codecs=opus", contentType: "audio/ogg" },
  { mime: "audio/ogg", contentType: "audio/ogg" },
  { mime: "audio/webm;codecs=opus", contentType: "audio/webm" },
  { mime: "audio/webm", contentType: "audio/webm" },
  { mime: "audio/mp4", contentType: "audio/mp4" },
  { mime: "audio/wav", contentType: "audio/wav" },
];
const CONTENT_TYPES = ["audio/webm", "audio/ogg", "audio/wav", "audio/x-wav", "audio/mp4", "audio/m4a"];

const MAX_RECORD_SECONDS = 300;
const SOFT_BYTE_CAP = Math.floor(VOICE_MAX_AUDIO_BYTES * 0.96);

export function pickRecorderFormat(isSupported: (mime: string) => boolean): { mime?: string; contentType: string } {
  return MIME_CANDIDATES.find((c) => isSupported(c.mime)) ?? { contentType: "audio/webm" };
}

function openRecorder(stream: MediaStream, mimeType: string | undefined): MediaRecorder {
  try {
    return new MediaRecorder(stream, { mimeType });
  } catch {
    return new MediaRecorder(stream);
  }
}

async function openMicrophone(): Promise<MediaStream> {
  const tv = tr().ask.voice;
  if (typeof navigator === "undefined" || !navigator.mediaDevices?.getUserMedia || typeof MediaRecorder === "undefined") {
    throw new Error(tv.unsupportedBrowser);
  }
  try {
    return await navigator.mediaDevices.getUserMedia({ audio: true });
  } catch (err) {
    const name = err instanceof DOMException ? err.name : "";
    if (name === "NotAllowedError" || name === "PermissionDeniedError" || name === "SecurityError") throw new Error(tv.permissionDenied);
    if (name === "NotFoundError" || name === "DevicesNotFoundError") throw new Error(tv.noMicrophone);
    throw err;
  }
}

/** Records until `stop`, a limit or `signal`. The microphone is off again after each of them and after every error. */
export async function record(signal: AbortSignal, onSeconds: (seconds: number) => void): Promise<Take> {
  const stream = await openMicrophone();
  const release = () => { for (const track of stream.getTracks()) track.stop(); };
  try {
    signal.throwIfAborted();
    const picked = pickRecorderFormat((mime) => MediaRecorder.isTypeSupported(mime));
    const recorder = openRecorder(stream, picked.mime);
    const stop = () => { if (recorder.state !== "inactive") recorder.stop(); };
    const audio = new Promise<Blob>((resolve, reject) => {
      const chunks: Blob[] = [];
      let bytes = 0;
      const startedAt = Date.now();
      recorder.ondataavailable = ({ data }) => {
        chunks.push(data);
        bytes += data.size;
        const seconds = Math.max(1, Math.floor((Date.now() - startedAt) / 1000));
        onSeconds(seconds);
        if (bytes >= SOFT_BYTE_CAP || seconds >= MAX_RECORD_SECONDS) stop();
      };
      recorder.onerror = () => {
        release();
        reject(new Error(tr().ask.voice.recordFailed));
      };
      recorder.onstop = () => {
        release();
        const recorded = (recorder.mimeType || picked.mime || "").split(";")[0].trim().toLowerCase();
        if (bytes > VOICE_MAX_AUDIO_BYTES) reject(new Error(tr().ask.voice.audioTooLarge));
        else resolve(new Blob(chunks, { type: CONTENT_TYPES.includes(recorded) ? recorded : picked.contentType }));
      };
    });
    // A 1-second timeslice drives the elapsed time without a timer.
    recorder.start(1000);
    signal.addEventListener("abort", () => { stop(); release(); }, { once: true });
    return { stop, audio };
  } catch (err) {
    release();
    throw err;
  }
}
