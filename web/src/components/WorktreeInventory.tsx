import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { ChevronRight, RefreshCw } from "lucide-react";
import {
  fetchReclaimLog, fetchWorktrees, type ReclaimItem, type ReclaimResult, type SessionDirEntry, type WorktreeEntry, type WorktreesResponse,
} from "../api";
import { useT } from "../i18n";
import { formatRelative } from "../i18n/format";
import type { DomainScope } from "../types";
import { errMsg } from "../utils/common";
import { cn } from "../utils/cn";
import { ReclaimDialog, itemLabel, reasonText } from "./ReclaimDialog";
import { Badge, Button, Checkbox, Collapsible, CopyIcon, Skeleton, Tooltip } from "./ui";
import { baseName, DomainChip, formatSize, shortPath } from "./worktreeParts";

const POLL_MS = 3000;
/** The last answer per scope, shown at once when the page opens again while a new one loads. Every reclaim is checked
 *  again by the server, so an old list cannot remove the wrong thing. */
const lastAnswer = new Map<DomainScope, WorktreesResponse>();
/** Blockers already shown by the inventory's own badges (merged / dirty / locked / folder match / unlinked). */
const SHOWN_AS_BADGE = new Set(["not_merged", "unknown_merge", "dirty", "locked", "prunable", "guessed_match", "unlinked"]);

/** Size column: the cached size, a skeleton while sizes are being computed, else a dash. */
const SizeCell = ({ bytes, pending }: { bytes: number | null; pending: boolean }) => {
  if (bytes !== null) return <>{formatSize(bytes)}</>;
  if (pending) return <Skeleton className="h-4 w-14" />;
  return <>—</>;
};

function Stat({ label, value }: { label: string; value: ReactNode }) {
  return (
    <div className="min-w-0 px-3.5 py-2.5">
      <div className="truncate text-xs text-stone-500">{label}</div>
      <div className="mt-0.5 truncate text-sm font-semibold tabular-nums text-stone-900">{value}</div>
    </div>
  );
}

function GroupHeader({ title, hint, count, size, children }: { title: string; hint?: string; count?: number; size?: number; children?: ReactNode }) {
  return (
    <div className="flex items-center gap-2 border-b border-stone-100 bg-stone-50/70 px-4 py-2">
      <span className="truncate text-xs font-semibold text-stone-700" title={hint}>{title}</span>
      {count !== undefined && <span className="text-xs tabular-nums text-stone-400">{count}</span>}
      {children}
      {!!size && <span className="ml-auto text-xs tabular-nums text-stone-500">{formatSize(size)}</span>}
    </div>
  );
}

const BlockerBadges = ({ codes }: { codes: string[] }) => {
  const t = useT().worktrees.reclaim;
  return <>{codes.filter((c) => !SHOWN_AS_BADGE.has(c)).map((c) => <Badge key={c} className="text-stone-400">{reasonText(t, c)}</Badge>)}</>;
};

/** Leading select box; rows that cannot be reclaimed keep the column with a disabled box. */
function SelectBox({ checked, disabled, onChange }: { checked: boolean; disabled: boolean; onChange: (v: boolean) => void }) {
  const t = useT().worktrees.reclaim;
  return (
    <div className="shrink-0 pt-0.5">
      <Checkbox checked={checked} disabled={disabled} onCheckedChange={onChange} aria-label={t.selectAria} />
    </div>
  );
}

function GuessConfirm({ kind, onYes, onNo }: { kind: "guessed" | "unlinked"; onYes: () => void; onNo: () => void }) {
  const t = useT().worktrees.reclaim.guessConfirm;
  return (
    <div className="mt-2 flex flex-wrap items-center gap-2 rounded-lg bg-amber-50 px-2.5 py-1.5 text-xs text-amber-800">
      <span className="min-w-0 flex-1">{t[kind]}</span>
      <Button variant="ghost" size="xs" onClick={onNo}>{t.no}</Button>
      <Button variant="secondary" size="xs" onClick={onYes}>{t.yes}</Button>
    </div>
  );
}

function Row({ w, pending, selected, confirming, onToggle, onConfirm, onCancel }: {
  w: WorktreeEntry; pending: boolean; selected: boolean; confirming: boolean;
  onToggle: (v: boolean) => void; onConfirm: () => void; onCancel: () => void;
}) {
  const t = useT().worktrees;
  const changed = w.dirty ? w.dirty.modified + w.dirty.untracked : 0;
  const name = w.branch ?? baseName(w.path);
  return (
    <li className="flex items-start gap-3 px-4 py-2.5">
      <SelectBox checked={selected} disabled={!(w.reclaimable || w.confirmable) || !w.head} onChange={onToggle} />
      <div className="min-w-0 flex-1">
        <div className="flex min-w-0 flex-wrap items-center gap-1.5">
          <span className="truncate font-mono text-sm text-stone-900" title={name}>{name}</span>
          {w.reclaimable && (
            <Tooltip content={w.merged === true && w.target ? t.mergedTip(w.target) : undefined}>
              <Badge tone="success">{t.reclaim.reclaimable}</Badge>
            </Tooltip>
          )}
          {!w.reclaimable && w.merged === true && <Tooltip content={w.target ? t.mergedTip(w.target) : undefined}><Badge tone="success">{t.badge.merged}</Badge></Tooltip>}
          {w.merged === false && <Tooltip content={w.target ? t.unmergedTip(w.target) : undefined}><Badge>{t.badge.unmerged}</Badge></Tooltip>}
          {w.merged === null && <Badge className="text-stone-400">{t.badge.unknown}</Badge>}
          {changed > 0 && w.dirty && <Tooltip content={t.dirtyTip(w.dirty.modified, w.dirty.untracked)}><Badge tone="warn">{t.badge.dirty(changed)}</Badge></Tooltip>}
          {w.locked && <Badge>{t.badge.locked}</Badge>}
          {w.prunable && <Badge className="text-stone-400">{t.badge.prunable}</Badge>}
          {w.detached && !w.prunable && <Badge className="text-stone-400">{t.badge.detached}</Badge>}
          {w.match === "dir_prefix" && <Tooltip content={t.dirPrefixTip}><Badge className="text-stone-400">{t.badge.dirPrefix}</Badge></Tooltip>}
          <BlockerBadges codes={w.reclaim_blockers} />
        </div>
        <div className="mt-0.5 truncate font-mono text-xs text-stone-400" title={w.path}>{shortPath(w.path)}</div>
        <div className="mt-1 flex min-w-0 items-center gap-1.5 text-xs text-stone-500">
          {w.linked ? (
            <>
              <DomainChip domain={w.linked.domain} />
              <span className="truncate text-stone-700" title={w.linked.title}>{w.linked.title}</span>
              {w.linked.executed_at && <span className="shrink-0 text-stone-400">· {t.executed(formatRelative(w.linked.executed_at))}</span>}
            </>
          ) : (
            <span className="text-stone-400">{t.badge.unlinked}</span>
          )}
        </div>
        {confirming && <GuessConfirm kind={w.linked ? "guessed" : "unlinked"} onYes={onConfirm} onNo={onCancel} />}
      </div>
      <div className="shrink-0 pt-0.5 text-right text-xs tabular-nums text-stone-600">
        <SizeCell bytes={w.size_bytes} pending={pending} />
      </div>
    </li>
  );
}

function SessionDirRow({ d, pending, selected, onToggle }: { d: SessionDirEntry; pending: boolean; selected: boolean; onToggle: (v: boolean) => void }) {
  const t = useT().worktrees.reclaim;
  return (
    <li className="flex items-start gap-3 px-4 py-2.5">
      <SelectBox checked={selected} disabled={!d.reclaimable} onChange={onToggle} />
      <div className="min-w-0 flex-1">
        <div className="flex min-w-0 flex-wrap items-center gap-1.5">
          <DomainChip domain={d.domain} />
          <span className="truncate text-sm text-stone-900" title={d.title}>{d.title}</span>
          {d.reclaimable && <Badge tone="success">{t.reclaimable}</Badge>}
          <BlockerBadges codes={d.reclaim_blockers} />
        </div>
        <div className="mt-0.5 flex min-w-0 items-center gap-1.5 text-xs text-stone-400">
          <span className="truncate font-mono" title={d.path}>{shortPath(d.path)}</span>
          {d.archived_at && <span className="shrink-0">· {t.sessionDirs.archived(formatRelative(d.archived_at))}</span>}
        </div>
      </div>
      <div className="shrink-0 pt-0.5 text-right text-xs tabular-nums text-stone-600">
        <SizeCell bytes={d.size_bytes} pending={pending} />
      </div>
    </li>
  );
}

function LogEntry({ e }: { e: ReclaimResult }) {
  const t = useT().worktrees.reclaim;
  const [copied, setCopied] = useState(false);
  const copy = (text: string) => {
    void navigator.clipboard?.writeText(text).then(() => {
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1400);
    });
  };
  return (
    <li className="px-4 py-2">
      <div className="flex min-w-0 items-center gap-1.5 text-xs">
        <span className="shrink-0 text-stone-400">{formatRelative(e.at)}</span>
        <Badge className="text-stone-500">{t.log.kind[e.kind] ?? e.kind}</Badge>
        {e.domain && <DomainChip domain={e.domain} />}
        <span className={cn("truncate", e.ok ? "text-stone-700" : "text-stone-400")} title={itemLabel(e)}>{itemLabel(e)}</span>
        {!e.ok && e.skipped_reason && <Badge className="text-stone-400">{t.dialog.skipped} · {reasonText(t, e.skipped_reason)}</Badge>}
        {e.ok && e.kind !== "prune" && <span className="ml-auto shrink-0 tabular-nums text-stone-500">{formatSize(e.freed_bytes)}</span>}
      </div>
      {e.restore_hint && (
        <div className="mt-1 flex min-w-0 items-center gap-1.5">
          <code className="min-w-0 flex-1 truncate rounded-md bg-stone-50 px-2 py-1 font-mono text-xs text-stone-600" title={e.restore_hint}>{e.restore_hint}</code>
          <Tooltip content={copied ? t.log.copied : t.log.copy}>
            <Button variant="ghost" size="icon-xs" aria-label={t.log.copy} onClick={() => copy(e.restore_hint ?? "")}>
              <CopyIcon copied={copied} />
            </Button>
          </Tooltip>
        </div>
      )}
    </li>
  );
}

function ReclaimLog({ domainScope, version }: { domainScope: DomainScope; version: number }) {
  const t = useT().worktrees.reclaim.log;
  const [open, setOpen] = useState(false);
  const [entries, setEntries] = useState<ReclaimResult[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!open) return;
    let alive = true;
    fetchReclaimLog(domainScope, 30)
      .then((res) => { if (alive) { setEntries(res.entries); setError(null); } })
      .catch((err) => { if (alive) setError(errMsg(err, t.loadFailed)); });
    return () => { alive = false; };
  }, [open, domainScope, version, t.loadFailed]);
  return (
    <section className="overflow-hidden rounded-xl border border-stone-200/90 bg-white">
      <Button variant="ghost" size="md" className="w-full justify-start rounded-none px-4" aria-expanded={open} onClick={() => setOpen((v) => !v)}>
        <ChevronRight className={cn("h-3.5 w-3.5 transition-transform", open && "rotate-90")} />
        <span className="font-semibold text-stone-700">{t.title}</span>
      </Button>
      <Collapsible open={open} mountOnFirstOpen className="grid-cols-1">
        <div className="border-t border-stone-100">
          {error && <p className="px-4 py-3 text-xs text-rose-600">{error}</p>}
          {!error && !entries && <div className="px-4 py-3"><Skeleton className="h-10 w-full" /></div>}
          {entries && entries.length === 0 && <p className="px-4 py-3 text-xs text-stone-400">{t.empty}</p>}
          {entries && entries.length > 0 && <ul className="divide-y divide-stone-100">{entries.map((e, i) => <LogEntry key={`${e.at}-${i}`} e={e} />)}</ul>}
        </div>
      </Collapsible>
    </section>
  );
}

const wtKey = (w: WorktreeEntry) => `wt:${w.path}`;
const sdKey = (d: SessionDirEntry) => `sd:${d.domain}/${d.proposal_id}`;
const wtItem = (w: WorktreeEntry): ReclaimItem => ({ kind: "worktree", repo_path: w.repo_path, path: w.path, head: w.head ?? "" });
const sdItem = (d: SessionDirEntry): ReclaimItem => ({ kind: "session_dir", domain: d.domain, proposal_id: d.proposal_id });

/** Inventory of git worktrees and session folders left by task sessions Zeno launched, with owner-confirmed reclaim. */
export function WorktreeInventory({ domainScope = "all" }: { domainScope?: DomainScope }) {
  const t = useT().worktrees;
  const tr = t.reclaim;
  const [data, setData] = useState<WorktreesResponse | null>(() => lastAnswer.get(domainScope) ?? null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [confirming, setConfirming] = useState<string | null>(null);
  const [dialogItems, setDialogItems] = useState<ReclaimItem[] | null>(null);
  const [missingOpen, setMissingOpen] = useState(false);
  const [straysOpen, setStraysOpen] = useState(false);
  const [logVersion, setLogVersion] = useState(0);
  const polled = useRef(false);
  const alive = useRef(true);

  const load = useCallback(async (refresh: boolean) => {
    setLoading(true);
    try {
      const res = await fetchWorktrees(domainScope, refresh);
      if (!alive.current) return;
      lastAnswer.set(domainScope, res);
      setData(res);
      setError(null);
    } catch (err) {
      if (alive.current) setError(errMsg(err, t.loadFailed));
    } finally {
      if (alive.current) setLoading(false);
    }
  }, [domainScope, t.loadFailed]);

  useEffect(() => {
    alive.current = true;
    polled.current = false;
    void load(false);
    return () => { alive.current = false; };
  }, [load]);

  // Sizes are computed in the background: re-read once shortly after a pending response.
  useEffect(() => {
    if (!data?.sizes_pending || polled.current) return;
    const id = window.setTimeout(() => { polled.current = true; void load(false); }, POLL_MS);
    return () => window.clearTimeout(id);
  }, [data, load]);

  const refresh = () => { polled.current = false; void load(true); };

  const groups = useMemo(() => {
    const byRepo = new Map<string, { repo: string; items: WorktreeEntry[]; size: number }>();
    for (const w of data?.worktrees ?? []) {
      const g = byRepo.get(w.repo_path) ?? { repo: w.repo, items: [], size: 0 };
      g.items.push(w);
      g.size += w.size_bytes ?? 0;
      byRepo.set(w.repo_path, g);
    }
    const out = [...byRepo.entries()].map(([path, g]) => ({ path, ...g }));
    for (const g of out) g.items.sort((a, b) => (b.size_bytes ?? 0) - (a.size_bytes ?? 0));
    return out.sort((a, b) => b.size - a.size);
  }, [data]);

  // Selectable items by key; a refresh drops selections that no longer qualify.
  const selectable = useMemo(() => {
    const m = new Map<string, ReclaimItem>();
    for (const w of data?.worktrees ?? []) if ((w.reclaimable || w.confirmable) && w.head) m.set(wtKey(w), wtItem(w));
    for (const d of data?.session_dirs ?? []) if (d.reclaimable) m.set(sdKey(d), sdItem(d));
    return m;
  }, [data]);
  useEffect(() => {
    setSelected((s) => {
      const next = new Set([...s].filter((k) => selectable.has(k)));
      return next.size === s.size ? s : next;
    });
  }, [selectable]);

  const setOne = (key: string, on: boolean) => setSelected((s) => {
    const next = new Set(s);
    if (on) next.add(key); else next.delete(key);
    return next;
  });
  const toggleWorktree = (w: WorktreeEntry, on: boolean) => {
    if (on && !w.reclaimable) { setConfirming(wtKey(w)); return; }
    setOne(wtKey(w), on);
  };
  const selectAllReclaimable = () => setSelected(new Set([
    ...(data?.worktrees ?? []).filter((w) => w.reclaimable && w.head).map(wtKey),
    ...(data?.session_dirs ?? []).filter((d) => d.reclaimable).map(sdKey),
  ]));
  const openSelected = () => setDialogItems([...selected].map((k) => selectable.get(k)).filter((x): x is ReclaimItem => !!x));
  const afterReclaim = () => { lastAnswer.clear(); setSelected(new Set()); setLogVersion((v) => v + 1); polled.current = false; void load(false); };

  const totals = data?.totals;
  const pending = !!data?.sizes_pending;
  const sessionDirs = data?.session_dirs ?? [];
  const strays = data?.strays ?? [];
  const prunable = data?.prunable ?? [];
  const dirSize = sessionDirs.reduce((n, d) => n + (d.size_bytes ?? 0), 0);
  const straySize = strays.reduce((n, d) => n + (d.size_bytes ?? 0), 0);
  const nothing = data && groups.length === 0 && data.missing.length === 0 && sessionDirs.length === 0 && strays.length === 0;

  return (
    <div className="space-y-3">
      <section className="overflow-hidden rounded-xl border border-stone-200/90 bg-white">
        <div className="flex items-center gap-2 px-4 pt-3.5 pb-2.5">
          <div className="min-w-0 flex-1">
            <h3 className="text-sm font-semibold text-stone-900">{t.title}</h3>
            <p className="truncate text-xs text-stone-400">{pending ? t.sizesPending : t.subtitle}</p>
          </div>
          <Button size="sm" variant="secondary" loading={loading} onClick={refresh}>
            {!loading && <RefreshCw className="h-3.5 w-3.5" />}
            {t.refresh}
          </Button>
        </div>
        {!totals ? (
          <div className="px-4 pb-4"><Skeleton className="h-12 w-full" /></div>
        ) : (
          <>
            <div className="grid grid-cols-3 divide-x divide-stone-100 border-t border-stone-100">
              <Stat label={t.count} value={totals.count} />
              <Stat label={t.size} value={pending && totals.total_size_bytes === 0 ? <Skeleton className="h-5 w-16" /> : formatSize(totals.total_size_bytes)} />
              <Stat label={tr.stat} value={tr.statValue(totals.reclaimable, totals.reclaimable_bytes > 0 ? formatSize(totals.reclaimable_bytes) : "")} />
            </div>
            {selectable.size > 0 && (
              <div className="flex flex-wrap items-center gap-1.5 border-t border-stone-100 px-4 py-2">
                {totals.reclaimable > 0 && <Button variant="ghost" size="xs" onClick={selectAllReclaimable}>{tr.selectAll}</Button>}
                {selected.size > 0 && <Button variant="ghost" size="xs" onClick={() => setSelected(new Set())}>{tr.clearSelection}</Button>}
                <Button variant="secondary" size="sm" className="ml-auto" disabled={selected.size === 0} onClick={openSelected}>
                  {tr.reclaimSelected(selected.size)}
                </Button>
              </div>
            )}
          </>
        )}
      </section>

      {error && <p className="px-1 text-xs text-rose-600">{error}</p>}
      {data && data.errors.length > 0 && (
        <p className="px-1 text-xs text-amber-700">{t.repoErrors(data.errors.length)}</p>
      )}

      {nothing && (
        <p className="rounded-xl border border-stone-200/90 bg-white px-4 py-6 text-center text-xs text-stone-400">{t.empty}</p>
      )}

      {groups.map((g) => (
        <section key={g.path} className="overflow-hidden rounded-xl border border-stone-200/90 bg-white">
          <GroupHeader title={g.repo} hint={g.path} count={g.items.length} size={g.size} />
          <ul className="divide-y divide-stone-100">
            {g.items.map((w) => (
              <Row
                key={w.path} w={w} pending={pending} selected={selected.has(wtKey(w))} confirming={confirming === wtKey(w)}
                onToggle={(v) => toggleWorktree(w, v)}
                onConfirm={() => { setOne(wtKey(w), true); setConfirming(null); }}
                onCancel={() => setConfirming(null)}
              />
            ))}
          </ul>
        </section>
      ))}

      {sessionDirs.length > 0 && (
        <section className="overflow-hidden rounded-xl border border-stone-200/90 bg-white">
          <GroupHeader title={tr.sessionDirs.title} count={sessionDirs.length} size={dirSize} />
          <ul className="divide-y divide-stone-100">
            {sessionDirs.map((d) => (
              <SessionDirRow key={sdKey(d)} d={d} pending={pending} selected={selected.has(sdKey(d))} onToggle={(v) => setOne(sdKey(d), v)} />
            ))}
          </ul>
        </section>
      )}

      {prunable.length > 0 && (
        <section className="overflow-hidden rounded-xl border border-stone-200/90 bg-white">
          <GroupHeader title={tr.prunable.title} count={prunable.reduce((n, p) => n + p.paths.length, 0)} />
          <p className="px-4 pt-2 text-xs text-stone-400">{tr.prunable.desc}</p>
          <ul className="divide-y divide-stone-100">
            {prunable.map((p) => (
              <li key={p.repo_path} className="flex items-start gap-3 px-4 py-2.5">
                <div className="min-w-0 flex-1">
                  <div className="flex min-w-0 items-center gap-1.5">
                    <span className="truncate text-sm text-stone-900" title={p.repo_path}>{p.repo}</span>
                    <span className="shrink-0 text-xs text-stone-400">{tr.prunable.count(p.paths.length)}</span>
                  </div>
                  {p.paths.map((path) => <div key={path} className="mt-0.5 truncate font-mono text-xs text-stone-400" title={path}>{shortPath(path)}</div>)}
                </div>
                <Button variant="secondary" size="xs" onClick={() => setDialogItems([{ kind: "prune", repo_path: p.repo_path }])}>{tr.prunable.action}</Button>
              </li>
            ))}
          </ul>
        </section>
      )}

      {data && data.missing.length > 0 && (
        <section className="overflow-hidden rounded-xl border border-stone-200/90 bg-stone-50/70">
          <Button variant="ghost" size="md" className="w-full justify-start rounded-none px-4" aria-expanded={missingOpen} onClick={() => setMissingOpen((v) => !v)}>
            <ChevronRight className={cn("h-3.5 w-3.5 transition-transform", missingOpen && "rotate-90")} />
            <span className="font-semibold text-stone-600">{t.missingTitle}</span>
            <span className="text-xs font-normal tabular-nums text-stone-400">{data.missing.length}</span>
          </Button>
          <Collapsible open={missingOpen} mountOnFirstOpen className="grid-cols-1">
            <ul className="divide-y divide-stone-100 border-t border-stone-100">
              {data.missing.map((m) => (
                <li key={`${m.domain}/${m.proposal_id}`} className="flex min-w-0 items-center gap-1.5 px-4 py-2 text-xs text-stone-500">
                  <DomainChip domain={m.domain} />
                  <span className="truncate text-stone-600" title={m.title}>{m.title}</span>
                  {m.branch && <span className="truncate font-mono text-stone-400" title={m.branch}>{m.branch}</span>}
                  <span className="shrink-0 text-stone-400">· {m.repo}</span>
                  {!m.repo_exists && <Badge className="text-stone-400">{t.missingRepoGone}</Badge>}
                  {m.executed_at && <span className="ml-auto shrink-0 text-stone-400">{formatRelative(m.executed_at)}</span>}
                </li>
              ))}
            </ul>
          </Collapsible>
        </section>
      )}

      {strays.length > 0 && (
        <section className="overflow-hidden rounded-xl border border-stone-200/90 bg-stone-50/70">
          <Button variant="ghost" size="md" className="w-full justify-start rounded-none px-4" aria-expanded={straysOpen} onClick={() => setStraysOpen((v) => !v)}>
            <ChevronRight className={cn("h-3.5 w-3.5 transition-transform", straysOpen && "rotate-90")} />
            <span className="font-semibold text-stone-600">{tr.strays.title}</span>
            <span className="text-xs font-normal tabular-nums text-stone-400">{strays.length}</span>
            {straySize > 0 && <span className="ml-auto text-xs font-normal tabular-nums text-stone-500">{formatSize(straySize)}</span>}
          </Button>
          <Collapsible open={straysOpen} mountOnFirstOpen className="grid-cols-1">
            <div className="border-t border-stone-100">
              <p className="px-4 pt-2 pb-1 text-xs text-stone-400">{tr.strays.note}</p>
              <ul className="divide-y divide-stone-100">
                {strays.map((s) => (
                  <li key={s.path} className="flex min-w-0 items-center gap-3 px-4 py-2 text-xs">
                    <span className="min-w-0 flex-1 truncate font-mono text-stone-500" title={s.path}>{shortPath(s.path)}</span>
                    <span className="shrink-0 tabular-nums text-stone-500"><SizeCell bytes={s.size_bytes} pending={pending} /></span>
                  </li>
                ))}
              </ul>
            </div>
          </Collapsible>
        </section>
      )}

      {data && <ReclaimLog domainScope={domainScope} version={logVersion} />}

      <ReclaimDialog items={dialogItems} domainScope={domainScope} onClose={() => setDialogItems(null)} onDone={afterReclaim} />
    </div>
  );
}

export default WorktreeInventory;
