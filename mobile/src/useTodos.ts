import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { AppState } from "react-native";
import native from "../modules/zeno-link/src/ZenoLink";
import { todoWire } from "./api";
import { useForeground } from "./hooks";
import { TodoStore, type TodoState } from "./logic/todoStore.ts";

const POLL_MS = 30_000;
const UNDO_MS = 6000;
const PROBLEM_MS = 12_000;

export const useTodoState = (store: TodoStore): TodoState =>
  useSyncExternalStore(store.subscribe, store.current);

/** Kept above the lock, so what is on its way is not lost when the phone locks. */
export function useTodoStore(): TodoStore {
  const [store] = useState(() => new TodoStore(todoWire));
  useEffect(() => {
    let shown = store.state.notice;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const stop = store.subscribe(() => {
      const { notice } = store.state;
      if (notice === shown) return;
      shown = notice;
      clearTimeout(timer);
      if (notice) timer = setTimeout(() => store.dismiss(notice), notice.failure ? PROBLEM_MS : UNDO_MS);
    });
    return () => {
      stop();
      clearTimeout(timer);
    };
  }, [store]);
  return store;
}

/** Loads only while to-dos are on screen (`wanted`) and the app is in front. */
export function useTodoLoads(store: TodoStore, online: boolean, wanted: boolean): void {
  const latest = useRef(wanted);
  useEffect(() => {
    latest.current = wanted;
  });
  useForeground(() => {
    if (latest.current) void store.reload();
  });
  useEffect(() => {
    if (!wanted) return;
    const load = () => {
      if (AppState.currentState === "active") void store.reload();
    };
    load();
    const subs = [native.addListener("attention", load), native.addListener("reset", load)];
    const timer = online ? setInterval(load, POLL_MS) : undefined;
    return () => {
      subs.forEach((s) => s.remove());
      clearInterval(timer);
    };
  }, [store, online, wanted]);
}
