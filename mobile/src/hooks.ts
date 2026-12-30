import { useCallback, useEffect, useMemo, useRef, useState, type RefObject } from "react";
import { AppState } from "react-native";
import link from "../modules/zeno-link/src/ZenoLink";
import { expireMeta, loadCard, loadSnapshot } from "./api";
import { authenticate, type AuthResult } from "./auth";
import { t } from "./i18n";
import { withReply } from "./logic/htmlView.ts";
import { findCard, putCard, type Card, type Snapshot } from "./logic/model.ts";
import { Reloader } from "./logic/reloader.ts";
import type { Verdict } from "./logic/results.ts";
import { mustLock, parseLockAfter } from "./logic/time.ts";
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

/** The app is in front and the computer can be reached. */
export function useReachable(): boolean {
  const [front, setFront] = useState(AppState.currentState === "active");
  const [online, setOnline] = useState(() => link.getState().connection === "online");
  useEffect(() => {
    const subs = [
      AppState.addEventListener("change", (s) => setFront(s === "active")),
      link.addListener("state", (s) => setOnline(s.connection === "online")),
    ];
    setOnline(link.getState().connection === "online");
    return () => subs.forEach((s) => s.remove());
  }, []);
  return front && online;
}

/** Puts answers picked on a shown page into the input. `read`: what is in it now. */
export function useReplyPick(read: () => string, write: (text: string) => void): (reply: string) => void {
  const before = useRef("");
  return useCallback(
    (reply: string) => {
      write(withReply(read(), reply, before.current));
      before.current = reply;
    },
    [read, write],
  );
}

export interface Lock {
  open: boolean;
  covered: boolean;
  problem: AuthResult | null;
  unlock: () => void;
}
/** The time away counts on after Android has closed the app, so opening it again soon does not ask. */
function isDue(hiddenAt: number | null): boolean {
  return mustLock(parseLockAfter(link.getLockAfter()), hiddenAt, Date.now());
}
/** Locks when the app was away longer than the owner chose. `covered`: hide the content while the app is not in front. */
export function useLock(): Lock {
  const [open, setOpen] = useState(() => !isDue(link.getHiddenAt()));
  const [covered, setCovered] = useState(false);
  const [problem, setProblem] = useState<AuthResult | null>(null);
  const isOpen = useRef(open);
  const prompting = useRef(false);
  const hiddenByPrompt = useRef(false);
  const hiddenAt = useRef<number | null>(null);
  const mounted = useMounted();
  const set = useCallback((value: boolean) => {
    isOpen.current = value;
    if (!value) link.rememberHiddenAt(null);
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
        if (isOpen.current) link.rememberHiddenAt(hiddenAt.current);
        if (prompting.current) hiddenByPrompt.current = true;
        setCovered(true);
        return;
      }
      const since = hiddenAt.current;
      const own = hiddenByPrompt.current;
      hiddenAt.current = null;
      hiddenByPrompt.current = false;
      if (isOpen.current && since !== null && isDue(since)) set(false);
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
      () => loadSnapshot(latest.current ?? { workspaces: [], logo: null }),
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
  useForeground(() => {
    expireMeta();
    void reload();
  });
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
      if (s && v.card) {
        reloader.current?.invalidate();
        show(putCard(s, v.card));
      }
      void reload();
    },
    [reload, show],
  );
  return useMemo(() => ({ data, failed, reload, apply }), [data, failed, reload, apply]);
}

/** The list as it should look now. While something covers it nothing moves; the changes play once it is back in view. */
export function useSettled<T>(data: T | null, covered: boolean, keyOf: (data: T, now: number) => string): T | null {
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
      if (old && data && keyOf(old, now) !== keyOf(data, now)) animateLayout(320);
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
  }, [data, covered, keyOf]);
  return shown;
}

/** A session by its id: from the list, or asked for when the list does not hold it (yet). `undefined`: it does not exist,
 *  `null`: not known. `stamp`: asks again when it changes. */
export function useCard(id: string | null, { data }: Inbox, stamp = ""): { card: Card | null | undefined; failed: boolean } {
  const listed = id && data ? findCard(data, id) : null;
  const [found, setFound] = useState<{ id: string; card: Card | null | undefined } | null>(null);
  const isListed = listed !== null;
  const isLoaded = data !== null;
  useEffect(() => {
    if (!id || isListed || !isLoaded) return;
    let current = true;
    void loadCard(id).then((card) => {
      if (current) setFound((last) => (card === null && last?.id === id && last.card ? last : { id, card }));
    });
    return () => {
      current = false;
    };
  }, [id, isListed, isLoaded, stamp]);
  if (listed) return { card: listed, failed: false };
  const own = found?.id === id ? found : null;
  return { card: own ? own.card : null, failed: own?.card === null };
}
