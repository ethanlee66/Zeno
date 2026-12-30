import { useRef, useState } from "react";
import { connectEngine, fetchEngineConnections } from "../api";
import { tr } from "../i18n";
import type { BrainProviderId, EngineConnection } from "../types";
import { errMsg } from "../utils/common";
import { usePolling } from "../utils/usePolling";

/** Engines Zeno can download and sign in to by itself. */
export const CONNECTABLE_ENGINES = ["claude", "codex", "agy"] as const satisfies readonly BrainProviderId[];
export type ConnectableEngine = (typeof CONNECTABLE_ENGINES)[number];
export const isConnectable = (id: string): id is ConnectableEngine => (CONNECTABLE_ENGINES as readonly string[]).includes(id);

/** What the owner can do next with an engine. A CLI that cannot say whether it is signed in counts as ready, unless its last sign-in failed. */
export type ConnectStep = "download" | "sign_in" | "busy" | "ready";
export function connectStep(c: EngineConnection): ConnectStep {
  if (c.running) return "busy";
  if (!c.installed) return "download";
  return c.signed_in === false || (c.signed_in === null && c.failed) ? "sign_in" : "ready";
}

/** Engines whose job ended well between two answers. */
export const justReady = (before: EngineConnection[], now: EngineConnection[]): ConnectableEngine[] =>
  now.filter((c) => connectStep(c) === "ready" && before.some((b) => b.id === c.id && b.running)).map((c) => c.id);

/** Asks again while a job runs, else when the owner comes back to the window. */
export function useEngineConnections(active: boolean, onReady: (id: ConnectableEngine) => void) {
  const [list, setList] = useState<EngineConnection[]>([]);
  const [error, setError] = useState("");
  const last = useRef(list);

  const show = (now: EngineConnection[]) => {
    const ready = justReady(last.current, now);
    last.current = now;
    setList(now);
    ready.forEach(onReady);
  };
  usePolling(async (signal) => {
    try {
      const res = await fetchEngineConnections(signal);
      if (!signal.aborted) show(res.engines);
    } catch (err) {
      if (!signal.aborted && last.current.length === 0) setError(errMsg(err, tr().onboarding.welcome.enginesFailed));
    }
  }, !active ? null : list.some((c) => c.running) ? 2000 : "focus");

  const act = async (id: ConnectableEngine, cancel = false) => {
    setError("");
    try {
      const { engine } = await connectEngine(id, cancel);
      show(last.current.map((c) => (c.id === id ? engine : c)));
    } catch (err) { setError(errMsg(err, tr().onboarding.connect.startFailed)); }
  };
  return { list, error, act };
}
