import { useCallback, useEffect, useMemo, useRef, useState, type RefObject } from "react";
import { AppState } from "react-native";
import link from "../modules/zeno-link/src/ZenoLink";
import { loadSession, loadSnapshot } from "./api";
import { authenticate, type AuthResult } from "./auth";
import { t } from "./i18n";
import { listKey, putCard, putGroup, type Card, type Snapshot } from "./logic/model.ts";
import { Reloader } from "./logic/reloader.ts";
import { sessionView, type SessionView, type Verdict } from "./logic/results.ts";
import { mustLock } from "./logic/time.ts";
import { animateLayout } from "./motion";

/** The current time, refreshed while the component is mounted. */
export function useNow(everyMs: number): number {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), everyMs);
    return () => clearInterval(timer);
  }, [everyMs]);
  return now;
}

export function useMounted(): RefObject<boolean> {
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  return mounted;
}

/** Runs when the app returns to the foreground. */
export function useForeground(run: () => void): void {
  const latest = useRef(run);
  useEffect(() => {
    latest.current = run;
  });
  useEffect(() => {
    const sub = AppState.addEventListener("change", (s) => {
      if (s === "active") latest.current();
    });
    return () => sub.remove();
  }, []);
}

export interface Lock {
  open: boolean;
  covered: boolean;
  problem: AuthResult | null;
  unlock: () => void;
}
/** Locks at start and after a minute in the background. `covered`: hide the content while the app is not in front. */
export function useLock(): Lock {
  const [open, setOpen] = useState(false);
  const [covered, setCovered] = useState(false);
  const [problem, setProblem] = useState<AuthResult | null>(null);
  const isOpen = useRef(false);
  const prompting = useRef(false);
  const hiddenByPrompt = useRef(false);
  const hiddenAt = useRef<number | null>(null);
  const mounted = useMounted();
  const set = useCallback((value: boolean) => {
    isOpen.current = value;
    setOpen(value);
  }, []);
  const unlock = useCallback(async () => {
    if (prompting.current || isOpen.current) return;
    prompting.current = true;
    setProblem(null);
    const result = await authenticate(t.lock.prompt);
    prompting.current = false;
    if (!mounted.current) return;
    if (result !== "ok") {
      setProblem(result);
      return;
    }
    hiddenAt.current = AppState.currentState === "active" ? null : Date.now();
    set(true);
  }, [mounted, set]);
  useEffect(() => {
    void unlock();
    const sub = AppState.addEventListener("change", (state) => {
      if (state !== "active") {
        hiddenAt.current ??= Date.now();
        if (prompting.current) hiddenByPrompt.current = true;
        setCovered(true);
        return;
      }
      const since = hiddenAt.current;
      const own = hiddenByPrompt.current;
      hiddenAt.current = null;
      hiddenByPrompt.current = false;
      if (isOpen.current && since !== null && mustLock(since, Date.now())) set(false);
      setCovered(false);
      // Closing our own prompt also counts as coming back; asking again then would never let the owner cancel.
      if (!isOpen.current && !own) void unlock();
    });
    return () => sub.remove();
  }, [unlock, set]);
  return { open, covered, problem, unlock: () => void unlock() };
}

export interface Inbox {
  data: Snapshot | null;
  failed: boolean;
  reload: () => Promise<boolean>;
  apply: (v: Verdict) => void;
}
const POLL_MS = 20_000;
/** What the computer has for the owner. Follows its events; `poll` adds a slow check while the list is on screen. */
export function useInbox(online: boolean, poll: boolean): Inbox {
  const [data, setData] = useState<Snapshot | null>(null);
  const [failed, setFailed] = useState(false);
  const reloader = useRef<Reloader<Snapshot> | null>(null);
  const latest = useRef<Snapshot | null>(null);
  const show = useCallback((s: Snapshot) => {
    latest.current = s;
    setData(s);
  }, []);
  useEffect(() => {
    const r = new Reloader(
      () => loadSnapshot(latest.current ?? { workspaces: [], accent: null }),
      (s) => {
        setFailed(!s);
        if (s) show(s);
      },
    );
    reloader.current = r;
    void r.reload();
    const subs = [
      link.addListener("attention", () => void r.reload()),
      link.addListener("reset", () => void r.reload()),
    ];
    return () => {
      r.close();
      subs.forEach((s) => s.remove());
    };
  }, [show]);
  const reload = useCallback(() => reloader.current?.reload() ?? Promise.resolve(false), []);
  useForeground(reload);
  const wasOnline = useRef(online);
  useEffect(() => {
    if (online && !wasOnline.current) void reload();
    wasOnline.current = online;
  }, [online, reload]);
  useEffect(() => {
    if (!online || !poll) return;
    const timer = setInterval(() => {
      if (AppState.currentState === "active") void reload();
    }, POLL_MS);
    return () => clearInterval(timer);
  }, [online, poll, reload]);
  /** Shows the item as the decision's answer has it, then loads everything again. */
  const apply = useCallback(
    (v: Verdict) => {
      const s = latest.current;
      if (s && (v.card || v.group)) {
        reloader.current?.invalidate();
        const withCard = v.card ? putCard(s, v.card) : s;
        show(v.group ? putGroup(withCard, v.group) : withCard);
      }
      void reload();
    },
    [reload, show],
  );
  return useMemo(() => ({ data, failed, reload, apply }), [data, failed, reload, apply]);
}

/** The list as it should look now. While something covers it nothing moves; the changes play once it is back in view. */
export function useSettled(data: Snapshot | null, covered: boolean): Snapshot | null {
  const [shown, setShown] = useState(data);
  const was = useRef({ covered, data: shown });
  useEffect(() => {
    if (covered) {
      was.current.covered = true;
      return;
    }
    const show = () => {
      const old = was.current.data;
      const now = Date.now();
      if (old && data && listKey(old, now) !== listKey(data, now)) animateLayout(320);
      was.current = { covered: false, data };
      setShown(data);
    };
    if (!was.current.covered) {
      show();
      return;
    }
    // After the screen above has slid away.
    const timer = setTimeout(show, 260);
    return () => clearTimeout(timer);
  }, [data, covered]);
  return shown;
}

/** The session of a started card, read again whenever the list was loaded again, until it ended. */
export function useSession(card: Card | null, stamp: number): SessionView | null {
  const [view, setView] = useState<SessionView | null>(null);
  const ended = useRef<string | null>(null);
  const id = card?.id;
  const domain = card?.domain;
  const started = card?.status === "executed" && card.started;
  const updatedAt = card?.updatedAt ?? "";
  useEffect(() => {
    if (!card || !started || ended.current === updatedAt) return;
    let current = true;
    void loadSession(card).then((reply) => {
      if (!current) return;
      const next = sessionView(reply);
      if (next.phase !== "running" && next.phase !== "unreadable") ended.current = updatedAt;
      setView((before) => (next.phase === "unreadable" && before ? before : next));
    });
    return () => {
      current = false;
    };
    // `card` is a new object on every load; its identity and version are what matter.
  }, [id, domain, started, updatedAt, stamp]);
  return started ? view : null;
}
