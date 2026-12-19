import { useCallback, useEffect, useMemo, useState, type RefObject } from "react";
import { motion } from "motion/react";
import { AlarmClock, ArrowUpRight, CalendarClock, Check, GitMerge } from "lucide-react";
import { fetchProposals } from "../../api";
import { domainBadgeInfo, useDomains, type OpenMessageFn } from "../../domains";
import type { ActionProposal, DomainId, DomainRepo, MergeHint, OverviewResponse, TodoItem } from "../../types";
import { useT } from "../../i18n";
import { useDomainRepos } from "../../utils/common";
import {
  buildDetailSections, cleanTodoTitle, mergeHintFor, parseBackgroundTimeline,
  type Segment, type TodoEntity,
} from "../../utils/cockpit";
import { FAST_EASE } from "../../utils/motion";
import { renderInlineRich, stripMarkdownToPlain } from "../../utils/richText";
import { isMacPlatform, shortcutHint } from "../../utils/shortcuts";
import { formatWhen } from "../../utils/todoMeta";
import type { ToastFn } from "../../utils/useTodoActions";
import { DetailTopBar, SourceEvidence } from "../DetailPane";
import { AwaitingDeliveryActions } from "../AwaitingDelivery";
import { DueBadge, TodoActionsMenu } from "../TodoBits";
import { ZenoLogo } from "../ZenoLogo";
import { Badge, Button, Tooltip } from "../ui";
import { TodoDraftSection } from "./TodoDraftSection";
import { TodoAdeTimeline } from "./TodoAdeTimeline";
import { TodoAdeComposer, type TodoAdeComposerHandle } from "./TodoAdeComposer";

const SINGLE_TIME_PREFIX_RE = /^((?:(?:20\d{2}-)?\d{1,2}-\d{1,2}\s+)?\d{1,2}:\d{2}(?:\s*[–-]\s*\d{1,2}:\d{2})?)\s+(.+)$/;
const WORKBENCH_NOTE_RE = /^[-*•]?\s*(?:工作台进展\s*[（(]|Workbench\s*\()/i; // i18n-ignore: matches backend todos.rs WORKBENCH_PREFIXES

/** Best keyword match among the domain's repos (null ⇒ let the backend match across domains, else a session folder). */
function matchTaskRepo(plainTitle: string, detailLines: string[], linkUrls: string[], repos: DomainRepo[]): DomainRepo | null {
  const existing = repos.filter((r) => r.exists);
  if (!existing.length) return null;
  const hay = `${plainTitle}\n${detailLines.join("\n")}\n${linkUrls.join("\n")}`.toLowerCase();
  let bestScore = 0; let bestRepo: DomainRepo | null = null;
  for (const r of existing) {
    let score = r.name.length >= 2 && hay.includes(r.name.toLowerCase()) ? 10 : 0;
    if (r.cnb_repo) {
      const cnbL = r.cnb_repo.toLowerCase();
      if (hay.includes(cnbL)) score += 15;
      else { const tail = cnbL.split("/").pop() ?? ""; if (tail.length >= 3 && hay.includes(tail)) score += 8; }
    }
    for (const kw of r.keywords ?? []) { const kwL = kw.trim().toLowerCase(); if (kwL.length >= 2 && hay.includes(kwL)) score += 5; }
    if (score > bestScore) { bestScore = score; bestRepo = r; }
  }
  return bestRepo;
}

const mergeTime = (iso?: string) => {
  const d = iso ? new Date(iso) : null;
  if (!d || Number.isNaN(d.getTime())) return "";
  const p2 = (n: number) => String(n).padStart(2, "0");
  return `${p2(d.getMonth() + 1)}-${p2(d.getDate())} ${p2(d.getHours())}:${p2(d.getMinutes())}`;
};

/** Local merge watch result: suggests closing, never closes the todo or sends anything by itself. */
function MergeHintCard({ hint }: { hint: MergeHint }) {
  const td = useT().todos.detail;
  return (
    <div className="rounded-xl border border-emerald-200/70 bg-gradient-to-br from-emerald-50/60 via-emerald-50/30 to-white px-4 py-3">
      <div className="inline-flex items-center gap-1.5 text-xs font-semibold tracking-wide text-emerald-700">
        <GitMerge className="h-3.5 w-3.5 shrink-0" />
        <span>{hint.all_merged ? td.allMerged : td.partlyMerged(hint.merged_count, hint.total_count)}</span>
      </div>
      <ul className="mt-1.5 space-y-1.5">
        {hint.commits.map((c) => {
          const when = mergeTime(c.merged_at);
          const via = [td.mergedInto(c.target || hint.target), when, c.squash ? "squash" : "", c.merge_subject ?? ""].filter(Boolean).join(" · ");
          return (
            <li key={`${c.repo}@${c.sha}`} className="flex items-start gap-2 text-xs leading-[1.55]">
              <span className={`mt-[1px] shrink-0 ${c.merged ? "text-emerald-600" : "text-stone-300"}`}>
                {c.merged ? <Check className="h-3.5 w-3.5 stroke-[2.5]" /> : <span className="inline-block h-3.5 w-3.5 text-center leading-[14px]">·</span>}
              </span>
              <div className="min-w-0 flex-1">
                <div className="break-words text-stone-800">
                  <span className="text-stone-500">{c.repo}</span>
                  <span className="text-stone-300"> · </span>
                  <span className="font-mono text-stone-500">{c.sha}</span>
                  <span className="text-stone-300"> · </span>
                  {c.subject}
                </div>
                <div className={`break-words ${c.merged ? "text-emerald-700/80" : "text-stone-400"}`}>
                  {c.merged ? via : td.notMerged(c.target || hint.target)}
                </div>
              </div>
            </li>
          );
        })}
      </ul>
      {(hint.unresolved ?? 0) > 0 && <p className="mt-1.5 text-xs text-amber-700">{td.unresolved(hint.unresolved ?? 0)}</p>}
      <p className="mt-2 border-t border-emerald-200/50 pt-2 text-xs leading-relaxed text-stone-500">{td.mergeNote}</p>
    </div>
  );
}

export interface TodoWorkbenchPaneProps {
  entity: TodoEntity;
  now: Date;
  data: OverviewResponse;
  detailRef: RefObject<HTMLDivElement | null>;
  composerRef?: RefObject<TodoAdeComposerHandle | null>;
  segment?: Segment;
  busyTodo?: boolean;
  canStepPrev?: boolean;
  canStepNext?: boolean;
  onStepSelect?: (dir: -1 | 1) => void;
  onToggleTodo?: (t: TodoItem) => void;
  onSnoozeTodo?: (t: TodoItem, snooze: string | null) => void;
  onDueTodo?: (t: TodoItem, due: string | null) => void;
  onOpenMessage: OpenMessageFn;
  onChanged?: () => void;
  onToast?: ToastFn;
  onClose?: () => void;
}

export function TodoWorkbenchPane({
  entity,
  now,
  data,
  detailRef,
  composerRef,
  segment = "queue",
  busyTodo = false,
  canStepPrev,
  canStepNext,
  onStepSelect,
  onToggleTodo,
  onSnoozeTodo,
  onDueTodo,
  onOpenMessage,
  onChanged,
  onToast,
  onClose,
}: TodoWorkbenchPaneProps) {
  const todo = entity.todo;
  const domain: DomainId = todo.domain;
  const onMsg = useCallback((id: string) => onOpenMessage(domain, id), [domain, onOpenMessage]);
  const { repos: domainRepos } = useDomainRepos(domain);

  const [proposals, setProposals] = useState<ActionProposal[]>([]);
  const [loadedEntityKey, setLoadedEntityKey] = useState("");
  const [sessionRunning, setSessionRunning] = useState(false);
  const [reloadSignal, setReloadSignal] = useState(0);
  const [draftRefreshNonce, setDraftRefreshNonce] = useState(0);
  const [hasActiveDraft, setHasActiveDraft] = useState(false);
  const proposalsLoaded = loadedEntityKey === entity.key;

  useEffect(() => {
    setProposals([]);
    setSessionRunning(false);
    setReloadSignal(0);
    setDraftRefreshNonce(0);
    setHasActiveDraft(false);
  }, [entity.key]);

  const loadProposals = useCallback(async () => {
    if (!domain || !todo.id) return;
    try {
      const res = await fetchProposals({ domain, todoId: todo.id });
      setProposals((res.proposals ?? []).filter((p) => p.status !== "rejected" && p.status !== "expired"));
    } catch {
      // Non-blocking
    }
  }, [domain, todo.id]);

  useEffect(() => {
    let cancelled = false;
    const key = entity.key;
    void fetchProposals({ domain, todoId: todo.id })
      .then((res) => {
        if (!cancelled) {
          setProposals((res.proposals ?? []).filter((p) => p.status !== "rejected" && p.status !== "expired"));
        }
      })
      .catch(() => {})
      .finally(() => {
        if (!cancelled) setLoadedEntityKey(key);
      });
    return () => { cancelled = true; };
  }, [domain, todo.id, entity.key, data.generated_at]);

  const adeProposals = useMemo(() => {
    return proposals
      .filter((p) => p.status === "executing" || p.status === "executed" || p.status === "failed")
      .slice()
      .sort((a, b) => a.created_at.localeCompare(b.created_at));
  }, [proposals]);
  const latestAdeProposal = useMemo(() => {
    if (!adeProposals.length) return null;
    return adeProposals
      .slice()
      .sort((a, b) => (b.updated_at || b.created_at).localeCompare(a.updated_at || a.created_at))[0] ?? null;
  }, [adeProposals]);

  const displayDetails = useMemo(() => {
    if (adeProposals.length === 0 && !hasActiveDraft) return todo.details;
    return todo.details.filter((line) => !WORKBENCH_NOTE_RE.test(line.trim()));
  }, [todo.details, adeProposals.length, hasActiveDraft]);

  const mergeHint = useMemo(() => mergeHintFor(data, todo), [data, todo]);
  const sections = useMemo(() => buildDetailSections(displayDetails), [displayDetails]);
  const sourceIds = useMemo(() => Array.from(new Set(todo.source_ids ?? [])), [todo.source_ids]);
  const domains = useDomains();
  const tt = useT().todos;
  const ts = tt.status;
  const td = tt.detail;

  const titleRaw = cleanTodoTitle(todo.text);
  const plainTitle = stripMarkdownToPlain(titleRaw);
  const cleanSources = useMemo(() => sections.sources.map(stripMarkdownToPlain).filter(Boolean), [sections.sources]);
  const parsedBg = useMemo(() => parseBackgroundTimeline(sections.background), [sections.background]);
  const matchedRepo = useMemo(
    () => matchTaskRepo(plainTitle, todo.details, sections.links.map((l) => l.url), domainRepos),
    [plainTitle, todo.details, sections.links, domainRepos],
  );

  const effectiveRunning = sessionRunning || Boolean(
    latestAdeProposal && (latestAdeProposal.status === "executing" || latestAdeProposal.session_active),
  );

  const [statusText, statusBadgeCls] = todo.rejected
    ? [ts.rejected, "border border-rose-200/80 bg-rose-50 text-rose-700"]
    : todo.done
      ? [ts.done, "border border-emerald-200/80 bg-emerald-50 text-emerald-700"]
      : effectiveRunning
        ? [ts.sessionRunning, "border border-sky-200/80 bg-sky-50 text-sky-700"]
        : todo.section_key === "active"
          ? [ts.active, "border border-emerald-200/80 bg-emerald-50 text-emerald-700"]
          : [ts.todo, "bg-stone-100 text-stone-600"];

  const handleTurnSettled = useCallback(() => {
    setDraftRefreshNonce((n) => n + 1);
    void loadProposals();
    onChanged?.();
  }, [loadProposals, onChanged]);

  const handleComposerSent = useCallback((nextProposal: ActionProposal, mode: "started" | "followup", todoMoved?: boolean) => {
    setProposals((prev) => [nextProposal, ...prev.filter((p) => p.id !== nextProposal.id && p.status !== "pending_approval")]);
    setSessionRunning(true);
    setReloadSignal((n) => n + 1);
    if (todoMoved || mode === "started") onChanged?.();
  }, [onChanged]);

  const singleProseMatch = parsedBg.mode === "prose" && parsedBg.paragraphs.length === 1
    ? parsedBg.paragraphs[0].match(SINGLE_TIME_PREFIX_RE)
    : null;
  const hasBriefing = parsedBg.mode === "timeline" ? parsedBg.entries.length > 0 : parsedBg.paragraphs.length > 0;

  const isMac = isMacPlatform(window.zenoDesktop?.platform);

  const topActions = todo.awaiting_confirmation && !todo.done && onToggleTodo ? (
    <AwaitingDeliveryActions
      todo={todo}
      busy={busyTodo}
      onConfirm={onToggleTodo}
      onToast={onToast}
      onChanged={onChanged}
    />
  ) : onToggleTodo ? (
    <>
      <Tooltip content={todo.done ? td.restoreTodo : td.markDone} shortcut={shortcutHint("toggleDone", isMac)}>
        <Button variant={todo.done ? "secondary" : "primary"} size="sm" disabled={busyTodo} onClick={() => onToggleTodo(todo)}>
          <Check className="h-3.5 w-3.5" />
          {todo.done ? td.restoreTodo : td.markDoneShort}
        </Button>
      </Tooltip>
      {!todo.done && onSnoozeTodo && onDueTodo && (
        <>
          <TodoActionsMenu
            item={todo}
            variant="icon"
            only="snooze"
            busy={busyTodo}
            onSetDue={onDueTodo}
            onSetSnooze={onSnoozeTodo}
            label={<AlarmClock className="h-3.5 w-3.5" />}
          />
          <TodoActionsMenu
            item={todo}
            variant="icon"
            only="due"
            busy={busyTodo}
            onSetDue={onDueTodo}
            onSetSnooze={onSnoozeTodo}
            label={<CalendarClock className="h-3.5 w-3.5" />}
          />
        </>
      )}
      {segment === "snoozed" && todo.snooze && onSnoozeTodo && (
        <Button variant="ghost" size="xs" disabled={busyTodo} onClick={() => onSnoozeTodo(todo, null)}>
          {td.unsnooze}
        </Button>
      )}
    </>
  ) : null;

  return (
    <>
      <DetailTopBar
        dInfo={domainBadgeInfo(domains, domain)}
        priority={todo.priority || ""}
        statusText={statusText}
        statusBadgeCls={statusBadgeCls}
        extraBadges={
          <>
            <DueBadge item={todo} />
            {todo.snooze && (
              <Badge tone="neutral">
                <AlarmClock className="h-3 w-3" />
                {tt.cockpit.wakeAt(formatWhen(todo.snooze, true, now))}
              </Badge>
            )}
          </>
        }
        canStepPrev={canStepPrev}
        canStepNext={canStepNext}
        onStepSelect={onStepSelect}
        actions={topActions}
        onClose={onClose}
      />

      <div ref={detailRef} tabIndex={-1} className="beautiful-ui min-h-0 flex-1 overflow-y-auto px-6 py-6 focus-visible:outline-none sm:px-8 sm:py-7">
        <motion.div
          key={entity.key}
          initial={{ opacity: 0, y: 5 }}
          animate={{ opacity: 1, y: 0 }}
          transition={FAST_EASE}
          className="mx-auto max-w-[680px] space-y-5"
        >
          <h2 className="text-xl font-bold leading-[1.35] tracking-[-0.02em] text-ink">
            {renderInlineRich(titleRaw, onMsg)}
          </h2>

          {mergeHint && mergeHint.commits.length > 0 && <MergeHintCard hint={mergeHint} />}

          {sections.links.length > 0 && (
            <div className="flex flex-wrap gap-1.5">
              {sections.links.map((u) => (
                <Tooltip key={u.url} content={u.url}>
                  <a
                    href={u.url}
                    target="_blank"
                    rel="noreferrer"
                    className="inline-flex max-w-full items-center gap-1 rounded-lg border border-line bg-inset px-2.5 py-1 text-xs font-medium text-ink-2 transition hover:bg-hover hover:text-ink"
                  >
                    <span className="truncate">{u.label}</span>
                    <ArrowUpRight className="h-3 w-3 shrink-0 text-ink-3" />
                  </a>
                </Tooltip>
              ))}
            </div>
          )}

          {sourceIds.length > 0 && (
            <SourceEvidence
              domain={domain}
              sourceIds={sourceIds}
              cleanSources={cleanSources}
            />
          )}

          {hasBriefing && (
            <article className="flex items-start gap-2.5 sm:gap-3">
              <div className="shrink-0 pt-0.5">
                <ZenoLogo size={28} trackCursor={false} />
              </div>
              <div className="min-w-0 flex-1 space-y-2.5 rounded-2xl rounded-tl-sm border border-line bg-page px-4 py-3">
                {parsedBg.mode === "timeline" ? (
                  <ol className="space-y-0">
                    {parsedBg.entries.map((entry, idx) => (
                      <li key={idx} className="relative flex gap-3 pb-2.5 last:pb-0">
                        {idx < parsedBg.entries.length - 1 && (
                          <span aria-hidden="true" className="absolute top-[13px] bottom-0 left-[5px] w-px bg-line-strong" />
                        )}
                        <span
                          aria-hidden="true"
                          className={`relative mt-[7px] h-[11px] w-[11px] shrink-0 rounded-full border-2 border-surface ${
                            entry.emphasis ? "bg-brand" : "bg-stone-300"
                          }`}
                        />
                        <div className="min-w-0 flex-1 space-y-0.5">
                          {entry.time && (
                            <div className={`text-xs tabular-nums leading-none ${entry.emphasis ? "font-semibold text-accent-ink" : "text-ink-3"}`}>
                              {entry.time}
                            </div>
                          )}
                          <p className={`text-sm leading-[1.68] break-words ${entry.emphasis ? "font-medium text-ink" : "text-ink-2"}`}>
                            {renderInlineRich(entry.body, onMsg)}
                          </p>
                        </div>
                      </li>
                    ))}
                  </ol>
                ) : parsedBg.paragraphs.length === 1 ? (
                  <p className="text-sm leading-[1.7] text-ink break-words">
                    {singleProseMatch && (
                      <span className="mr-2 font-mono text-xs tabular-nums text-ink-3">{singleProseMatch[1]}</span>
                    )}
                    {renderInlineRich(singleProseMatch ? singleProseMatch[2] : parsedBg.paragraphs[0], onMsg)}
                  </p>
                ) : parsedBg.paragraphs.length > 1 ? (
                  <ul className="space-y-1.5 text-sm leading-[1.7] text-ink">
                    {parsedBg.paragraphs.map((b, i) => (
                      <li key={i} className="flex items-start gap-2.5">
                        <span className="mt-[9px] h-1.5 w-1.5 shrink-0 rounded-full bg-stone-300" aria-hidden="true" />
                        <span className="min-w-0 break-words">{renderInlineRich(b, onMsg)}</span>
                      </li>
                    ))}
                  </ul>
                ) : null}
              </div>
            </article>
          )}

          {sourceIds.length === 0 && cleanSources.length > 0 && (
            <SourceEvidence
              domain={domain}
              sourceIds={sourceIds}
              cleanSources={cleanSources}
            />
          )}

          {adeProposals.length > 0 && (
            <TodoAdeTimeline
              domain={domain}
              proposals={adeProposals}
              reloadSignal={reloadSignal}
              onMessageId={onMsg}
              onActiveChange={setSessionRunning}
              onTurnSettled={handleTurnSettled}
              onToast={onToast}
            />
          )}

          <TodoDraftSection
            domain={domain}
            todoId={todo.id}
            todoDone={Boolean(todo.done)}
            refreshNonce={draftRefreshNonce}
            showAvatar={!hasBriefing && adeProposals.length === 0}
            onHasDraftChange={setHasActiveDraft}
            onCompleteTodo={onToggleTodo ? () => onToggleTodo(todo) : undefined}
            onChanged={onChanged}
            onToast={onToast}
          />
        </motion.div>
      </div>

      <TodoAdeComposer
        ref={composerRef}
        domain={domain}
        todoId={todo.id}
        repos={domainRepos}
        matchedRepo={matchedRepo}
        activeProposal={latestAdeProposal}
        proposalsLoaded={proposalsLoaded}
        sessionRunning={effectiveRunning}
        onSent={handleComposerSent}
        onToast={onToast}
      />
    </>
  );
}
