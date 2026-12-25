import { useCallback, useRef, useSyncExternalStore } from "react";
import { fetchHtmlView } from "../../api";
import type { HtmlViewPage, HtmlViewQuery } from "../../types";

export type HtmlViewState = { kind: "loading" } | { kind: "ready"; page: HtmlViewPage } | { kind: "failed" };

const LOADING: HtmlViewState = { kind: "loading" };

interface Entry {
  query: HtmlViewQuery;
  state: HtmlViewState;
  listeners: Set<() => void>;
}

/** Pages on screen. A page can be megabytes, so an entry goes away with its last reader. */
const entries = new Map<string, Entry>();

const keyOf = (q: HtmlViewQuery): string => JSON.stringify([q.session, q.title, q.at, q.duration_ms]);

function load(entry: Entry): void {
  const settle = (state: HtmlViewState) => {
    entry.state = state;
    entry.listeners.forEach((notify) => notify());
  };
  settle(LOADING);
  fetchHtmlView(entry.query).then(
    ({ page }) => settle(page ? { kind: "ready", page } : { kind: "failed" }),
    () => settle({ kind: "failed" }),
  );
}

/** The page a finished `zeno_show_html` call stored. */
export function useHtmlView(query: HtmlViewQuery): { state: HtmlViewState; retry: () => void } {
  const key = keyOf(query);
  const queryRef = useRef(query);
  queryRef.current = query;
  const subscribe = useCallback((notify: () => void) => {
    let entry = entries.get(key);
    if (!entry) {
      entry = { query: queryRef.current, state: LOADING, listeners: new Set() };
      entries.set(key, entry);
      load(entry);
    }
    const current = entry;
    current.listeners.add(notify);
    return () => {
      current.listeners.delete(notify);
      if (current.listeners.size === 0 && entries.get(key) === current) entries.delete(key);
    };
  }, [key]);
  const state = useSyncExternalStore(subscribe, () => entries.get(key)?.state ?? LOADING);
  const retry = useCallback(() => {
    const entry = entries.get(key);
    if (entry) load(entry);
  }, [key]);
  return { state, retry };
}
