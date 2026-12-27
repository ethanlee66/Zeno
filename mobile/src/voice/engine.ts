import { obj } from "../logic/model.ts";

/** Whether the phone offers dictation, from the computer's answer to `/api/voice/status`; `last` stands when there is no
 *  usable answer. Without an engine, in demo mode or with a Zeno that knows no dictation there is no microphone at all. */
export function canTranscribe(reply: { status: number; body: unknown } | null | undefined, last: boolean | null): boolean | null {
  if (reply?.status === 200) return obj(obj(reply.body).stt).available === true;
  return reply?.status === 404 ? false : last;
}
