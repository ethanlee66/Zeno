import { useSyncExternalStore } from "react";
import { readJsonStorage, writeJsonStorage } from "../../utils/common";
import type { TodoComposerAttachment } from "../todo-workbench/TodoAttachmentStrip";

/**
 * Unsent composer content per to-do. It lives outside React so it survives switching to-dos and leaving the page;
 * the text also survives a restart. `sending` is kept here too: a send goes on when its to-do is no longer open.
 */
export interface ComposerDraft {
  text: string;
  sending: boolean;
  attachments: TodoComposerAttachment[];
  picks: Record<string, string>;
  /** The owner added or removed an attachment. */
  touched: boolean;
  /** Attachments the owner removed; the automatic ones are not added again. */
  removed: ReadonlySet<string>;
}

const STORAGE_KEY = "zeno.todo.composerDrafts";
const MAX_STORED = 50;
const EMPTY: ComposerDraft = { text: "", sending: false, attachments: [], picks: {}, touched: false, removed: new Set() };

type StoredTexts = Record<string, { text: string; at: number }>;

function readStored(): StoredTexts {
  const raw = readJsonStorage<unknown>(STORAGE_KEY, {});
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return {};
  return Object.fromEntries(Object.entries(raw as Record<string, Partial<StoredTexts[string]> | null>)
    .filter((e): e is [string, StoredTexts[string]] => typeof e[1]?.text === "string" && typeof e[1].at === "number"));
}

function storeText(key: string, text: string) {
  const all = readStored();
  delete all[key];
  if (text.trim()) all[key] = { text, at: Date.now() };
  writeJsonStorage(STORAGE_KEY, Object.fromEntries(Object.entries(all).sort((a, b) => b[1].at - a[1].at).slice(0, MAX_STORED)));
}

const drafts = new Map<string, ComposerDraft>(
  Object.entries(readStored()).map(([key, v]) => [key, { ...EMPTY, text: v.text }]),
);
const listeners = new Set<() => void>();

function subscribe(fn: () => void): () => void {
  listeners.add(fn);
  return () => { listeners.delete(fn); };
}

export const getComposerDraft = (key: string): ComposerDraft => drafts.get(key) ?? EMPTY;

export function updateComposerDraft(key: string, fn: (prev: ComposerDraft) => Partial<ComposerDraft>): void {
  const prev = getComposerDraft(key);
  const next = { ...prev, ...fn(prev) };
  drafts.set(key, next);
  if (next.text !== prev.text) storeText(key, next.text);
  for (const l of Array.from(listeners)) l();
}

export function revokePreview(url?: string): void {
  if (url?.startsWith("blob:")) URL.revokeObjectURL(url);
}

/** After a successful send: the to-do starts again with an empty composer, except for what came behind `sent` meanwhile. */
export function clearComposerDraft(key: string, sent = ""): void {
  const { attachments, text } = getComposerDraft(key);
  for (const item of attachments) revokePreview(item.previewUrl);
  const added = sent && text.startsWith(sent) ? text.slice(sent.length).trim() : "";
  updateComposerDraft(key, () => ({ ...EMPTY, text: added }));
  if (!added) drafts.delete(key);
}

export const useComposerDraft = (key: string): ComposerDraft => useSyncExternalStore(subscribe, () => getComposerDraft(key));
