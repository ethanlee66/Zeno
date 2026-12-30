import { writeJsonStorage } from "../../utils/common";

// Per-browser Ask Zeno state: unsent composer text and what the owner has already seen, one entry per session.

/** The one unsent "new topic" draft (a new topic has a random id until its first message is sent). */
export const NEW_DRAFT_KEY = "new";
const DRAFTS_KEY = "zeno.ask.drafts";
const SEEN_KEY = "zeno.ask.seen";

type StringMap = Record<string, string>;
const parsedCache = new Map<string, { raw: string | null; map: StringMap | null }>();

function readMap(key: string): StringMap | null {
  let raw: string | null = null;
  try { raw = window.localStorage.getItem(key); } catch { return null; }
  const hit = parsedCache.get(key);
  if (hit && hit.raw === raw) return hit.map;
  if (!raw) { parsedCache.set(key, { raw, map: null }); return null; }
  try {
    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      parsedCache.set(key, { raw, map: null });
      return null;
    }
    const map = Object.fromEntries(Object.entries(parsed).filter((e): e is [string, string] => typeof e[1] === "string"));
    parsedCache.set(key, { raw, map });
    return map;
  } catch {
    parsedCache.set(key, { raw, map: null });
    return null;
  }
}

function writeMap(key: string, map: StringMap): void {
  const serialized = JSON.stringify(map);
  try { window.localStorage.setItem(key, serialized); parsedCache.set(key, { raw: serialized, map }); }
  catch { writeJsonStorage(key, map); }
}

function pruneMap(key: string, keep: (id: string) => boolean): void {
  const all = readMap(key);
  if (!all) return;
  const kept = Object.entries(all).filter(([id]) => keep(id));
  if (kept.length !== Object.keys(all).length) writeMap(key, Object.fromEntries(kept));
}

export const readDraftTexts = (): StringMap => readMap(DRAFTS_KEY) ?? {};

export function writeDraftText(id: string, text: string): void {
  const all = readDraftTexts();
  if ((all[id] ?? "") === text) return;
  const next = { ...all };
  if (text.trim()) next[id] = text; else delete next[id];
  writeMap(DRAFTS_KEY, next);
}

export const pruneDraftTexts = (keep: (id: string) => boolean): void => pruneMap(DRAFTS_KEY, keep);

/** Width of the topic list, in px. */
export const TOPICS_WIDTH = { storageKey: "zeno.layout.askTopicsWidth", defaultWidth: 256, min: 208, max: 480 };

/** Session id → `updated_at` last shown to the owner; null before the first list was ever recorded. */
export const readSeen = (): StringMap | null => readMap(SEEN_KEY);
export const writeSeen = (seen: StringMap): void => writeMap(SEEN_KEY, seen);
export const pruneSeen = (keep: (id: string) => boolean): void => pruneMap(SEEN_KEY, keep);

export function markSeen(id: string, updatedAt: string | undefined): void {
  const seen = readSeen() ?? {};
  if (!updatedAt || !isNewer(updatedAt, seen[id])) return;
  writeSeen({ ...seen, [id]: updatedAt });
}

export const markUnseen = (id: string): void => writeSeen({ ...readSeen(), [id]: "" });

export const isNewer = (at: string | undefined, than: string | undefined): boolean =>
  (Date.parse(at ?? "") || 0) > (Date.parse(than ?? "") || 0);
