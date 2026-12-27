import { useEffect, useSyncExternalStore } from "react";
import link from "../../modules/zeno-link/src/ZenoLink";
import { chatWire } from "../api";
import { obj, str } from "../logic/model.ts";
import type { Heard } from "./dictation.ts";
import { canTranscribe } from "./engine.ts";

const TRANSCRIBE_MS = 180_000;

/** Whether the computer can transcribe; null while not known. */
let able: boolean | null = null;
let asking = false;
/** Of the current pairing; an answer for an earlier one does not count. */
let pairing = 0;
const listeners = new Set<() => void>();
function set(next: boolean | null): void {
  able = next;
  for (const listener of listeners) listener();
}
async function check(): Promise<void> {
  if (asking) return;
  asking = true;
  const asked = pairing;
  const reply = await chatWire.get("/api/voice/status");
  asking = false;
  if (asked !== pairing) return;
  set(canTranscribe(reply, able));
}

let wasOnline = false;
/** Once for the app: asks again whenever the connection is back. */
const watch = (() => {
  let watching = false;
  return () => {
    if (watching) return;
    watching = true;
    wasOnline = link.getState().connection === "online";
    link.addListener("state", ({ connection }) => {
      const online = connection === "online";
      if (connection === "off" || connection === "revoked") {
        pairing++;
        set(null);
      } else if (online && !wasOnline) void check();
      wasOnline = online;
    });
  };
})();

const subscribe = (listener: () => void): (() => void) => {
  listeners.add(listener);
  return () => listeners.delete(listener);
};
export function useCanTranscribe(): boolean {
  const value = useSyncExternalStore(subscribe, () => able);
  useEffect(() => {
    watch();
    if (able !== true) void check();
  }, []);
  return value === true && link.getState().scopes.includes("operate");
}

export async function transcribe(file: string): Promise<Heard> {
  let status = 0;
  let body = obj(null);
  try {
    const res = await link.upload("/api/voice/transcribe?mime=audio/mp4", file, TRANSCRIBE_MS);
    status = res.status;
    body = obj(JSON.parse(res.body));
  } catch {
    // No answer, or not one of Zeno's.
  }
  if (status !== 200 || body.ok !== true) {
    void check();
    return { failed: str(body.error) };
  }
  return { text: str(body.text), cloud: body.cloud_fallback === true };
}
