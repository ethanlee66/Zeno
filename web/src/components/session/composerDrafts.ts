import { useSyncExternalStore } from "react";
import { readJsonStorage, writeJsonStorage } from "../../utils/common";
import { beginEdit, contentWithoutTarget, type ComposerContent, type EditTarget, type MessageEdit } from "../composer/messageEdit";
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
  /** A queued or sent message is being changed; `text` and `attachments` are then its own. */
  edit?: MessageEdit<TodoComposerAttachment>;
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
  // Only the draft survives a restart, not the change of a message.
  const [text, before] = [next, prev].map((d) => d.edit?.aside.text ?? d.text);
  if (text !== before) storeText(key, text);
  for (const l of Array.from(listeners)) l();
}

export function revokePreview(url?: string): void {
  if (url?.startsWith("blob:")) URL.revokeObjectURL(url);
}

/** Changes the attachments of the draft, also while a message is being changed in its place. */
export function updateDraftAttachments(key: string, fn: (prev: TodoComposerAttachment[]) => TodoComposerAttachment[]): void {
  updateComposerDraft(key, ({ edit, attachments }) => (edit
    ? { edit: { ...edit, aside: { ...edit.aside, attachments: fn(edit.aside.attachments) } } }
    : { attachments: fn(attachments) }));
}

export function openComposerEdit(key: string, target: EditTarget, original: ComposerContent<TodoComposerAttachment>): void {
  updateComposerDraft(key, ({ text, attachments, edit }) => ({ ...original, edit: beginEdit({ text, attachments }, edit, target, original) }));
}

/** Ends the change of a message, saved or not: the earlier draft is back. */
export function closeComposerEdit(key: string): void {
  updateComposerDraft(key, ({ edit }) => (edit ? { ...edit.aside, edit: undefined } : {}));
}

/** The message can no longer be changed. `true`: what the owner wrote stays in the box. */
export function dropComposerEdit(key: string): boolean {
  const { text, attachments, edit } = getComposerDraft(key);
  if (!edit) return false;
  const { content, kept } = contentWithoutTarget({ text, attachments }, edit);
  updateComposerDraft(key, () => ({ ...content, edit: undefined }));
  return kept;
}

/** After a successful send: the to-do starts again with an empty composer, except for what came behind `sent` meanwhile. */
export function clearComposerDraft(key: string, sent = ""): void {
  const { attachments, text } = getComposerDraft(key);
  for (const item of attachments) revokePreview(item.previewUrl);
  const added = sent && text.startsWith(sent) ? text.slice(sent.length).trim() : "";
  updateComposerDraft(key, () => ({ ...EMPTY, text: added }));
  if (!added) drafts.delete(key);
}

/** After an action of the card was sent with the attachments `sent`: the text and what was added meanwhile stay. */
export function dropSentAttachments(key: string, sent: ReadonlySet<string>): void {
  updateDraftAttachments(key, (list) => {
    for (const item of list) if (sent.has(item.key)) revokePreview(item.previewUrl);
    return list.filter((item) => !sent.has(item.key));
  });
  updateComposerDraft(key, () => ({ picks: {}, touched: false, removed: new Set() }));
}

export const useComposerDraft = (key: string): ComposerDraft => useSyncExternalStore(subscribe, () => getComposerDraft(key));
