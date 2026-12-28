import { useCallback, useEffect, useRef, useState } from "react";
import type { Messages } from "../i18n";

const KEY_SINGLE_KEY = "zeno.pref.singleKeyShortcuts";

export type ShortcutDescKey = Exclude<keyof Messages["shell"]["shortcuts"], "title" | "customize">;

export interface ShortcutEntry {
  desc: ShortcutDescKey;
  keys: string[];
  singleKeys?: string[];
}

function readSingleKeyPref(): boolean {
  try {
    return localStorage.getItem(KEY_SINGLE_KEY) === "1";
  } catch {
    return false;
  }
}

type Listener = (enabled: boolean) => void;
const listeners = new Set<Listener>();
let currentSingleKey = readSingleKeyPref();

export function setSingleKeyShortcuts(enabled: boolean): void {
  currentSingleKey = enabled;
  try {
    localStorage.setItem(KEY_SINGLE_KEY, enabled ? "1" : "0");
  } catch { /* ignore */ }
  for (const fn of listeners) fn(enabled);
}

/** Reactive preference for Gmail/Vim-style bare single-key shortcuts (default OFF to avoid accidental hits). */
export function useSingleKeyShortcuts(): [boolean, (enabled: boolean) => void] {
  const [enabled, setEnabled] = useState<boolean>(() => currentSingleKey);

  useEffect(() => {
    const onChange: Listener = (next) => setEnabled(next);
    listeners.add(onChange);
    return () => { listeners.delete(onChange); };
  }, []);

  const update = useCallback((next: boolean) => setSingleKeyShortcuts(next), []);
  return [enabled, update];
}

/** Every key press in the window, wherever the focus is. `onKey` need not be memoized. `capture`: before anyone else sees it. */
export function useWindowKeydown(onKey: (e: KeyboardEvent) => void, capture = false): void {
  const latest = useRef(onKey);
  latest.current = onKey;
  useEffect(() => {
    const listener = (e: KeyboardEvent) => latest.current(e);
    window.addEventListener("keydown", listener, capture);
    return () => window.removeEventListener("keydown", listener, capture);
  }, [capture]);
}

export function isMacPlatform(desktopPlatform?: string | null): boolean {
  if (desktopPlatform) return desktopPlatform === "darwin";
  return typeof navigator !== "undefined" && /mac/i.test(navigator.platform || navigator.userAgent);
}

export function isWindowsPlatform(desktopPlatform?: string | null): boolean {
  if (desktopPlatform) return desktopPlatform === "win32";
  return typeof navigator !== "undefined" && /win/i.test(navigator.platform || navigator.userAgent);
}

/** Name of the key that ⌘/Ctrl shortcuts use on this computer. */
export const modKey = (): string => (isMacPlatform(window.zenoDesktop?.platform) ? "⌘" : "Ctrl");

const EDITABLE_ROLES = new Set([
  "textbox", "searchbox", "combobox", "listbox", "option", "switch", "slider", "spinbutton", "menuitem",
]);

export function isEditableTarget(el: EventTarget | null): boolean {
  const t = el as HTMLElement | null;
  if (!t?.tagName) return false;
  if (t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.tagName === "SELECT" || t.isContentEditable) return true;
  if (typeof t.closest === "function" && t.closest('[contenteditable="true"], [contenteditable=""]')) return true;
  const role = t.getAttribute("role");
  return Boolean(role && EDITABLE_ROLES.has(role));
}

export const OVERLAY_SELECTOR =
  '[data-zeno-popover], [data-radix-popper-content-wrapper], [role="dialog"][data-state="open"], [role="alertdialog"][data-state="open"], [role="listbox"], [role="menu"]';

export function hasOpenOverlay(): boolean {
  return Boolean(document.querySelector(OVERLAY_SELECTOR));
}

export function hasTextSelection(): boolean {
  try {
    return Boolean(window.getSelection?.()?.toString().trim());
  } catch {
    return false;
  }
}

export function isImeComposing(e: KeyboardEvent): boolean {
  return e.isComposing || e.keyCode === 229;
}

export function isPlainSingleKey(e: KeyboardEvent): boolean {
  return !e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey && !isImeComposing(e);
}

export function isPrimaryMod(e: KeyboardEvent): boolean {
  return (e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey && !isImeComposing(e);
}

export function isModShift(e: KeyboardEvent): boolean {
  return (e.metaKey || e.ctrlKey) && e.shiftKey && !e.altKey && !isImeComposing(e);
}

export function isAltOnly(e: KeyboardEvent): boolean {
  return e.altKey && !e.metaKey && !e.ctrlKey && !e.shiftKey && !isImeComposing(e);
}

export function shortcutHint(
  action: "search" | "quickAdd" | "toggleDone" | "later" | "copyDraftDone" | "editDraft" | "replyInTodo" | "tab1" | "tab2" | "tab3",
  isMac = isMacPlatform(),
): string {
  const mod = isMac ? "⌘" : "Ctrl+";
  const shift = isMac ? "⇧" : "Shift+";
  const alt = isMac ? "⌥" : "Alt+";
  switch (action) {
    case "search": return `${mod}K`;
    case "quickAdd": return `${alt}N`;
    case "toggleDone": return `${mod}↵`;
    case "later": return `${alt}L`;
    case "copyDraftDone": return `${mod}${shift}C`;
    case "editDraft": return "E";
    case "replyInTodo": return "R";
    case "tab1": return `${alt}1`;
    case "tab2": return `${alt}2`;
    case "tab3": return `${alt}3`;
  }
}

export function getShortcutItems(isMac: boolean, singleKeyEnabled: boolean, hasDictation: boolean): ShortcutEntry[] {
  const mod = isMac ? "⌘" : "Ctrl";
  const shift = isMac ? "⇧" : "Shift";
  const alt = isMac ? "⌥" : "Alt";
  const opt = (keys: string[]) => (singleKeyEnabled ? keys : undefined);
  return [
    { desc: "moveSelection", keys: ["↑", "↓"], singleKeys: opt(["J", "K"]) },
    { desc: "toggleDone", keys: [mod, "↵"], singleKeys: opt(["X"]) },
    { desc: "copyDraftDone", keys: [mod, shift, "C"] },
    { desc: "editDraft", keys: ["E"] },
    { desc: "replyInTodo", keys: ["R"] },
    { desc: "later", keys: [alt, "L"], singleKeys: opt(["L"]) },
    { desc: "quickAdd", keys: [alt, "N"], singleKeys: opt(["N"]) },
    { desc: "search", keys: [mod, "K"], singleKeys: opt(["/"]) },
    { desc: "switchTabs", keys: [alt, "1–3"], singleKeys: opt(["1–3"]) },
    { desc: "focusDetail", keys: ["Enter"] },
    { desc: "back", keys: ["Esc"] },
    { desc: "askZeno", keys: [mod, "J"] },
    ...(hasDictation ? [{ desc: "dictation" as const, keys: [mod, shift, "D"] }] : []),
    { desc: "openSettings", keys: [mod, ","] },
  ];
}
