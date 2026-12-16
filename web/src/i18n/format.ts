import { getLocale, type Locale } from "./index";

// Locale-aware formatting. Every helper takes an optional explicit locale; by default it reads the active one.

const tag = (l: Locale) => (l === "zh-CN" ? "zh-CN" : "en-US");

/** Grouped integer / decimal: 12,345. */
export const formatNumber = (n: number, opts?: Intl.NumberFormatOptions, l: Locale = getLocale()): string =>
  n.toLocaleString(tag(l), opts);

/** Compact count: zh-CN 1.2万 / 120万 (below 10,000 grouped), en 1.2K / 3.4M. */
export function formatCompact(n: number, l: Locale = getLocale()): string {
  if (l === "zh-CN") return n >= 10000 ? `${Number((n / 10000).toFixed(n >= 1e6 ? 0 : 1))}万` : n.toLocaleString("zh-CN");
  return n >= 1000 ? new Intl.NumberFormat("en-US", { notation: "compact", maximumFractionDigits: 1 }).format(n) : n.toLocaleString("en-US");
}

/** Short duration from seconds: zh-CN 2分5秒 / 3.5秒, en 2m 5s / 3.5s. */
export function formatDuration(s: number, l: Locale = getLocale()): string {
  if (s >= 60) {
    const total = Math.round(s);
    const m = Math.floor(total / 60);
    const sec = total % 60;
    return l === "zh-CN" ? `${m}分${sec}秒` : `${m}m ${sec}s`;
  }
  return l === "zh-CN" ? `${Number(s.toFixed(1))}秒` : `${Number(s.toFixed(1))}s`;
}

/** Date / time via Intl.DateTimeFormat. Invalid input → "—". */
export function formatDate(d: Date | string | number, opts: Intl.DateTimeFormatOptions = { dateStyle: "medium" }, l: Locale = getLocale()): string {
  const date = d instanceof Date ? d : new Date(d);
  return Number.isNaN(date.getTime()) ? "—" : new Intl.DateTimeFormat(tag(l), opts).format(date);
}

const UNITS: [Intl.RelativeTimeFormatUnit, number][] = [
  ["year", 365 * 86400], ["month", 30 * 86400], ["week", 7 * 86400], ["day", 86400], ["hour", 3600], ["minute", 60], ["second", 1],
];

/** Relative time ("3 minutes ago" / "3分钟前"). */
export function formatRelative(d: Date | string | number, now: Date = new Date(), l: Locale = getLocale()): string {
  const date = d instanceof Date ? d : new Date(d);
  if (Number.isNaN(date.getTime())) return "—";
  const diff = (date.getTime() - now.getTime()) / 1000;
  const rtf = new Intl.RelativeTimeFormat(tag(l), { numeric: "auto" });
  for (const [unit, secs] of UNITS) if (Math.abs(diff) >= secs || unit === "second") return rtf.format(Math.round(diff / secs), unit);
  return rtf.format(0, "second");
}

/** Locale-aware string compare (sorting names). */
export const compareText = (a: string, b: string, l: Locale = getLocale()): number =>
  a.localeCompare(b, tag(l), { sensitivity: "base" });

/** List join: zh-CN 「a、b」, en "a, b". */
export const joinList = (items: string[], l: Locale = getLocale()): string => items.join(l === "zh-CN" ? "、" : ", ");
