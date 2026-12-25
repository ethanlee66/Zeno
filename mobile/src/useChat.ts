import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import native from "../modules/zeno-link/src/ZenoLink";
import { chatWire, trayWire } from "./api";
import { useForeground } from "./hooks";
import { Chatter, type ChatState } from "./logic/chatter.ts";
import { Tray, type Attachment, type TrayState } from "./logic/files.ts";

/** A reply started on the computer shows up here within this time. */
const CHECK_MS = 5000;

/** What was typed and not sent yet, by chat. Kept while the app runs. */
const unsent = new Map<string, string>();
/** The files of the next message, by chat. A picker can take so long that the app locks, which closes the screen. */
const trays = new Map<string, Tray>();
function trayOf(id: string): Tray {
  const tray = trays.get(id) ?? new Tray(id, trayWire);
  trays.set(id, tray);
  return tray;
}

export interface Chat {
  state: ChatState;
  text: string;
  setText: (text: string) => void;
  tray: Tray;
  files: TrayState;
  /** Sends what is in the input. */
  submit: () => void;
  send: (text: string, files?: Attachment[]) => void;
  stop: () => void;
  reload: () => void;
  loadEarlier: () => void;
  removeQueued: (id: string, edit: boolean) => void;
  resumeQueue: () => void;
}

export function useChat(id: string, domain: string, online: boolean, active: boolean): Chat {
  const [text, setShownText] = useState(() => unsent.get(id) ?? "");
  const setText = useCallback(
    (next: string) => {
      if (next) unsent.set(id, next);
      else unsent.delete(id);
      setShownText(next);
    },
    [id],
  );
  const tray = trayOf(id);
  const files = useSyncExternalStore(tray.subscribe, tray.read);
  const chatter = useRef<Chatter | null>(null);
  const [state, setState] = useState<ChatState | null>(null);
  const make = () =>
    new Chatter(id, domain, chatWire, setState, (back, backFiles) => {
      setText([back, unsent.get(id)].filter(Boolean).join("\n"));
      tray.giveBack(backFiles);
    });
  chatter.current ??= make();
  useEffect(() => {
    const chat = (chatter.current ??= make());
    void chat.load();
    return () => {
      chat.close();
      chatter.current = null;
    };
    // A screen shows one chat for as long as it lives.
  }, [id]);

  const resume = useCallback(() => chatter.current?.resume(), []);
  useForeground(resume);
  useEffect(() => {
    if (online) resume();
  }, [online, resume]);
  useEffect(() => {
    const subs = [
      native.addListener("attention", (a) => {
        if (a.sessionId === id) void chatter.current?.load();
      }),
      native.addListener("reset", () => void chatter.current?.load()),
    ];
    return () => subs.forEach((s) => s.remove());
  }, [id]);
  useEffect(() => {
    if (!active) return;
    native.setVisible(id);
    const timer = setInterval(() => void chatter.current?.check(), CHECK_MS);
    return () => {
      clearInterval(timer);
      native.setVisible(null);
    };
  }, [active, id]);

  const send = useCallback((message: string, attached: Attachment[] = []) => {
    native.haptic("tick");
    chatter.current?.send(message, attached);
  }, []);
  const submit = useCallback(() => {
    const message = unsent.get(id)?.trim() ?? "";
    if (!tray.canSend || (!message && !tray.state.items.length)) return;
    setText("");
    send(message, tray.take());
  }, [id, send, setText, tray]);
  return {
    state: state ?? chatter.current.state,
    text,
    setText,
    tray,
    files,
    submit,
    send,
    stop: useCallback(() => void chatter.current?.stop(), []),
    reload: useCallback(() => void chatter.current?.load(), []),
    loadEarlier: useCallback(() => void chatter.current?.loadEarlier(), []),
    removeQueued: useCallback((item, edit) => void chatter.current?.removeQueued(item, edit), []),
    resumeQueue: useCallback(() => void chatter.current?.resumeQueue(), []),
  };
}
