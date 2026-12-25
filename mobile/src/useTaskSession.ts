import { useCallback, useEffect, useRef, useState } from "react";
import { AppState } from "react-native";
import native from "../modules/zeno-link/src/ZenoLink";
import { talkWire } from "./api";
import type { Card } from "./logic/model.ts";
import { newerCard } from "./logic/session.ts";
import { Talk, type SeenTalk, type TalkState, type Unanswered } from "./logic/talk.ts";
import type { Desk, Route } from "./nav";

/** What was typed and not sent yet, by task. Kept while the app runs. */
const drafts = new Map<string, string>();
/** Tasks as they were when last open. In memory only. */
const seen = new Map<string, SeenTalk>();
export const forgetTasks = (): void => seen.clear();
const unanswered = new Map<string, Unanswered>();
function unansweredOf(id: string): Unanswered {
  const known = unanswered.get(id) ?? { last: null };
  unanswered.set(id, known);
  return known;
}

/** The app is in front and the computer can be reached. */
function useReachable(): boolean {
  const [front, setFront] = useState(AppState.currentState === "active");
  const [online, setOnline] = useState(() => native.getState().connection === "online");
  useEffect(() => {
    const subs = [
      AppState.addEventListener("change", (s) => setFront(s === "active")),
      native.addListener("state", (s) => setOnline(s.connection === "online")),
    ];
    setOnline(native.getState().connection === "online");
    return () => subs.forEach((s) => s.remove());
  }, []);
  return front && online;
}

export interface TaskSession {
  state: TalkState;
  /** The newest version of the card. */
  card: Card;
  running: boolean;
  text: string;
  setText: (text: string) => void;
  /** Sends what is in the input. */
  submit: () => void;
  send: (text: string) => void;
  stop: () => void;
  refresh: () => void;
  removeQueued: (id: string, edit: boolean) => void;
  resumeQueue: () => void;
}

export function useTaskSession(
  route: Extract<Route, { kind: "card" }>,
  listed: Card,
  desk: Desk,
  active: boolean,
): TaskSession {
  const { id } = listed;
  const { inbox, nav } = desk;
  const { reload } = inbox;
  const [text, setShownText] = useState(() => drafts.get(id) ?? "");
  const setText = useCallback(
    (next: string) => {
      if (next) drafts.set(id, next);
      else drafts.delete(id);
      setShownText(next);
    },
    [id],
  );
  const latest = useRef({ apply: inbox.apply, nav, route });
  useEffect(() => {
    latest.current = { apply: inbox.apply, nav, route };
  });

  const talk = useRef<Talk | null>(null);
  const [state, setState] = useState<TalkState | null>(null);
  const make = () =>
    new Talk(
      listed,
      talkWire,
      {
        show: setState,
        taken: (sent) => {
          if ((drafts.get(id) ?? "").trim() === sent) setText("");
        },
        give: (back) => {
          const typed = drafts.get(id) ?? "";
          if (typed.trim() !== back) setText([back, typed].filter(Boolean).join("\n"));
        },
        card: (card) => {
          const now = latest.current;
          now.apply({ outcome: "started", card });
          if (card.id !== id) now.nav.replace(now.route, { kind: "card", id: card.id });
        },
      },
      unansweredOf(id),
      seen.get(id),
    );
  talk.current ??= make();
  const reachable = useReachable();
  const watching = active && reachable;
  useEffect(() => {
    const current = (talk.current ??= make());
    return () => {
      const last = current.seen();
      if (last) seen.set(id, last);
      current.close();
      talk.current = null;
    };
    // A screen shows one task for as long as it lives.
  }, [id]);
  useEffect(() => talk.current?.watch(watching), [watching]);
  useEffect(() => {
    if (!active) return;
    native.setVisible(id);
    return () => native.setVisible(null);
  }, [active, id]);

  // The list heard of a change first, e.g. because the task ended or was continued on the computer.
  const version = [listed.updatedAt, listed.status, listed.running].join("|");
  const read = useRef(version);
  useEffect(() => {
    if (read.current === version) return;
    read.current = version;
    talk.current?.refresh();
  }, [version]);

  const now = state ?? talk.current.state;
  const phase = now.reading?.phase;
  const heard = phase !== undefined && phase !== "unreadable";
  const running = heard ? phase === "running" : listed.running || listed.status === "executing";
  // And here the list learns what the session told first.
  const known = useRef(listed.running);
  useEffect(() => {
    if (known.current !== running) void reload();
    known.current = running;
  }, [running, reload]);

  const send = useCallback((message: string) => {
    native.haptic("tick");
    void talk.current?.send(message);
  }, []);
  return {
    state: now,
    card: newerCard(listed, now.reading?.card),
    running,
    text,
    setText,
    submit: useCallback(() => {
      const typed = drafts.get(id) ?? "";
      // One message at a time; the text waits in the input.
      if (!typed.trim() || talk.current?.state.outgoing !== null) return;
      setText("");
      send(typed);
    }, [id, send, setText]),
    send,
    stop: useCallback(() => void talk.current?.stop(), []),
    refresh: useCallback(() => talk.current?.refresh(), []),
    removeQueued: useCallback((item, edit) => void talk.current?.removeQueued(item, edit), []),
    resumeQueue: useCallback(() => void talk.current?.resumeQueue(), []),
  };
}
