import { readJsonStorage, writeJsonStorage } from "../../utils/common";

// Per-browser Ask Zeno state: unsent composer text and what the owner has already seen, one entry per session.

/** The one unsent "new topic" draft (a new topic has a random id until its first message is sent). */
export const NEW_DRAFT_KEY = "new";
const DRAFTS_KEY = "zeno.ask.drafts";
const SEEN_KEY = "zeno.ask.seen";

type StringMap = Record<string, string>;

function readMap(key: string): StringMap | null {
  const raw = readJsonStorage<unknown>(key, null);
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
  return Object.fromEntries(Object.entries(raw).filter((e): e is [string, string] => typeof e[1] === "string"));
}

function pruneMap(key: string, keep: (id: string) => boolean): void {
  const all = readMap(key);
  if (!all) return;
  const kept = Object.entries(all).filter(([id]) => keep(id));
  if (kept.length !== Object.keys(all).length) writeJsonStorage(key, Object.fromEntries(kept));
}

export const readDraftTexts = (): StringMap => readMap(DRAFTS_KEY) ?? {};

export function writeDraftText(id: string, text: string): void {
  const all = readDraftTexts();
  if ((all[id] ?? "") === text) return;
  if (text.trim()) all[id] = text; else delete all[id];
  writeJsonStorage(DRAFTS_KEY, all);
}

export const pruneDraftTexts = (keep: (id: string) => boolean): void => pruneMap(DRAFTS_KEY, keep);

/** Session id → `updated_at` last shown to the owner; null before the first list was ever recorded. */
export const readSeen = (): StringMap | null => readMap(SEEN_KEY);
export const writeSeen = (seen: StringMap): void => writeJsonStorage(SEEN_KEY, seen);
export const pruneSeen = (keep: (id: string) => boolean): void => pruneMap(SEEN_KEY, keep);

export function markSeen(id: string, updatedAt: string | undefined): void {
  const seen = readSeen() ?? {};
  if (!updatedAt || !isNewer(updatedAt, seen[id])) return;
  writeSeen({ ...seen, [id]: updatedAt });
}

export const isNewer = (at: string | undefined, than: string | undefined): boolean =>
  (Date.parse(at ?? "") || 0) > (Date.parse(than ?? "") || 0);
