import { useCallback, useEffect, useRef, useState } from "react";
import native from "../modules/zeno-link/src/ZenoLink";
import { loadChild, markChildSeen } from "./api";
import { useReachable } from "./hooks";
import { isUnderway, type ChildPage } from "./logic/children.ts";
import { Reloader } from "./logic/reloader.ts";
import { findChild, readTopics, seenTopics } from "./topics";

const LIVE_MS = 4000;
const IDLE_MS = 15_000;

/** Child topics as they were when last open. In memory only. */
const seen = new Map<string, ChildPage>();
export const forgetChildren = (): void => seen.clear();
function lastSeen(id: string): ChildPage | null {
  const known = seen.get(id);
  if (known) return known;
  const child = findChild(seenTopics(), (c) => c.id === id);
  return child && { child, dispatches: [] };
}

export interface ChildView {
  /** From the last time it was open, or from the list, until the computer has answered. */
  page: ChildPage | null;
  /** The computer has answered, so `page` is complete. */
  loaded: boolean;
  /** It does not exist any more. */
  missing: boolean;
  failed: boolean;
  reload: () => Promise<boolean>;
}

/** One child topic, read again and again while it is on screen. What is on screen counts as looked at. */
export function useChild(id: string, active: boolean, canSend: boolean): ChildView {
  const [page, setPage] = useState(() => lastSeen(id));
  const [loaded, setLoaded] = useState(false);
  const [missing, setMissing] = useState(false);
  const [failed, setFailed] = useState(false);
  const watching = useReachable() && active;
  const reloader = useRef<Reloader<ChildPage | "missing"> | null>(null);
  useEffect(() => {
    const r = new Reloader<ChildPage | "missing">(
      async () => {
        const next = await loadChild(id);
        return next === undefined ? "missing" : next;
      },
      (next) => {
        setFailed(!next);
        setMissing((was) => (next ? next === "missing" : was));
        if (!next || next === "missing") return;
        setLoaded(true);
        seen.set(id, next);
        setPage((last) => (JSON.stringify(last) === JSON.stringify(next) ? last : next));
      },
    );
    reloader.current = r;
    return () => r.close();
  }, [id]);
  const reload = useCallback(() => reloader.current?.reload() ?? Promise.resolve(false), []);
  const isLive = page !== null && isUnderway(page.child.state);
  useEffect(() => {
    if (!watching) return;
    void reload();
    const timer = setInterval(() => void reload(), isLive ? LIVE_MS : IDLE_MS);
    const sub = native.addListener("attention", () => void reload());
    return () => {
      clearInterval(timer);
      sub.remove();
    };
  }, [watching, isLive, reload]);

  const isUnseen = page?.child.unseen === true;
  const version = page?.child.updatedAt ?? "";
  useEffect(() => {
    if (!watching || !canSend || !isUnseen) return;
    void markChildSeen(id).then((ok) => {
      if (ok) void Promise.all([reload(), readTopics()]);
    });
  }, [watching, canSend, isUnseen, version, id, reload]);
  return { page, loaded, missing, failed, reload };
}
