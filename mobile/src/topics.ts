import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import native from "../modules/zeno-link/src/ZenoLink";
import { loadTopics } from "./api";
import { useForeground, useMounted } from "./hooks";
import { MAIN, type Topic } from "./logic/chat.ts";
import type { Child } from "./logic/children.ts";
import { t } from "./i18n";

/** The topics as last read, for every screen that names one. In memory only. */
let seen: Topic[] | null = null;
/** Changes when the phone is unpaired; an answer from before is dropped. */
let life = 0;
/** Request-start timestamp of the newest topic list accepted into `seen`. */
let syncedAt = 0;
let inFlight: Promise<boolean> | null = null;
const listeners = new Set<() => void>();
const tell = () => listeners.forEach((l) => l());
const subscribe = (l: () => void) => {
  listeners.add(l);
  return () => {
    listeners.delete(l);
  };
};
export const seenTopics = (): Topic[] | null => seen;
export const useSeenTopics = (): Topic[] | null => useSyncExternalStore(subscribe, seenTopics);
export const forgetTopics = (): void => {
  life++;
  syncedAt = 0;
  inFlight = null;
  seen = null;
  tell();
};
export function syncTopics(next: Topic[], at = Date.now()): void {
  if (at < syncedAt) return;
  syncedAt = at;
  // An unchanged list stays the same object, so nothing is drawn again.
  if (JSON.stringify(next) !== JSON.stringify(seen)) {
    seen = next;
    tell();
  }
}
/** False without an answer. Concurrent callers share one in-flight request. */
export async function readTopics(): Promise<boolean> {
  if (inFlight) return inFlight;
  const now = life;
  const startedAt = Date.now();
  const pending = loadTopics()
    .then((next) => {
      if (!next || now !== life) return false;
      syncTopics(next, startedAt);
      return true;
    })
    .finally(() => {
      if (inFlight === pending) inFlight = null;
    });
  inFlight = pending;
  return pending;
}

export const findChild = (topics: Topic[] | null, is: (c: Child) => boolean): Child | null =>
  topics?.flatMap((x) => x.children).find(is) ?? null;

export interface Topics {
  topics: Topic[] | null;
  failed: boolean;
  reload: () => Promise<boolean>;
}
/** Reads the topics again and again while `active`. */
export function useTopics(active: boolean, everyMs: number): Topics {
  const topics = useSyncExternalStore(subscribe, seenTopics);
  const [failed, setFailed] = useState(false);
  const mounted = useMounted();
  const reload = useCallback(async () => {
    const ok = await readTopics();
    if (mounted.current) setFailed(!ok);
    return ok;
  }, [mounted]);
  useForeground(() => {
    if (active) void reload();
  });
  // Also when what covered the screen was closed.
  useEffect(() => {
    if (!active) return;
    void reload();
    const timer = setInterval(() => void reload(), everyMs);
    const subs = [
      native.addListener("attention", () => void reload()),
      native.addListener("reset", () => void reload()),
    ];
    return () => {
      clearInterval(timer);
      subs.forEach((s) => s.remove());
    };
  }, [active, everyMs, reload]);
  return { topics, failed, reload };
}

/** The child topic a session belongs to, as far as the list tells. */
export function useChildOf(taskId: string | null): Child | null {
  const topics = useSyncExternalStore(subscribe, seenTopics);
  const isKnown = topics !== null;
  useEffect(() => {
    if (!isKnown && taskId) void readTopics();
  }, [isKnown, taskId]);
  return taskId ? findChild(topics, (c) => c.taskId === taskId) : null;
}

/** What a chat is called; empty until it is known. */
export function useTopicTitle(id: string): string {
  const topics = useSyncExternalStore(subscribe, seenTopics);
  const isKnown = topics !== null;
  useEffect(() => {
    if (!isKnown && id && id !== MAIN) void readTopics();
  }, [isKnown, id]);
  if (id === MAIN) return t.chat.title;
  const topic = topics?.find((x) => x.id === id);
  return topic ? topic.title || t.chat.newTopic : "";
}
