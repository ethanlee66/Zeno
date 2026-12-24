import { useCallback, useEffect, useMemo, useState } from "react";
import { ChevronDown, Layers } from "lucide-react";
import { fetchChatSpawns, stopAutoCard } from "../../api";
import { useDomains } from "../../domains";
import { useT } from "../../i18n";
import type { SpawnChild, SpawnItem, SpawnState } from "../../types";
import { cn } from "../../utils/cn";
import { errMsg } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import { Badge, Button, Collapsible, Tooltip, useConfirm, type BadgeTone } from "../ui";
import type { SpawnCardTarget } from "./SpawnCardDrawer";

const TERMINAL: ReadonlySet<SpawnState> = new Set(["completed", "failed", "cancelled", "not_started", "stopped", "expired"]);
export const isTerminalSpawn = (s?: SpawnState | null) => Boolean(s && TERMINAL.has(s));
const TERMINAL_ORDER: SpawnState[] = ["completed", "failed", "cancelled", "stopped", "not_started", "expired"];

const POLL_MS = 5000;
/** All children ended but not every one was reported yet: keep looking for the follow-up turn, slower, for a while
 *  (the server holds it up to 10 min while the chat is busy, then falls back to a main-session notice). */
const FOLLOWUP_POLL_MS = 10_000;
const FOLLOWUP_MAX_POLLS = 75;
/** …but only for a batch whose last child ended recently: an old, never-reported batch is not waited on at every open. */
const FOLLOWUP_WAIT_WINDOW_MS = 15 * 60_000;
const ERROR_MAX_POLLS = 8;

const DOT: Record<SpawnState, string> = {
  queued: "border border-stone-400 bg-transparent",
  running: "bg-amber-500 animate-pulse",
  completed: "bg-emerald-500",
  failed: "bg-rose-500",
  cancelled: "bg-stone-400", stopped: "bg-stone-400", not_started: "bg-stone-400", expired: "bg-stone-300",
};
const CHIP: Record<SpawnState, BadgeTone> = {
  queued: "neutral", running: "warn", completed: "success", failed: "danger",
  cancelled: "neutral", stopped: "neutral", not_started: "neutral", expired: "neutral",
};

/** `unknown`: before the first status fetch; `gone`: the status endpoint no longer knows the card (pruned). */
type RowState = SpawnState | "unknown" | "gone";

function rowStateLabel(t: ReturnType<typeof useT>["ask"]["subagents"], state: RowState): string {
  if (state === "unknown") return t.unknown;
  if (state === "gone") return t.gone;
  return t.state[state];
}
const DOT_EXTRA: Record<"unknown" | "gone", string> = { unknown: "bg-stone-200 animate-pulse", gone: "border border-dashed border-stone-300 bg-transparent" };

function StateDot({ state }: { state: RowState }) {
  return <span aria-hidden className={cn("size-2 shrink-0 rounded-full", state === "unknown" || state === "gone" ? DOT_EXTRA[state] : DOT[state])} />;
}

const secondsBetween = (from?: string | null, to?: string | null, now = Date.now()): number | null => {
  const a = from ? Date.parse(from) : NaN;
  if (!Number.isFinite(a)) return null;
  const b = to ? Date.parse(to) : now;
  return Number.isFinite(b) ? Math.max(0, (b - a) / 1000) : null;
};

interface Row { id: string; domain: string; title: string; state: RowState; child?: SpawnChild; }

export interface SubagentGroupProps {
  spawns: SpawnItem[]; runId?: string; sessionId?: string;
  onOpenCard: (target: SpawnCardTarget) => void;
  onToast: ToastFn;
  /** After each status poll while the batch is not fully reported (`followupStarted`: a child was just reported). */
  onSync: (sessionId: string, followupStarted: boolean) => void;
}

/** The sub-agents one reply started: live state per child (polled every 5 s while any is queued / running). */
export function SubagentGroup({ spawns, runId, sessionId, onOpenCard, onToast, onSync }: SubagentGroupProps) {
  const tt = useT(), t = tt.ask.subagents, tc = tt.common;
  const domains = useDomains();
  const { confirm, dialog } = useConfirm();
  const [children, setChildren] = useState<SpawnChild[] | null>(null);
  // `retrying`: a fetch failed and another is scheduled; `gave_up`: polling stopped after repeated failures.
  const [loadError, setLoadError] = useState<"retrying" | "gave_up" | null>(null);
  const [kick, setKick] = useState(0);
  const [manualOpen, setManualOpen] = useState<boolean | null>(null);
  const [stopping, setStopping] = useState<string | null>(null);
  const [expandedText, setExpandedText] = useState<string | null>(null);
  const [now, setNow] = useState(() => Date.now());

  // Rows keep the reply's spawn order; the status endpoint fills in state, times and output.
  const rows = useMemo<Row[]>(() => {
    const byId = new Map((children ?? []).map((c) => [c.proposal_id, c]));
    const out: Row[] = spawns.map((s) => {
      const c = byId.get(s.proposal_id);
      // Stored spawns carry no state: unknown until the first fetch, gone when a fetch no longer lists the card.
      const state: RowState = c?.state ?? (children === null ? "unknown" : "gone");
      return { id: s.proposal_id, domain: c?.domain ?? s.domain, title: c?.title || s.title, state, child: c };
    });
    for (const c of children ?? []) if (!spawns.some((s) => s.proposal_id === c.proposal_id)) out.push({ id: c.proposal_id, domain: c.domain, title: c.title, state: c.state, child: c });
    return out;
  }, [spawns, children]);

  const live = rows.some((r) => r.child && !isTerminalSpawn(r.child.state));
  const anyRunning = rows.some((r) => r.child?.state === "running");
  const open = manualOpen ?? live;

  // Status poll: 5 s while any child is queued / running, slower while waiting for the follow-up, backing off on errors.
  useEffect(() => {
    if (!sessionId || !runId) return;
    let cancelled = false, timer: number | undefined, errors = 0, followupPolls = 0;
    let reported: number | null = null;
    const schedule = (ms: number) => { if (!cancelled) timer = window.setTimeout(() => void tick(), ms); };
    const tick = async () => {
      if (document.visibilityState !== "visible") { schedule(POLL_MS); return; }
      try {
        const res = await fetchChatSpawns(sessionId, runId);
        if (cancelled) return;
        const kids = Array.isArray(res.children) ? res.children : [];
        errors = 0;
        setChildren(kids); setLoadError(null);
        if (!kids.length) return;
        const nowReported = kids.filter((c) => c.followup_at).length;
        const followupStarted = reported !== null && nowReported > reported;
        reported = nowReported;
        const stillLive = kids.some((c) => !isTerminalSpawn(c.state));
        const lastEnd = Math.max(0, ...kids.map((c) => (c.finished_at ? Date.parse(c.finished_at) || 0 : 0)));
        const unreported = nowReported < kids.length && (stillLive || Date.now() - lastEnd < FOLLOWUP_WAIT_WINDOW_MS);
        if (stillLive || unreported || followupStarted) onSync(sessionId, followupStarted);
        if (stillLive) schedule(POLL_MS);
        else if (unreported && followupPolls++ < FOLLOWUP_MAX_POLLS) schedule(FOLLOWUP_POLL_MS);
      } catch {
        if (cancelled) return;
        if (++errors <= ERROR_MAX_POLLS) { setLoadError("retrying"); schedule(Math.min(POLL_MS * 2 ** errors, 60_000)); }
        else setLoadError("gave_up");
      }
    };
    void tick();
    return () => { cancelled = true; if (timer !== undefined) window.clearTimeout(timer); };
  }, [sessionId, runId, kick, onSync]);

  // Running durations tick while the list is visible.
  useEffect(() => {
    if (!anyRunning || !open) return;
    const id = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, [anyRunning, open]);

  const fmtElapsed = (sec: number) => {
    if (sec >= 3600) return t.durationHm(Math.floor(sec / 3600), Math.floor((sec % 3600) / 60));
    const s = Math.floor(sec);
    return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
  };

  const header = useMemo(() => {
    const parts = [t.count(rows.length)];
    if (children === null) return parts.join(" · ");
    const gone = rows.filter((r) => r.state === "gone").length;
    if (live) {
      const running = rows.filter((r) => r.state === "running").length, queued = rows.filter((r) => r.state === "queued").length;
      if (running) parts.push(t.running(running));
      if (queued) parts.push(t.queued(queued));
    } else if (gone === rows.length) {
      parts.push(t.allGone);
    } else {
      const counts = TERMINAL_ORDER.map((s) => [s, rows.filter((r) => r.state === s).length] as const).filter(([, n]) => n > 0);
      if (counts.length === 1 && counts[0][0] === "completed") parts.push(t.allEnded);
      else for (const [s, n] of counts) parts.push(t.stateCount(n, t.state[s]));
    }
    if (gone && gone < rows.length) parts.push(t.goneCount(gone));
    return parts.join(" · ");
  }, [rows, live, children, t]);

  const stop = useCallback(async (row: Row) => {
    const ok = await confirm({ title: t.stopConfirmTitle, description: t.stopConfirmDesc(row.title), confirmText: t.stop, cancelText: tc.cancel, tone: "danger" });
    if (!ok) return;
    setStopping(row.id);
    try {
      await stopAutoCard(row.domain, row.id);
      onToast(t.stopped);
    } catch (err) {
      // It may have started meanwhile (only queued children can be stopped): the refetch shows where it is now.
      onToast(errMsg(err, t.stopFailed), { tone: "error" });
    } finally {
      setStopping(null);
      setKick((k) => k + 1);
    }
  }, [confirm, onToast, t, tc.cancel]);

  if (!rows.length) return null;
  return (
    <div className="rounded-xl border border-stone-200/90 bg-white">
      <button
        type="button" onClick={() => setManualOpen(!open)} aria-expanded={open}
        className="flex w-full items-center gap-2 rounded-xl px-3 py-2 text-left text-xs text-stone-600 transition hover:bg-stone-50"
      >
        <Layers className="h-3.5 w-3.5 shrink-0 text-stone-400" />
        <span className="min-w-0 flex-1 truncate font-medium">{header}</span>
        {loadError === "retrying" && <span className="shrink-0 text-rose-600">{t.loadFailed}</span>}
        <ChevronDown className={cn("h-3.5 w-3.5 shrink-0 text-stone-400 transition-transform", open && "rotate-180")} />
      </button>
      {loadError === "gave_up" && (
        <div className="flex items-center gap-2 border-t border-stone-100 px-3 py-1.5 text-xs text-rose-600">
          <span className="min-w-0 flex-1">{t.loadGaveUp}</span>
          <Button variant="ghost" size="xs" onClick={() => { setLoadError(null); setKick((k) => k + 1); }}>{t.retry}</Button>
        </div>
      )}
      <Collapsible open={open}>
        <ul className="divide-y divide-stone-100 border-t border-stone-100">
          {rows.map((row) => {
            const c = row.child;
            // Elapsed only where it means something: running (ticks) or ended with a finish time (expired never has one).
            const secs = !c ? null
              : c.state === "running" ? secondsBetween(c.started_at, null, now)
              : isTerminalSpawn(c.state) && c.state !== "expired" && c.finished_at ? secondsBetween(c.started_at, c.finished_at) : null;
            const note = (row.state === "not_started" || row.state === "stopped") && c?.reason ? c.reason : c?.latest_text?.trim();
            const textOpen = expandedText === row.id;
            return (
              <li key={row.id} className="space-y-1 px-3 py-2">
                <div className="flex min-w-0 items-center gap-2">
                  <StateDot state={row.state} />
                  <Tooltip content={row.title}>
                    <span className="min-w-0 flex-1 truncate text-sm text-stone-800">{row.title}</span>
                  </Tooltip>
                  <Badge color={domains.colorOf(row.domain)}>{domains.shortOf(row.domain)}</Badge>
                  <span className="shrink-0 text-xs text-stone-500">{rowStateLabel(t, row.state)}</span>
                  {secs !== null && <span className="shrink-0 text-xs tabular-nums text-stone-400">{fmtElapsed(secs)}</span>}
                  {row.state !== "gone" && <span className="flex shrink-0 items-center gap-0.5">
                    <Tooltip content={t.viewTip}>
                      <Button variant="ghost" size="xs" onClick={() => onOpenCard({ domain: row.domain, id: row.id, title: row.title })}>{t.view}</Button>
                    </Tooltip>
                    {c?.state === "queued" && (
                      <Tooltip content={t.stopTip}>
                        <Button variant="danger-ghost" size="xs" loading={stopping === row.id} disabled={stopping !== null} onClick={() => void stop(row)}>{t.stop}</Button>
                      </Tooltip>
                    )}
                  </span>}
                </div>
                {note && (
                  <button
                    type="button" onClick={() => setExpandedText(textOpen ? null : row.id)}
                    className={cn("block w-full pl-4 text-left text-xs leading-relaxed text-stone-500 transition hover:text-stone-700", textOpen ? "whitespace-pre-wrap break-words" : "truncate")}
                  >
                    {note}
                  </button>
                )}
              </li>
            );
          })}
        </ul>
      </Collapsible>
      {dialog}
    </div>
  );
}

/** Terminal-state chip of a reported child (`state` unset: not finished when the report was written). */
export function SpawnStateChip({ state }: { state?: SpawnState }) {
  const t = useT().ask.subagents;
  return <Badge tone={state ? CHIP[state] : "warn"}>{state ? t.state[state] : t.reportPending}</Badge>;
}

/**
 * The stored user side of a follow-up turn: which sub-agents ended (rows open their card), with the server's raw digest
 * on demand. Any child without a terminal state means a partial report (some were still running).
 */
export function SubagentReport({ spawns, digest, clock, hint, runId, onOpenCard }: {
  spawns: SpawnItem[]; digest: string; clock: string; hint?: string | null; runId?: string; onOpenCard: (target: SpawnCardTarget) => void;
}) {
  const tt = useT(), t = tt.ask.subagents;
  const domains = useDomains();
  const [open, setOpen] = useState(false);
  const [rawOpen, setRawOpen] = useState(false);
  const partial = !spawns.length || spawns.some((s) => !isTerminalSpawn(s.state));
  const heading = partial ? t.reportPartial : runId?.startsWith("card:") ? t.reportCardDone : t.reportDone(spawns.length);
  return (
    <div className="space-y-2 rounded-xl border border-border-default bg-subtle px-3.5 py-2.5">
      <button
        type="button" onClick={() => setOpen(!open)} aria-expanded={open} disabled={!spawns.length}
        className="flex w-full items-center gap-2 text-left text-xs text-stone-500"
      >
        <Layers className="h-3.5 w-3.5 shrink-0 text-stone-400" />
        <span className="min-w-0 flex-1 truncate text-sm font-medium text-stone-700">{heading}</span>
        {hint && <span className="shrink-0">{hint}</span>}
        {clock && <span className="shrink-0 tabular-nums">{clock}</span>}
        {spawns.length > 0 && <ChevronDown className={cn("h-3.5 w-3.5 shrink-0 text-stone-400 transition-transform", open && "rotate-180")} />}
      </button>
      <Collapsible open={open}>
        <ul className="space-y-0.5">
          {spawns.map((s) => (
            <li key={s.proposal_id}>
              <button
                type="button" onClick={() => onOpenCard({ domain: s.domain, id: s.proposal_id, title: s.title })}
                className="flex w-full min-w-0 items-center gap-2 rounded-lg px-1.5 py-1 text-left transition hover:bg-stone-100/80"
              >
                <StateDot state={s.state ?? "running"} />
                <span className="min-w-0 flex-1 truncate text-sm text-stone-700" title={s.title}>{s.title}</span>
                <Badge color={domains.colorOf(s.domain)}>{domains.shortOf(s.domain)}</Badge>
                <SpawnStateChip state={s.state} />
              </button>
            </li>
          ))}
        </ul>
      </Collapsible>
      {digest.trim() && (
        <div className="space-y-1">
          <button type="button" onClick={() => setRawOpen(!rawOpen)} className="text-xs font-medium text-stone-500 transition hover:text-stone-800">
            {rawOpen ? t.hideRaw : t.showRaw}
          </button>
          {rawOpen && <pre className="max-h-72 overflow-auto whitespace-pre-wrap break-words rounded-lg bg-white/70 px-2.5 py-2 font-sans text-xs leading-relaxed text-stone-600">{digest}</pre>}
        </div>
      )}
    </div>
  );
}
