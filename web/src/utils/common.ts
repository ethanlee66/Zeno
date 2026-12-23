import { useCallback, useEffect, useRef, useState } from "react";
import { fetchAllDomainRepos, fetchDomainRepos } from "../api";
import { tr } from "../i18n";
import type { DomainRepo } from "../types";

export const errMsg = (err: unknown, fallback: string): string =>
  err instanceof Error && err.message ? err.message : fallback;

export function formatClock(ts?: string | null): string {
  if (!ts) return "—";
  const m = ts.match(/[T ](\d{2}:\d{2})/) ?? ts.match(/^(\d{2}:\d{2})/);
  return m ? m[1] : ts.slice(0, 5);
}

export function formatShortTime(ts?: string | null): string {
  if (!ts) return "—";
  const m = ts.match(/(\d{2}-\d{2})[T ](\d{2}:\d{2})/);
  return m ? `${m[1]} ${m[2]}` : ts.slice(0, 16).replace("T", " ");
}

/** Local "HH:MM" today, "12-22 14:05" on another day, with the year when it is not this one; "" when unparsable. */
export function formatStamp(ts?: string | null, now = new Date()): string {
  const d = new Date(ts ?? "");
  if (Number.isNaN(d.getTime())) return "";
  const pad = (n: number) => String(n).padStart(2, "0");
  const time = `${pad(d.getHours())}:${pad(d.getMinutes())}`;
  if (d.toDateString() === now.toDateString()) return time;
  const day = `${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
  return `${d.getFullYear() === now.getFullYear() ? "" : `${d.getFullYear()}-`}${day} ${time}`;
}

export function useCopyFeedback(ms = 1500): { copied: boolean; copy: (text: string) => void } {
  const [copied, setCopied] = useState(false);
  const timer = useRef<number | null>(null);
  useEffect(() => () => { if (timer.current) window.clearTimeout(timer.current); }, []);
  const copy = useCallback((text: string) => {
    void navigator.clipboard?.writeText(text).then(() => {
      setCopied(true);
      if (timer.current) window.clearTimeout(timer.current);
      timer.current = window.setTimeout(() => setCopied(false), ms);
    }).catch(() => {});
  }, [ms]);
  return { copied, copy };
}

export function readJsonStorage<T>(key: string, fallback: T): T {
  try {
    const raw = window.localStorage.getItem(key);
    return raw == null ? fallback : (JSON.parse(raw) as T);
  } catch {
    return fallback;
  }
}

export function writeJsonStorage(key: string, val: unknown): void {
  try { window.localStorage.setItem(key, JSON.stringify(val)); } catch { /* storage unavailable */ }
}

const DOMAIN_REPOS_CACHE = new Map<string, DomainRepo[]>();

export function useDomainRepos(domain: string | undefined, provided?: DomainRepo[]) {
  const [repos, setReposState] = useState<DomainRepo[]>(() =>
    provided?.length ? provided : domain ? DOMAIN_REPOS_CACHE.get(domain) ?? [] : []
  );
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const setRepos = useCallback((list: DomainRepo[]) => {
    if (domain) DOMAIN_REPOS_CACHE.set(domain, list);
    setReposState(list);
  }, [domain]);

  useEffect(() => {
    if (provided?.length) { setReposState(provided); setLoading(false); setError(null); return; }
    if (!domain) { setReposState([]); setLoading(false); setError(null); return; }
    const cached = DOMAIN_REPOS_CACHE.get(domain);
    if (cached) { setReposState(cached); setLoading(false); setError(null); return; }
    let cancelled = false;
    setLoading(true);
    setError(null);
    void fetchDomainRepos(domain)
      .then((res) => {
        const list = res.repos ?? [];
        DOMAIN_REPOS_CACHE.set(domain, list);
        if (!cancelled) setReposState(list);
      })
      .catch((err) => { if (!cancelled) { setReposState([]); setError(errMsg(err, tr().common.loadReposFailed)); } })
      .finally(() => { if (!cancelled) setLoading(false); });
    return () => { cancelled = true; };
  }, [domain, provided]);

  return { repos, loading, error, setRepos };
}

let ALL_REPOS_CACHE: Record<string, DomainRepo[]> | null = null;
let ALL_REPOS_INFLIGHT: Promise<Record<string, DomainRepo[]>> | null = null;

/** Forget the cached lists after the repositories or source folders changed in settings. */
export function clearDomainReposCache(): void { DOMAIN_REPOS_CACHE.clear(); ALL_REPOS_CACHE = null; }

/** Repos of every domain (`/api/domains/repos?domain=all`), fetched once per page load when `enabled`. */
export function useAllDomainRepos(enabled = true) {
  const [byDomain, setByDomain] = useState<Record<string, DomainRepo[]>>(() => ALL_REPOS_CACHE ?? {});
  useEffect(() => {
    if (!enabled) return;
    if (ALL_REPOS_CACHE) { setByDomain(ALL_REPOS_CACHE); return; }
    let cancelled = false;
    ALL_REPOS_INFLIGHT ??= fetchAllDomainRepos()
      .then((res) => {
        const map = res.by_domain ?? {};
        for (const [d, list] of Object.entries(map)) DOMAIN_REPOS_CACHE.set(d, list);
        return (ALL_REPOS_CACHE = map);
      })
      .finally(() => { ALL_REPOS_INFLIGHT = null; });
    void ALL_REPOS_INFLIGHT.then((map) => { if (!cancelled) setByDomain(map); }).catch(() => {});
    return () => { cancelled = true; };
  }, [enabled]);
  return byDomain;
}

export function stableStringify(v: unknown): string {
  if (v === null || typeof v !== "object") return JSON.stringify(v);
  if (Array.isArray(v)) return `[${v.map(stableStringify).join(",")}]`;
  const entries = Object.entries(v as Record<string, unknown>)
    .filter(([, val]) => val !== undefined)
    .sort(([a], [b]) => a.localeCompare(b));
  return `{${entries.map(([k, val]) => `${JSON.stringify(k)}:${stableStringify(val)}`).join(",")}}`;
}

export const cloneJson = <T,>(v: T): T => JSON.parse(JSON.stringify(v)) as T;
