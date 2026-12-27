import { createContext, useCallback, useContext, useEffect, useMemo, useSyncExternalStore, type ReactNode } from "react";
import en from "./en";
import zhCN, { type Messages } from "./zh-CN";

export type { Messages };
export type Locale = "zh-CN" | "en";
export const LOCALES: readonly Locale[] = ["zh-CN", "en"];
/** Native names for the language switcher (never translated). */
export const LOCALE_NAMES: Record<Locale, string> = { "zh-CN": "简体中文", en: "English" };

const DICTS: Record<Locale, Messages> = { "zh-CN": zhCN, en };
const STORAGE_KEY = "zeno.locale";
const ENDPOINT = "/api/settings/locale";

export const isLocale = (v: unknown): v is Locale => v === "zh-CN" || v === "en";

function readCache(): Locale | null {
  try { const v = window.localStorage.getItem(STORAGE_KEY); return isLocale(v) ? v : null; } catch { return null; }
}
function writeCache(l: Locale) {
  try { window.localStorage.setItem(STORAGE_KEY, l); } catch { /* storage unavailable */ }
}
function fromNavigator(): Locale {
  const lang = typeof navigator !== "undefined" ? navigator.language || "" : "";
  return /^zh\b/i.test(lang) ? "zh-CN" : "en";
}

// ---- Module-level store: readable outside React (api.ts, formatters), subscribed to by hooks. ----
let current: Locale = readCache() ?? fromNavigator();
/** Set once the user picks a language this session, so a late startup GET can't override it. */
let userChose = false;
const listeners = new Set<() => void>();
if (typeof document !== "undefined") document.documentElement.lang = current;

function apply(l: Locale) {
  writeCache(l);
  if (current === l) return;
  current = l;
  document.documentElement.lang = l;
  for (const fn of listeners) fn();
}
const subscribe = (fn: () => void) => { listeners.add(fn); return () => { listeners.delete(fn); }; };

/** Takes over a language chosen in another window. */
export function rereadLocale(): void {
  const l = readCache();
  if (l) apply(l);
}

/** Active locale, for non-React code. */
export const getLocale = (): Locale => current;
/** Active dictionary, for non-React code (api.ts, module-level helpers). Components should use `useT()`. */
export const tr = (): Messages => DICTS[current];
/** Every locale's dictionary — for recognising values persisted in any language (e.g. default labels). */
export const allMessages = (): Messages[] => LOCALES.map((l) => DICTS[l]);

type LocaleBody = { ok?: boolean; locale?: unknown; error?: string };

/** Reads the persisted locale from the backend; `null` when unavailable (older backend → 404, offline, bad body). */
async function fetchServerLocale(): Promise<Locale | null> {
  try {
    const res = await fetch(ENDPOINT);
    if (!res.ok) return null;
    const data = (await res.json().catch(() => null)) as LocaleBody | null;
    return data?.ok && isLocale(data.locale) ? data.locale : null;
  } catch { return null; }
}

export type SetLocaleResult = { ok: boolean; persisted: boolean; error?: string };

/** Switches immediately, then persists to the backend. An older backend (404) keeps the choice in localStorage only. */
export async function setLocale(l: Locale): Promise<SetLocaleResult> {
  userChose = true;
  apply(l);
  try {
    const res = await fetch(ENDPOINT, { method: "PUT", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ locale: l }) });
    if (res.status === 404 || res.status === 405) return { ok: true, persisted: false };
    const data = (await res.json().catch(() => null)) as LocaleBody | null;
    if (!res.ok || !data?.ok) return { ok: false, persisted: false, error: data?.error || `HTTP ${res.status}` };
    return { ok: true, persisted: true };
  } catch (err) {
    return { ok: false, persisted: false, error: err instanceof Error ? err.message : String(err) };
  }
}

interface I18nValue { locale: Locale; t: Messages; setLocale: (l: Locale) => Promise<SetLocaleResult> }
const I18nContext = createContext<I18nValue | null>(null);

/**
 * Startup order: backend value → localStorage cache → navigator.language (zh* → zh-CN, else en).
 * The cache/navigator value renders first; the backend value replaces it once it arrives.
 */
export function I18nProvider({ children }: { children: ReactNode }) {
  const locale = useSyncExternalStore(subscribe, getLocale, getLocale);
  useEffect(() => {
    let cancelled = false;
    void fetchServerLocale().then((l) => { if (l && !cancelled && !userChose) apply(l); });
    return () => { cancelled = true; };
  }, []);
  const set = useCallback((l: Locale) => setLocale(l), []);
  const value = useMemo<I18nValue>(() => ({ locale, t: DICTS[locale], setLocale: set }), [locale, set]);
  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

function useI18n(): I18nValue {
  const ctx = useContext(I18nContext);
  // Outside a provider (tests, isolated renders) fall back to the module store.
  const locale = useSyncExternalStore(subscribe, getLocale, getLocale);
  return ctx ?? { locale, t: DICTS[locale], setLocale };
}

/** Typed dictionary for the active locale: `const t = useT(); t.common.save; t.settings.count(3)`. */
export const useT = (): Messages => useI18n().t;
/** `{ locale, setLocale }` for switchers and locale-aware formatting. */
export function useLocale(): { locale: Locale; setLocale: (l: Locale) => Promise<SetLocaleResult> } {
  const { locale, setLocale: set } = useI18n();
  return { locale, setLocale: set };
}
