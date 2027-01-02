import { useMemo, useRef, useState } from "react";
import { ChevronDown, Layers } from "lucide-react";
import { fetchChatSpawns } from "../../api";
import { useDomains } from "../../domains";
import { useT } from "../../i18n";
import type { SpawnItem, SpawnRow } from "../../types";
import { cn } from "../../utils/cn";
import { usePolling } from "../../utils/usePolling";
import { Badge, Button, Collapsible } from "../ui";
import { ZenoLogo } from "../ZenoLogo";
import { canRetryDispatch, dispatchStatus, isWorking, type TopicStatus } from "./childTopics";
import { isDispatchItem, type LegacyRow } from "./legacyRows";
import { TopicDot, TopicStateText } from "./TopicStatus";
import { useTopicActions } from "./useChildTopics";

const LIVE_POLL_MS = 5000;
/** Everything ended (or waits for the owner) but not every result was reported yet: look for the report, slower. */
const REPORT_POLL_MS = 10_000;
const ERROR_POLL_MS = 20_000;
/** An old, never-reported batch is not waited on at every open. */
const REPORT_WINDOW_MS = 15 * 60_000;
const ERROR_MAX_POLLS = 8;
const STATUS_ORDER: TopicStatus[] = ["running", "queued", "needs_owner", "result", "done", "failed", "stopped", "expired"];

type Phase = "live" | "report" | "error" | "idle" | "gave_up";
const INTERVAL: Record<Phase, number | null> = { live: LIVE_POLL_MS, report: REPORT_POLL_MS, error: ERROR_POLL_MS, idle: null, gave_up: null };

/** Whether to go on asking, from the rows just read. */
function nextPhase(rows: SpawnRow[], now: number): Phase {
  if (rows.some((r) => isWorking(r.state))) return "live";
  const ended = Math.max(0, ...rows.map((r) => Date.parse(r.finished_at ?? "") || 0));
  return rows.some((r) => !r.followup_at) && now - ended < REPORT_WINDOW_MS ? "report" : "idle";
}

export interface SubagentGroupProps {
  spawns: SpawnItem[]; runId?: string; sessionId?: string;
  /** After each status read while not everything is reported (`followupStarted`: a result was just reported). */
  onSync: (sessionId: string, followupStarted: boolean) => void;
}

/** The child topics one reply sent work to, with their live state; a click opens the topic. */
export function SubagentGroup({ spawns, runId, sessionId, onSync }: SubagentGroupProps) {
  const tt = useT(), t = tt.ask.topics;
  const domains = useDomains();
  const { byId, openChild, stop, retry, viewPlan, memberLook } = useTopicActions();
  const [live, setLive] = useState<SpawnRow[] | null>(null);
  const [phase, setPhase] = useState<Phase>("live");
  const [manualOpen, setManualOpen] = useState<boolean | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [now, setNow] = useState(() => Date.now());
  const errorsRef = useRef(0);
  const reportedRef = useRef<number | null>(null);

  // Rows keep the order of the reply; the status endpoint fills in state, times and output. Work that went on in the
  // same topic (a retry, an approved plan) takes the place of what was there before.
  const rows = useMemo(() => {
    const read = new Map((live ?? []).map((r) => [r.dispatch_id, r]));
    const known = spawns.filter(isDispatchItem);
    const extra = (live ?? []).filter((r) => !known.some((s) => s.dispatch_id === r.dispatch_id));
    const latest = new Map([...known, ...extra].map((s) => [s.child_id, s]));
    return [...latest.values()].map((s) => {
      const row = read.get(s.dispatch_id);
      const child = byId.get(s.child_id);
      const member = row?.member ?? s.member;
      return {
        id: s.dispatch_id, childId: s.child_id, domain: row?.domain ?? s.domain, title: member?.name || child?.title || row?.title || s.title, todo: Boolean(row?.todo_id ?? s.todo_id), row, member,
        // Removed from its crew: nobody is left to do it.
        removed: Boolean(member && child && !child.member),
        status: row ? member?.failed ? "failed" : dispatchStatus(row.state, child) : null,
      };
    });
  }, [spawns, live, byId]);

  // The topic list notices a retry or a new state first: start asking again.
  const childSig = rows.map((r) => byId.get(r.childId)?.state ?? "").join(",");
  const childWorking = rows.some((r) => { const c = byId.get(r.childId); return c !== undefined && isWorking(c.state); });
  const interval = phase === "idle" && childWorking ? LIVE_POLL_MS : INTERVAL[phase];
  usePolling(async (signal) => {
    if (!sessionId || !runId) return;
    try {
      const res = await fetchChatSpawns(sessionId, runId, signal);
      if (signal.aborted) return;
      const list = Array.isArray(res.children) ? res.children : [];
      const reported = list.filter((r) => r.followup_at).length;
      const followupStarted = reportedRef.current !== null && reported > reportedRef.current;
      errorsRef.current = 0; reportedRef.current = reported;
      const next = nextPhase(list, Date.now());
      setLive(list); setPhase(next);
      if (next !== "idle" || followupStarted) onSync(sessionId, followupStarted);
    } catch {
      if (!signal.aborted) setPhase(++errorsRef.current > ERROR_MAX_POLLS ? "gave_up" : "error");
    }
  }, sessionId && runId ? interval : null, `${sessionId}:${runId}:${childSig}`);

  const unfinished = rows.some((r) => r.status === "running" || r.status === "queued" || r.status === "needs_owner");
  const open = manualOpen ?? unfinished;
  usePolling(async () => { setNow(Date.now()); }, open && rows.some((r) => r.status === "running") ? 1000 : null);

  const fmtElapsed = (sec: number) => {
    if (sec >= 3600) return t.durationHm(Math.floor(sec / 3600), Math.floor((sec % 3600) / 60));
    const s = Math.floor(sec);
    return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
  };
  const elapsed = (row: SpawnRow | undefined, status: TopicStatus | null): string | null => {
    const from = Date.parse(row?.started_at ?? "");
    const to = status === "running" ? now : Date.parse(row?.finished_at ?? "");
    return Number.isFinite(from) && Number.isFinite(to) ? fmtElapsed(Math.max(0, (to - from) / 1000)) : null;
  };

  const act = async (id: string, action: (id: string) => Promise<boolean>) => {
    setBusy(id);
    await action(id);
    setBusy(null);
    errorsRef.current = 0;
    setPhase("live");
  };

  if (!rows.length) return null;
  const counts = STATUS_ORDER.map((s) => [s, rows.filter((r) => r.status === s).length] as const).filter(([, n]) => n > 0);
  const header = [rows.every((r) => r.member) ? tt.crews.steps(rows.length) : t.count(rows.length), ...counts.map(([s, n]) => t.countState(n, t.state[s]))].join(" · ");
  return (
    <div className="rounded-xl border border-stone-200/90 bg-white">
      <button
        type="button" onClick={() => setManualOpen(!open)} aria-expanded={open}
        className="flex w-full items-center gap-2 rounded-xl px-3 py-2 text-left text-xs text-stone-600 transition hover:bg-stone-50"
      >
        <Layers className="h-3.5 w-3.5 shrink-0 text-stone-400" aria-hidden="true" />
        <span className="min-w-0 flex-1 truncate font-medium">{header}</span>
        {phase === "error" && <span className="shrink-0 text-rose-600">{t.retrying}</span>}
        <ChevronDown className={cn("h-3.5 w-3.5 shrink-0 text-stone-400 transition-transform", open && "rotate-180")} aria-hidden="true" />
      </button>
      {phase === "gave_up" && (
        <div className="flex items-center gap-2 border-t border-stone-100 px-3 py-1.5 text-xs text-rose-600">
          <span className="min-w-0 flex-1">{t.gaveUp}</span>
          <Button variant="ghost" size="xs" onClick={() => { errorsRef.current = 0; setPhase("live"); }}>{t.retry}</Button>
        </div>
      )}
      <Collapsible open={open}>
        <ul className="divide-y divide-stone-100 border-t border-stone-100">
          {rows.map(({ id, childId, domain, title, todo, row, member, removed, status }) => {
            const time = elapsed(row, status);
            const note = row?.reason?.trim() || row?.latest_text?.trim() || row?.message.trim();
            return (
              <li key={id} className="flex min-w-0 items-center gap-2 px-3 py-1.5">
                <button
                  type="button" onClick={() => openChild(childId)} aria-label={t.open(title)}
                  className="flex min-w-0 flex-1 items-center gap-2 rounded-lg py-0.5 text-left focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
                >
                  {member ? <ZenoLogo size={22} look={memberLook(childId, member.id)} animated={false} trackCursor={false} /> : <TopicDot status={status ?? "queued"} />}
                  <span className="min-w-0 flex-1">
                    <span className="flex min-w-0 items-center gap-1.5">
                      <span className="min-w-0 truncate text-sm text-stone-800" title={title}>{title}</span>
                      {todo && <Badge tone="neutral">{t.todoMark}</Badge>}
                    </span>
                    {note && <span className={cn("block truncate text-xs", row?.reason && status !== "stopped" ? "text-rose-700" : "text-stone-500")} title={note}>{note}</span>}
                  </span>
                  {!member && <Badge color={domains.colorOf(domain)}>{domains.shortOf(domain)}</Badge>}
                  {status ? <TopicStateText status={status} text={member?.failed ? tt.crews.notPassed : null} /> : <span className="shrink-0 text-xs text-stone-400">{live === null ? t.unknown : t.gone}</span>}
                  {time && <span className="shrink-0 text-xs tabular-nums text-stone-400">{time}</span>}
                </button>
                {status === "needs_owner" && (
                  <Button variant="secondary" size="xs" onClick={() => viewPlan(childId)} aria-label={`${t.viewPlan} · ${title}`}>{t.viewPlan}</Button>
                )}
                {row && isWorking(row.state) && (
                  <Button variant="danger-ghost" size="xs" loading={busy === id} disabled={busy !== null} onClick={() => void act(id, stop)} aria-label={`${t.stop} · ${title}`}>{t.stop}</Button>
                )}
                {row && !removed && canRetryDispatch(row.state) && !(byId.get(childId) && isWorking(byId.get(childId)!.state)) && (
                  <Button variant="ghost" size="xs" loading={busy === id} disabled={busy !== null} onClick={() => void act(id, retry)} aria-label={`${t.retry} · ${title}`}>{t.retry}</Button>
                )}
              </li>
            );
          })}
        </ul>
      </Collapsible>
    </div>
  );
}

/** The stored user side of a report turn: which child topics it covers, with the server's raw digest on demand. */
export function SubagentReport({ spawns, digest, clock, hint }: { spawns: SpawnItem[]; digest: string; clock: string; hint?: string | null }) {
  const tt = useT(), t = tt.ask.topics;
  const domains = useDomains();
  const { openChild, openOld, memberLook } = useTopicActions();
  const [open, setOpen] = useState(false);
  const [rawOpen, setRawOpen] = useState(false);
  const partial = !spawns.length || spawns.some((s) => !s.state || isWorking(s.state));
  return (
    <div className="space-y-2 rounded-xl border border-border-default bg-subtle px-3.5 py-2.5">
      <button
        type="button" onClick={() => setOpen(!open)} aria-expanded={open} disabled={!spawns.length}
        className="flex w-full items-center gap-2 text-left text-xs text-stone-500"
      >
        <Layers className="h-3.5 w-3.5 shrink-0 text-stone-400" aria-hidden="true" />
        <span className="min-w-0 flex-1 truncate text-sm font-medium text-stone-700">{partial ? t.reportPartial : spawns.every((s) => s.member) ? tt.crews.reportDone(spawns.length) : t.reportDone(spawns.length)}</span>
        {hint && <span className="shrink-0">{hint}</span>}
        {clock && <span className="shrink-0 tabular-nums">{clock}</span>}
        {spawns.length > 0 && <ChevronDown className={cn("h-3.5 w-3.5 shrink-0 text-stone-400 transition-transform", open && "rotate-180")} aria-hidden="true" />}
      </button>
      <Collapsible open={open}>
        <ul className="space-y-0.5">
          {spawns.map((s) => (
            <li key={s.dispatch_id ?? s.proposal_id}>
              <button
                type="button" disabled={!s.child_id && !s.proposal_id}
                onClick={() => { if (s.child_id) openChild(s.child_id); else if (s.proposal_id) openOld(s.domain, s.proposal_id, s.title); }}
                className="flex w-full min-w-0 items-center gap-2 rounded-lg px-1.5 py-1 text-left transition hover:bg-stone-100/80 disabled:hover:bg-transparent"
              >
                {s.member ? <ZenoLogo size={20} look={memberLook(s.child_id ?? "", s.member.id)} animated={false} trackCursor={false} /> : <TopicDot status={s.state ? dispatchStatus(s.state) : "queued"} />}
                <span className="min-w-0 flex-1 truncate text-sm text-stone-700" title={s.title}>{s.title}</span>
                {!s.member && <Badge color={domains.colorOf(s.domain)}>{domains.shortOf(s.domain)}</Badge>}
                {s.state ? <TopicStateText status={s.member?.failed ? "failed" : dispatchStatus(s.state)} text={s.member?.failed ? tt.crews.notPassed : null} /> : <span className="shrink-0 text-xs text-stone-500">{t.reportPending}</span>}
              </button>
            </li>
          ))}
        </ul>
      </Collapsible>
      {digest.trim() && (
        <div className="space-y-1">
          <button type="button" aria-expanded={rawOpen} onClick={() => setRawOpen(!rawOpen)} className="text-xs font-medium text-stone-500 transition hover:text-stone-800">
            {rawOpen ? t.hideRaw : t.showRaw}
          </button>
          {rawOpen && <pre className="max-h-72 overflow-auto whitespace-pre-wrap break-words rounded-lg bg-white/70 px-2.5 py-2 font-sans text-xs leading-relaxed text-stone-600">{digest}</pre>}
        </div>
      )}
    </div>
  );
}

/** Work that messages from before child topics existed handed out: read-only, a click opens its session. */
export function OldTaskRows({ rows }: { rows: LegacyRow[] }) {
  const t = useT().ask.topics;
  const domains = useDomains();
  const { openOld } = useTopicActions();
  return (
    <ul className="divide-y divide-stone-100 rounded-xl border border-stone-200/90 bg-white">
      {rows.map((r) => (
        <li key={r.id}>
          <button
            type="button" onClick={() => openOld(r.domain, r.id, r.title)} aria-label={t.openOld(r.title)}
            className="flex w-full min-w-0 items-center gap-2 rounded-xl px-3 py-2 text-left transition hover:bg-stone-50"
          >
            <span className="shrink-0 text-xs text-stone-400">{t.oldTask}</span>
            <span className="min-w-0 flex-1 truncate text-sm text-stone-700" title={r.title}>{r.title}</span>
            <Badge color={domains.colorOf(r.domain)}>{domains.shortOf(r.domain)}</Badge>
            {r.status && <TopicStateText status={r.status} />}
          </button>
        </li>
      ))}
    </ul>
  );
}
