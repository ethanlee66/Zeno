import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type RefObject } from "react";
import { AnimatePresence, motion } from "motion/react";
import { AlarmClock, ArrowDownToLine, ArrowUpRight, CalendarClock, Check, ChevronDown, GitMerge } from "lucide-react";
import { updateOutboxDraft, upsertTodoOutboxDraft } from "../../api";
import type { OpenMessageFn } from "../../domains";
import type { DomainId, Draft, MergeHint, OverviewResponse, TodoItem } from "../../types";
import { useT } from "../../i18n";
import { errMsg, useDomainRepos } from "../../utils/common";
import {
  buildDetailSections, cleanTodoTitle, mergeHintFor, parseBackgroundTimeline,
  type Segment, type TodoEntity,
} from "../../utils/cockpit";
import { FAST_EASE, SPRING_POP } from "../../utils/motion";
import { dismissHandoff, markReplySeen, restoreHandoff, useDocumentVisible, useReplySeen } from "../../utils/replySeen";
import { namedRepo } from "../../utils/repoMatch";
import { renderInlineRich, stripMarkdownToPlain } from "../../utils/richText";
import { isMacPlatform, shortcutHint } from "../../utils/shortcuts";
import { agentPhase } from "../../utils/todoMeta";
import type { ToastFn } from "../../utils/useTodoActions";
import { QuestionPanel } from "../ask/QuestionPanel";
import type { PlanTopic } from "../ask/usePlanApproval";
import { usePlanDock } from "../ask/usePlanDock";
import { ChangesButton, ChangesRow } from "../changes/ChangesParts";
import { useCodeChanges } from "../changes/useCodeChanges";
import { DetailTopBar, SourceEvidence } from "../DetailPane";
import {
  SessionComposer, SessionQueuedMessages, useAgentSession, ZenoSessionThread,
  type AgentSessionHandle,
} from "../session";
import { TodoActionsMenu } from "../TodoBits";
import { TagChip } from "../TodayQueueParts";
import { ZenoLogo } from "../ZenoLogo";
import { Button, Tooltip } from "../ui";
import { TodoDraftSection, type TodoDraftSectionHandle } from "./TodoDraftSection";
import { todoResults, TodoResultsPanel, TodoResultsToggle } from "./TodoResultsPanel";

const SINGLE_TIME_PREFIX_RE = /^((?:(?:20\d{2}-)?\d{1,2}-\d{1,2}\s+)?\d{1,2}:\d{2}(?:\s*[–-]\s*\d{1,2}:\d{2})?)\s+(.+)$/;
const WORKBENCH_NOTE_RE = /^[-*•]?\s*(?:工作台进展\s*[（(]|Workbench\s*\()/i; // i18n-ignore: matches backend todos.rs WORKBENCH_PREFIXES

const mergeTime = (iso?: string) => {
  const d = iso ? new Date(iso) : null;
  if (!d || Number.isNaN(d.getTime())) return "";
  const p2 = (n: number) => String(n).padStart(2, "0");
  return `${p2(d.getMonth() + 1)}-${p2(d.getDate())} ${p2(d.getHours())}:${p2(d.getMinutes())}`;
};

/** Local merge watch result: suggests closing, never closes the todo or sends anything by itself. */
function MergeHintCard({ hint, busy, onDone }: { hint: MergeHint; busy?: boolean; onDone?: () => void }) {
  const td = useT().todos.detail;
  return (
    <div className="rounded-xl border border-emerald-200/70 bg-gradient-to-br from-emerald-50/60 via-emerald-50/30 to-white px-4 py-3">
      <div className="flex min-h-7 items-center justify-between gap-2">
        <span className="inline-flex items-center gap-1.5 text-xs font-semibold tracking-wide text-emerald-700">
          <GitMerge className="h-3.5 w-3.5 shrink-0" />
          <span>{hint.all_merged ? td.allMerged : td.partlyMerged(hint.merged_count, hint.total_count)}</span>
        </span>
        {hint.all_merged && onDone && (
          <Button variant="secondary" size="xs" disabled={busy} onClick={onDone}>
            <Check className="h-3 w-3" />
            {td.markDoneShort}
          </Button>
        )}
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
    </div>
  );
}

export interface TodoWorkbenchPaneProps {
  entity: TodoEntity;
  data: OverviewResponse;
  detailRef: RefObject<HTMLDivElement | null>;
  composerRef?: RefObject<AgentSessionHandle | null>;
  draftRef?: RefObject<TodoDraftSectionHandle | null>;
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
  onToast: ToastFn;
  onClose?: () => void;
}

export function TodoWorkbenchPane({
  entity,
  data,
  detailRef,
  composerRef,
  draftRef,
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

  const localDraftRef = useRef<TodoDraftSectionHandle | null>(null);
  const resolvedDraftRef = draftRef ?? localDraftRef;
  const contentRef = useRef<HTMLDivElement | null>(null);
  const nearBottomRef = useRef(true);
  const pictureLoadedAtRef = useRef(-Infinity);
  // Set on opening a to-do, until the owner scrolls, clicks or types in it: the session loads in several steps.
  const openingRef = useRef(true);
  const [showScrollBottom, setShowScrollBottom] = useState(false);
  const [draftRefreshNonce, setDraftRefreshNonce] = useState(0);
  const [draft, setDraft] = useState<Draft | null>(null);
  const hasActiveDraft = draft !== null;
  const [resultsOpen, setResultsOpen] = useState(false);
  const revealResults = useCallback(() => setResultsOpen(true), []);

  useEffect(() => {
    setDraftRefreshNonce(0);
    setDraft(null);
    setResultsOpen(false);
    nearBottomRef.current = true;
    setShowScrollBottom(false);
  }, [entity.key]);

  const wbSummary = data.todo_workbenches?.[domain]?.[todo.id];
  const workbenchProposalSig = wbSummary
    ? `${wbSummary.proposal_id ?? ""}|${wbSummary.proposal_status ?? ""}|${wbSummary.session_id ?? ""}|${wbSummary.session_status ?? ""}|${wbSummary.finished_at ?? ""}`
    : "";
  useReplySeen();
  const docVisible = useDocumentVisible();
  useEffect(() => {
    if (docVisible) markReplySeen({ domain, id: todo.id }, wbSummary);
  }, [docVisible, domain, todo.id, wbSummary]);

  const titleRaw = cleanTodoTitle(todo.text_untagged ?? todo.text);
  // Keeps the tags (a `#repo-name` tag may name the repository).
  const plainTitle = stripMarkdownToPlain(cleanTodoTitle(todo.text));
  const rawSections = useMemo(() => buildDetailSections(todo.details), [todo.details]);
  const matchedRepo = useMemo(
    () => namedRepo([plainTitle, ...todo.details, ...rawSections.links.map((l) => l.url)].join("\n"), domainRepos),
    [plainTitle, todo.details, rawSections.links, domainRepos],
  );

  const bumpDraftRefresh = useCallback(() => {
    setDraftRefreshNonce((n) => n + 1);
  }, []);

  const session = useAgentSession({
    domain,
    todoId: todo.id,
    entityKey: entity.key,
    workbenchProposalSig,
    repos: domainRepos,
    matchedRepo,
    onChanged,
    onTurnSettledExtra: bumpDraftRefresh,
    onToast,
  });

  const planned = session.activeProposal?.receipt?.design_phase === "design_ready" && !session.effectiveRunning ? session.activeProposal : null;
  const plannedId = planned?.id;
  const plan = useMemo<PlanTopic | null>(
    () => (plannedId ? { id: plannedId, title: plainTitle, domain, proposalId: plannedId } : null),
    [domain, plainTitle, plannedId],
  );
  const onPlanAnswered = useCallback(() => { session.handleTurnSettled(); }, [session.handleTurnSettled]);
  const { dock, controller, placeholder } = usePlanDock({ session, plan, onAnswered: onPlanAnswered, onToast });
  const changes = useCodeChanges({ scope: { domain, todoId: todo.id }, title: plainTitle, session, onToast });

  const results = useMemo(() => todoResults(session.sessionProposals, draft), [session.sessionProposals, draft]);
  /** False when the panel was not on screen, so Esc can go on to close the to-do. */
  function closeResults(): boolean {
    if (!resultsOpen || !results.version) return false;
    setResultsOpen(false);
    return true;
  }

  const displayDetails = useMemo(() => {
    if (session.sessionProposals.length === 0 && !hasActiveDraft) return todo.details;
    return todo.details.filter((line) => !WORKBENCH_NOTE_RE.test(line.trim()));
  }, [todo.details, session.sessionProposals.length, hasActiveDraft]);

  const mergeHint = useMemo(() => mergeHintFor(data, todo), [data, todo]);
  const sections = useMemo(() => buildDetailSections(displayDetails), [displayDetails]);
  const sourceIds = useMemo(() => Array.from(new Set(todo.source_ids ?? [])), [todo.source_ids]);
  const tAll = useT();
  const tt = tAll.todos;
  const td = tt.detail;
  const scrollBottomLabel = tAll.ask.scrollBottom;

  const hasSessionTurns = session.sessionProposals.length > 0;
  const handleDetailScroll = useCallback(() => {
    const el = detailRef.current;
    if (!el) return;
    const near = el.scrollHeight - el.scrollTop - el.clientHeight < 72;
    nearBottomRef.current = near;
    setShowScrollBottom(hasSessionTurns && !near && el.scrollHeight > el.clientHeight + 80);
  }, [detailRef, hasSessionTurns]);

  const scrollDetailToBottom = useCallback((behavior: ScrollBehavior = "smooth") => {
    const el = detailRef.current;
    if (!el) return;
    nearBottomRef.current = true;
    setShowScrollBottom(false);
    el.scrollTo({ top: el.scrollHeight, behavior });
  }, [detailRef]);

  /** The line about the changes comes after the turn has ended: keep it in view when the owner is at the bottom. */
  const keepAtBottom = useCallback((el: HTMLElement | null) => {
    if (el && nearBottomRef.current) scrollDetailToBottom("auto");
  }, [scrollDetailToBottom]);

  // A to-do without a session opens at its title; one with a session opens at the latest message.
  useLayoutEffect(() => {
    openingRef.current = true;
    if (detailRef.current) detailRef.current.scrollTop = 0;
  }, [detailRef, entity.key]);

  const turnsLoaded = session.proposalsLoaded && hasSessionTurns;
  useEffect(() => {
    if (!turnsLoaded) return;
    const el = detailRef.current;
    const content = contentRef.current;
    if (!el || !content || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(() => {
      // A picture of the last reply may load after the turn has ended and grow to its own height.
      const growing = session.effectiveRunning || performance.now() - pictureLoadedAtRef.current < 300;
      if (openingRef.current || (growing && nearBottomRef.current)) el.scrollTop = el.scrollHeight;
    });
    ro.observe(content);
    ro.observe(el);
    return () => ro.disconnect();
  }, [detailRef, entity.key, turnsLoaded, session.effectiveRunning]);

  const endOpening = () => { openingRef.current = false; };

  const cleanSources = useMemo(() => sections.sources.map(stripMarkdownToPlain).filter(Boolean), [sections.sources]);
  const parsedBg = useMemo(() => parseBackgroundTimeline(sections.background), [sections.background]);

  const entityKeyRef = useRef(entity.key);
  entityKeyRef.current = entity.key;

  const handleApplyDraftFromTurn = useCallback(async (draftText: string) => {
    const clean = draftText.trim();
    if (!clean) return;
    const key = entityKeyRef.current;
    const show = (draft: Draft) => {
      if (entityKeyRef.current === key) resolvedDraftRef.current?.adopt(draft);
      onChanged?.();
    };
    try {
      const replaced = (await resolvedDraftRef.current?.settledOpenText())?.trim() ?? "";
      const { draft } = await upsertTodoOutboxDraft({ domain, todo_id: todo.id, text: clean });
      show(draft);
      onToast(tt.workbench.filledDraftToast, replaced && replaced !== clean ? {
        action: {
          label: tt.undo,
          run: () => {
            void updateOutboxDraft({ id: draft.id, text: replaced })
              .then((res) => show(res.draft))
              .catch((err) => onToast(errMsg(err, tt.workbench.fillDraftFailed), { tone: "error" }));
          },
        },
      } : undefined);
      window.setTimeout(() => {
        if (entityKeyRef.current === key) resolvedDraftRef.current?.focusDraft();
      }, 60);
    } catch (err) {
      if (entityKeyRef.current === key) onToast(errMsg(err, tt.workbench.fillDraftFailed), { tone: "error" });
    }
  }, [domain, onChanged, onToast, resolvedDraftRef, todo.id, tt.undo, tt.workbench]);

  const singleProseMatch = parsedBg.mode === "prose" && parsedBg.paragraphs.length === 1
    ? parsedBg.paragraphs[0].match(SINGLE_TIME_PREFIX_RE)
    : null;
  const hasBriefing = parsedBg.mode === "timeline" ? parsedBg.entries.length > 0 : parsedBg.paragraphs.length > 0;

  const isMac = isMacPlatform(window.zenoDesktop?.platform);
  const inHandoff = segment === "queue" && !todo.done && agentPhase(todo, wbSummary) === "finished";
  const handleMoveToTodos = () => {
    const prevToken = dismissHandoff({ domain, id: todo.id }, wbSummary);
    onToast(td.movedToTodos, {
      action: {
        label: tt.undo,
        run: () => {
          restoreHandoff({ domain, id: todo.id }, prevToken);
          onToast(tt.undone);
        },
      },
    });
  };

  const topActions = onToggleTodo ? (
    <>
      {inHandoff && (
        <Tooltip content={td.moveToTodosTip}>
          <Button variant="secondary" size="sm" disabled={busyTodo} onClick={handleMoveToTodos}>
            <ArrowDownToLine className="h-3.5 w-3.5" />
            {td.moveToTodos}
          </Button>
        </Tooltip>
      )}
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
        canStepPrev={canStepPrev}
        canStepNext={canStepNext}
        onStepSelect={onStepSelect}
        actions={
          <>
            <ChangesButton changes={changes} />
            <TodoResultsToggle entityKey={entity.key} results={results} open={resultsOpen} onToggle={() => setResultsOpen((v) => !v)} />
            {topActions}
          </>
        }
        onClose={onClose}
      />

      <TodoResultsPanel key={entity.key} results={results} open={resultsOpen} onClose={closeResults} onToast={onToast}>
        <TodoDraftSection
          ref={resolvedDraftRef}
          domain={domain}
          todoId={todo.id}
          todoDone={Boolean(todo.done)}
          refreshNonce={draftRefreshNonce}
          onDraftChange={setDraft}
          onReveal={revealResults}
          onClosePanel={closeResults}
          onCompleteTodo={onToggleTodo ? () => onToggleTodo(todo) : undefined}
          onChanged={onChanged}
          onToast={onToast}
        />
      </TodoResultsPanel>

      <div
        ref={detailRef}
        onScroll={handleDetailScroll}
        onWheel={(e) => { if (e.deltaY < 0) endOpening(); }}
        onTouchMove={endOpening}
        onPointerDown={endOpening}
        onKeyDown={endOpening}
        tabIndex={-1}
        className="beautiful-ui relative min-h-0 flex-1 overflow-y-auto px-6 py-6 focus-visible:outline-none sm:px-8 sm:py-7"
      >
        <motion.div
          ref={contentRef}
          onLoadCapture={(e) => { if (e.target instanceof HTMLImageElement) pictureLoadedAtRef.current = performance.now(); }}
          key={entity.key}
          initial={{ opacity: 0, y: 5 }}
          animate={{ opacity: 1, y: 0 }}
          transition={FAST_EASE}
          className="mx-auto max-w-[680px] space-y-5"
        >
          <h2 className="text-xl font-bold leading-[1.35] tracking-[-0.02em] text-ink">
            {renderInlineRich(titleRaw, onMsg)}
            {todo.tags?.map((tag) => <span key={tag} className="ml-1.5 inline-block -translate-y-0.5"><TagChip tag={tag} /></span>)}
          </h2>

          {mergeHint && mergeHint.commits.length > 0 && <MergeHintCard hint={mergeHint} busy={busyTodo} onDone={onToggleTodo ? () => onToggleTodo(todo) : undefined} />}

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

          {session.sessionProposals.length > 0 && (
            <ZenoSessionThread
              domain={domain}
              proposals={session.sessionProposals}
              runners={session.runnerModels?.runners}
              reloadSignal={session.reloadSignal}
              onMessageId={onMsg}
              onActiveChange={session.setSessionRunning}
              onLiveBranchChange={session.setLiveBranch}
              onNextInputChange={session.reportNextInput}
              onTurnSettled={changes.onTurnSettled}
              onDraftSaved={bumpDraftRefresh}
              onApplyDraft={handleApplyDraftFromTurn}
              onRetry={session.effectiveRunning || session.sending || session.stopping ? undefined : session.resend}
              onPickReply={session.draftReply}
              editableProposalId={session.editableProposalId}
              onEditTurn={session.editTurn}
              editDisabled={session.effectiveRunning || session.sending || session.stopping}
              editedTurn={session.editedTurn}
              cutTurn={session.cutTurn}
              onToast={onToast}
            />
          )}
          <ChangesRow changes={changes} onShown={keepAtBottom} />
          <SessionQueuedMessages domain={domain} session={session} />
        </motion.div>
      </div>

      <div className="relative shrink-0">
        <AnimatePresence>
          {showScrollBottom && hasSessionTurns && (
            <motion.div
              initial={{ opacity: 0, y: 10, scale: 0.9 }}
              animate={{ opacity: 1, y: 0, scale: 1 }}
              exit={{ opacity: 0, y: 8, scale: 0.9 }}
              transition={SPRING_POP}
              className="beautiful-ui absolute -top-9 left-1/2 z-10 -translate-x-1/2"
            >
              <button
                type="button"
                onClick={() => scrollDetailToBottom("smooth")}
                aria-label={scrollBottomLabel}
                className="inline-flex items-center gap-1 rounded-full border border-stone-200/90 bg-surface/95 px-3 py-1 text-xs font-medium text-ink-2 shadow-md backdrop-blur-xs transition hover:border-amber-400/75 hover:text-ink focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none active:scale-95"
              >
                <ChevronDown className="h-3.5 w-3.5" aria-hidden="true" />
                <span>{scrollBottomLabel}</span>
              </button>
            </motion.div>
          )}
        </AnimatePresence>
        {dock.step && <div className="px-6 sm:px-8"><div className="mx-auto max-w-[680px]"><QuestionPanel dock={dock} /></div></div>}
        <SessionComposer
          ref={composerRef}
          domain={domain}
          controller={controller}
          placeholder={placeholder}
          onToast={onToast}
        />
      </div>
    </>
  );
}
