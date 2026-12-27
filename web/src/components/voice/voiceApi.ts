import { ApiError, apiErrorText } from "../../api";
import { tr } from "../../i18n";

export const VOICE_MAX_AUDIO_BYTES = 12 * 1024 * 1024;

export type SttProvider = "apple" | "gemini-api";

export interface VoiceStatusResponse {
  ok: boolean;
  demo?: boolean;
  max_audio_bytes: number;
  /** Dictation. */
  stt: { available: boolean; provider: SttProvider; reason_code?: string; reason?: string };
}

export interface VoiceTranscribeResponse {
  ok: boolean;
  text: string;
  provider: SttProvider;
  cloud_fallback?: true;
}

export async function fetchVoiceStatus(signal?: AbortSignal): Promise<VoiceStatusResponse> {
  const res = await fetch("/api/voice/status", {
    headers: { Accept: "application/json" },
    signal,
  });
  const data = await res.json().catch(() => null);
  if (!res.ok || !data || typeof data !== "object") {
    throw new ApiError(apiErrorText(data, tr().errors.http(res.status)), res.status, data);
  }
  return data as VoiceStatusResponse;
}

export async function transcribeVoiceAudio(
  audio: Blob,
  mimeType: string,
  signal?: AbortSignal,
): Promise<VoiceTranscribeResponse> {
  const baseMime = mimeType.split(";")[0]?.trim() || "audio/webm";
  const qs = new URLSearchParams({ mime: baseMime });
  const res = await fetch(`/api/voice/transcribe?${qs.toString()}`, {
    method: "POST",
    headers: { "Content-Type": "application/octet-stream" },
    body: audio,
    signal,
  });
  const data = await res.json().catch(() => null);
  if (!res.ok || !data || typeof data !== "object" || data.ok !== true) {
    throw new ApiError(apiErrorText(data, tr().errors.http(res.status)), res.status, data);
  }
  return data as VoiceTranscribeResponse;
}
