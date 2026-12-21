import { createContext, useCallback, useContext, useEffect, useMemo, useState, type CSSProperties, type ReactNode } from "react";
import { Loader2, RefreshCw } from "lucide-react";
import { fetchDomains } from "./api";
import { domainsConfigChanged } from "./configBus";
import { tr, useT } from "./i18n";
import type { DomainId, DomainInfo, DomainScope, DomainsResponse } from "./types";
import { errMsg } from "./utils/common";

export const UNKNOWN_DOMAIN_COLOR = "#a8a29e";

export interface DomainRegistry {
  list: DomainInfo[]; ids: DomainId[]; byId: Record<DomainId, DomainInfo>; defaultId: DomainId;
  collectorLabels: Record<string, string>;
  resolve: (raw: string | null | undefined) => DomainId | null;
  labelOf: (id: string | null | undefined) => string;
  shortOf: (id: string | null | undefined) => string;
  colorOf: (id: string | null | undefined) => string;
  collectorLabel: (type: string) => string;
  spellingsOf: (id: DomainId) => string[];
  scopeIds: (scope: DomainScope) => DomainId[];
}

const norm = (s: string) => s.trim().toLowerCase();

/** Single-space mode: at most one workspace, so workspace pickers, scope pills and domain chips are hidden. Takes a
 *  registry's `list` or a config draft's `domains`. */
export const isSingleSpace = (domains: { length: number }): boolean => domains.length <= 1;

export function buildRegistry(payload: Pick<DomainsResponse, "domains" | "default" | "collector_labels">): DomainRegistry {
  const list = payload.domains ?? [], ids = list.map((d) => d.id);
  const byId: Record<DomainId, DomainInfo> = Object.fromEntries(list.map((d) => [d.id, d]));
  const defaultId = (payload.default && byId[payload.default] ? payload.default : null) ?? list.find((d) => d.is_default)?.id ?? ids[0] ?? "";
  const collectorLabels = payload.collector_labels ?? {};
  const spellings = new Map<DomainId, string[]>();
  const lookup = new Map<string, DomainId>(list.map((d) => [norm(d.id), d.id]));
  for (const d of list) {
    const all = [d.id, d.label, d.short_label, d.brief_tag, ...(d.aliases ?? [])].filter((s): s is string => typeof s === "string" && s.trim() !== "");
    spellings.set(d.id, Array.from(new Set(all)));
    for (const s of all) { const k = norm(s); if (!lookup.has(k)) lookup.set(k, d.id); }
  }
  return {
    list, ids, byId, defaultId, collectorLabels,
    resolve: (raw) => (raw ? lookup.get(norm(raw)) ?? null : null),
    labelOf: (id) => (id && byId[id]?.label) || id || tr().shell.unassignedDomain,
    shortOf: (id) => (id && byId[id]?.short_label) || id || tr().shell.unassignedDomain,
    colorOf: (id) => (id && byId[id]?.color) || UNKNOWN_DOMAIN_COLOR,
    collectorLabel: (type) => collectorLabels[type] ?? type,
    spellingsOf: (id) => spellings.get(id) ?? [id],
    scopeIds: (scope) => (scope === "all" ? ids : [scope]),
  };
}

export type OpenMessageFn = (domain: DomainId, id: string) => void;

export function domainBadgeInfo(domains: DomainRegistry, domain: string | null | undefined) {
  const id = domains.resolve(domain);
  return id ? { id, label: domains.shortOf(id), color: domains.colorOf(id) } : { id: null, label: domain || tr().shell.unassignedDomain, color: null };
}

export const domStyle =(color: string | null | undefined): CSSProperties => ({ "--dom": color || UNKNOWN_DOMAIN_COLOR } as CSSProperties);

export const DOM_CLS = {
  dot: "bg-[var(--dom)]",
  text: "text-[color:color-mix(in_srgb,var(--dom)_var(--dom-text-ratio),var(--dom-mix-target))]",
  softBg: "bg-[color:color-mix(in_srgb,var(--dom)_var(--dom-bg-ratio),transparent)]",
  ring: "shadow-[inset_0_0_0_1px_color-mix(in_srgb,var(--dom)_28%,transparent)]",
  chip: "bg-[color:color-mix(in_srgb,var(--dom)_var(--dom-bg-ratio),transparent)] text-[color:color-mix(in_srgb,var(--dom)_var(--dom-text-ratio),var(--dom-mix-target))]",
  borderL: "border-l-[var(--dom)]",
  beforeBar: "before:bg-[var(--dom)]",
} as const;

const DomainsContext = createContext<DomainRegistry | null>(null);
const DomainsReloadContext = createContext<(() => Promise<boolean>) | null>(null);

export function useDomains(): DomainRegistry {
  const ctx = useContext(DomainsContext);
  if (!ctx) throw new Error("useDomains must be used inside <DomainsProvider>");
  return ctx;
}

export function useReloadDomains(): () => Promise<boolean> {
  const ctx = useContext(DomainsReloadContext);
  if (!ctx) throw new Error("useReloadDomains must be used inside <DomainsProvider>");
  return ctx;
}

const isUsableDomainsPayload = (res: DomainsResponse) =>
  res.ok && Array.isArray(res.domains) && res.domains.length > 0;

export function DomainsProvider({ children }: { children: ReactNode }) {
  const t = useT();
  const [payload, setPayload] = useState<DomainsResponse | null>(null);
  const [error, setError] = useState("");
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    let cancelled = false;
    setError("");
    fetchDomains()
      .then((res) => { if (!cancelled) { if (!isUsableDomainsPayload(res)) setError(res.error || tr().shell.domainsEmpty); else setPayload(res); } })
      .catch((err) => { if (!cancelled) setError(errMsg(err, tr().shell.domainsLoadFailed)); });
    return () => { cancelled = true; };
  }, [attempt]);

  const registry = useMemo(() => (payload ? buildRegistry(payload) : null), [payload]);
  const retry = useCallback(() => setAttempt((n) => n + 1), []);
  const reload = useCallback(async () => {
    try { const res = await fetchDomains(); if (!isUsableDomainsPayload(res)) return false; setPayload(res); return true; }
    catch { return false; }
  }, []);

  useEffect(() => domainsConfigChanged.on(() => { void reload(); }), [reload]);

  if (!registry) {
    return (
      <div className="flex min-h-dvh flex-col items-center justify-center gap-2.5 bg-shell text-sm text-stone-500">
        {error ? (
          <>
            <span className="text-rose-600">{t.shell.domainsLoadError(error)}</span>
            <button type="button" onClick={retry} className="inline-flex items-center gap-1.5 rounded-lg border border-border-default bg-elevated px-3 py-1.5 text-xs font-medium text-stone-700 shadow-2xs transition hover:bg-subtle"><RefreshCw className="h-3 w-3" />{t.shell.retry}</button>
          </>
        ) : (
          <><Loader2 className="h-5 w-5 animate-spin text-brand" /><span>{t.shell.domainsLoading}</span></>
        )}
      </div>
    );
  }
  return <DomainsReloadContext.Provider value={reload}><DomainsContext.Provider value={registry}>{children}</DomainsContext.Provider></DomainsReloadContext.Provider>;
}
