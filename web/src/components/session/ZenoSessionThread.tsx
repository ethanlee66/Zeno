import { Fragment, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { openSessionExternal } from "../../api";
import { useT } from "../../i18n";
import { bareToolName } from "../../legacy";
import type { SessionMessageItem, SessionNextInput } from "../../sessionDetailTypes";
import type { ActionProposal, DomainId, RunnerSummary } from "../../types";
import { errMsg, stableStringify } from "../../utils/common";
import { previewItemsFromTaskInputs } from "../../utils/filePreviewBus";
import type { ToastFn } from "../../utils/useTodoActions";
import { noteTitle } from "../notes/noteTitle";
import { SaveToObsidianDialog, type SaveToObsidianSource } from "../notes/SaveToObsidianDialog";
import { SessionDetailDrawer } from "../SessionDetailDrawer";
import { buildTurnGroups } from "../sessionDetailHelpers";
import { isSessionStateActive, useSessionDetailStream } from "../useSessionDetailStream";
import { changedSomething } from "../ask/askModelHelpers";
import { formatRunnerShort, stripAttachmentDisplayTag } from "./draftExtract";
import { readOwnerMessage } from "./ownerText";
import { lastNextInput, stripNextInput } from "./nextInput";
import { SessionTurnRow } from "./SessionTurnRow";
import type { EditableTurn, ResendTurn, SessionTurnItem, TurnRef } from "./sessionTypes";
import { shareMessagesOf } from "./shareTurns";
import { answersOf, splitTurn, waitingCall } from "./turnParts";
import type { SessionShare } from "./useSessionShare";

/** Name of the engine a session was started on ("" when unknown). */
function sessionEngineName(p: ActionProposal, runners?: RunnerSummary[]): string {
  const runnerId = p.receipt?.runner_id ?? "";
  const provider = p.receipt?.provider || p.payload.provider || (runnerId.startsWith("external:") ? "" : runnerId);
  return provider ? formatRunnerShort(provider, "") : runners?.find((r) => r.id === runnerId)?.label ?? "";
}

/** Marks where the to-do's next agent session begins (another engine or workspace). */
function SessionDivider({ engine }: { engine: string }) {
  const tw = useT().todos.workbench;
  return (
    <div role="separator" className="flex items-center gap-3 text-xs text-ink-3">
      <span aria-hidden="true" className="h-px flex-1 bg-line" />
      <span>{tw.newSession(engine)}</span>
      <span aria-hidden="true" className="h-px flex-1 bg-line" />
    </div>
  );
}

interface TurnEditProps {
  /** Opens a sent message in the message box. */
  onEditTurn?: (turn: EditableTurn) => void;
  editDisabled: boolean;
  /** The message that is being changed: what follows it is faded. */
  editedTurn: TurnRef | null;
  /** The turns from this one on are being replaced: they are gone until the session is read again. */
  cutTurn: TurnRef | null;
}

interface SessionSegmentStreamProps extends TurnEditProps {
  share: SessionShare;
  onSaveNote: (source: SaveToObsidianSource) => void;
  domain: DomainId;
  proposal: ActionProposal;
  runners?: RunnerSummary[];
  isLatestProposal: boolean;
  reloadSignal: number;
  onMessageId?: (id: string) => void;
  onActiveChange?: (active: boolean) => void;
  onLiveBranchChange?: (branch: string) => void;
  onNextInputChange?: (proposalId: string, next: SessionNextInput | null) => void;
  onTurnSettled?: () => void;
  onDraftSaved?: () => void;
  /** The running turn took a message the owner sent meanwhile. */
  onSteered?: () => void;
  onApplyDraft?: (text: string) => Promise<void> | void;
  /** Sends a failed latest turn again; only passed while the session is idle. */
  onRetry?: (turn: ResendTurn) => void;
  /** Puts an answer picked on a shown page into the message box. */
  onPickReply?: (text: string) => void;
  onToast?: ToastFn;
}

function SessionSegmentStream({
  share,
  onSaveNote,
  domain,
  proposal,
  runners,
  isLatestProposal,
  reloadSignal,
  onMessageId,
  onActiveChange,
  onLiveBranchChange,
  onNextInputChange,
  onTurnSettled,
  onDraftSaved,
  onSteered,
  onApplyDraft,
  onRetry,
  onPickReply,
  onEditTurn,
  editDisabled,
  editedTurn,
  cutTurn,
  onToast,
}: SessionSegmentStreamProps) {
  const tw = useT().todos.workbench;
  const stream = useSessionDetailStream(domain, proposal.id, true);
  const [drawerOpen, setDrawerOpen] = useState(false);

  useEffect(() => {
    if (reloadSignal > 0 && isLatestProposal) stream.refresh();
  }, [reloadSignal, isLatestProposal, stream.refresh]);

  const runnerId = stream.runnerId || proposal.receipt?.runner_id || "";
  const hasRealTargetDir = Boolean(
    stream.snapshot?.worktree_path
    || proposal.receipt?.worktree_path
    || proposal.receipt?.repo_path
    || (proposal.payload.workspace_kind !== "session_dir" && proposal.payload.repo_path),
  );
  const canOpenExternal = useMemo(() => {
    if (!hasRealTargetDir || !runners?.length) return false;
    const found = runnerId ? runners.find((r) => r.id === runnerId) : runners[0];
    return Boolean(found?.capabilities.supports_open_external);
  }, [hasRealTargetDir, runnerId, runners]);

  const rawState = (stream.snapshot?.state ?? stream.snapshot?.status ?? proposal.receipt?.session_status ?? "").toLowerCase();
  const isActive = isSessionStateActive(rawState || undefined)
    || proposal.status === "executing"
    || (stream.snapshot === null && Boolean(proposal.session_active));
  const isCancelled = !isActive && (rawState === "cancelled" || rawState === "canceled" || rawState === "aborted");
  const isFailed = !isActive && !isCancelled && (rawState === "failed" || proposal.status === "failed");
  const prevActiveRef = useRef(isActive);

  useEffect(() => {
    if (!isLatestProposal) return;
    onActiveChange?.(isActive);
    if (prevActiveRef.current && !isActive) {
      onTurnSettled?.();
    }
    prevActiveRef.current = isActive;
  }, [isActive, isLatestProposal, onActiveChange, onTurnSettled]);

  const [drafts, steered] = useMemo(() => [
    stream.events.filter((ev) => ev.kind === "tool_done" && ev.ok !== false && ev.name && bareToolName(ev.name) === "save_todo_draft").length,
    stream.events.filter((ev) => ev.kind === "steer").length,
  ], [stream.events]);
  const seenRef = useRef({ drafts: 0, steered: 0 });
  useEffect(() => {
    const seen = seenRef.current;
    seenRef.current = { drafts: Math.max(drafts, seen.drafts), steered: Math.max(steered, seen.steered) };
    if (drafts > seen.drafts) onDraftSaved?.();
    if (steered > seen.steered) onSteered?.();
  }, [drafts, steered, onDraftSaved, onSteered]);

  const groups = useMemo(
    () => buildTurnGroups(stream.events, isActive, isFailed || isCancelled),
    [stream.events, isActive, isFailed, isCancelled],
  );
  const messages = stream.snapshot?.messages ?? [];

  const turnMeta = useMemo(() => {
    const bounds = new Map<number, { min: number; max: number; firstTs: string; endDurationMs?: number }>();
    for (const ev of stream.events) {
      const turnNum = ev.turn > 0 ? ev.turn : 1;
      const ms = Date.parse(ev.ts);
      let cur = bounds.get(turnNum);
      if (!cur) {
        cur = {
          min: Number.isNaN(ms) ? Number.POSITIVE_INFINITY : ms,
          max: Number.isNaN(ms) ? Number.NEGATIVE_INFINITY : ms,
          firstTs: ev.ts || "",
        };
        bounds.set(turnNum, cur);
      } else if (!Number.isNaN(ms)) {
        if (ms < cur.min) {
          cur.min = ms;
          if (ev.ts) cur.firstTs = ev.ts;
        }
        if (ms > cur.max) cur.max = ms;
      }
      if (ev.kind === "turn_end" && typeof ev.duration_ms === "number" && ev.duration_ms > 0) {
        cur.endDurationMs = ev.duration_ms;
      }
    }
    const durations = new Map<number, number>();
    const starts = new Map<number, string>();
    for (const [turnNum, b] of bounds) {
      if (b.firstTs) starts.set(turnNum, b.firstTs);
      if (typeof b.endDurationMs === "number") {
        durations.set(turnNum, Math.max(1, Math.round(b.endDurationMs / 1000)));
      } else if (Number.isFinite(b.min) && Number.isFinite(b.max) && b.max > b.min) {
        durations.set(turnNum, Math.max(1, Math.round((b.max - b.min) / 1000)));
      }
    }
    return { durations, starts };
  }, [stream.events]);

  const prevTurnsRef = useRef<Map<number, SessionTurnItem>>(new Map());
  const { waiting_for_owner: isWaiting, link: sessionLink } = stream.snapshot ?? {};
  const turns = useMemo<SessionTurnItem[]>(() => {
    const waiting = isActive ? waitingCall({ waiting_for_owner: isWaiting, link: sessionLink }) : undefined;
    const groupByTurn = new Map(groups.map((g) => [g.turn, g]));
    const hasStampedTurns = messages.some((m) => typeof m.turn === "number" && m.turn > 0);
    const userByTurn = new Map<number, SessionMessageItem>();
    const asstByTurn = new Map<number, SessionMessageItem>();
    let seqUserTurn = 0;
    let seqAsstTurn = 0;
    for (const m of messages) {
      if (m.steer) {
        // The reply before it is shown in front of it ({@link answersOf}); its pictures stay with the turn.
        const earlier = asstByTurn.get(m.turn ?? 0);
        if (earlier) asstByTurn.set(m.turn ?? 0, { ...earlier, text: "" });
      } else if (m.role === "user") {
        seqUserTurn += 1;
        const tNum = hasStampedTurns && m.turn && m.turn > 0 ? m.turn : seqUserTurn;
        userByTurn.set(tNum, m);
      } else if (m.role === "assistant") {
        seqAsstTurn += 1;
        const tNum = hasStampedTurns && m.turn && m.turn > 0 ? m.turn : seqAsstTurn;
        const prev = asstByTurn.get(tNum);
        asstByTurn.set(tNum, prev ? { ...prev, text: [prev.text, m.text].filter(Boolean).join("\n\n"), images: [...(prev.images ?? []), ...(m.images ?? [])] } : m);
      }
    }

    let maxTurn = Math.max(stream.turnCount || 1, 1);
    for (const k of groupByTurn.keys()) if (k > maxTurn) maxTurn = k;
    for (const k of userByTurn.keys()) if (k > maxTurn) maxTurn = k;
    for (const k of asstByTurn.keys()) if (k > maxTurn) maxTurn = k;

    const list: SessionTurnItem[] = [];
    for (let turnNum = 1; turnNum <= maxTurn; turnNum++) {
      const g = groupByTurn.get(turnNum);
      const userMsg = userByTurn.get(turnNum);
      const asstMsg = asstByTurn.get(turnNum);
      if (!g && !userMsg && !asstMsg && turnNum < maxTurn) {
        continue;
      }
      const { before, last } = splitTurn(g?.items ?? [], answersOf(messages.filter((m) => m.turn === turnNum)));
      const recordedErr = (g?.items ?? []).find((it) => it.kind === "error");
      const turnInputs = (userMsg?.inputs?.length ?? 0) > 0
        ? (userMsg?.inputs ?? [])
        : turnNum === 1
          ? (proposal.payload.inputs ?? [])
          : [];
      const previewItems = previewItemsFromTaskInputs(
        domain,
        turnInputs,
        (inp) => (inp.auto ? tw.sourceBadgeAuto : undefined),
      );
      const allowFallbackSummary = asstByTurn.size === 0 && turnNum === maxTurn && !isActive && !isFailed;
      const fallbackSummary = allowFallbackSummary ? (stream.summary || proposal.receipt?.result_summary || "") : "";
      const stepSumMs = [...before, last].flatMap((p) => p.toolCalls).reduce((acc, c) => acc + (c.duration_ms ?? 0), 0);
      const durationSeconds = turnMeta.durations.get(turnNum)
        ?? (stepSumMs > 0 ? Math.max(1, Math.round(stepSumMs / 1000)) : undefined);
      const fallbackStart = turnNum === maxTurn
        ? (stream.snapshot?.progress?.started_at || proposal.updated_at || proposal.receipt?.executed_at || undefined)
        : undefined;
      const startedAt = turnMeta.starts.get(turnNum) ?? fallbackStart;
      const said = readOwnerMessage(userMsg?.text ?? g?.promptPreview ?? "", userMsg?.via);
      const userText = previewItems.length > 0 ? stripAttachmentDisplayTag(said.text) : said.text;
      const prev = prevTurnsRef.current.get(turnNum);
      const images = asstMsg?.images?.length ? asstMsg.images : undefined;
      const item: SessionTurnItem = {
        turn: turnNum,
        userText,
        saidBy: said.by,
        assistantText: stripNextInput(asstMsg?.text || "") || last.text || stripNextInput(fallbackSummary),
        // Every snapshot is parsed anew: the same pictures keep their object, so shown replies do not render again.
        images: images && prev?.images && stableStringify(prev.images) === stableStringify(images) ? prev.images : images,
        before,
        toolCalls: waiting && turnNum === maxTurn ? [...last.toolCalls, waiting] : last.toolCalls,
        thoughts: last.thoughts,
        previewItems,
        turnError: recordedErr && recordedErr.kind === "error" ? recordedErr.text : undefined,
        durationSeconds,
        startedAt,
        editable: userMsg?.editable,
        userAt: userMsg?.at ?? startedAt,
        resend: userMsg?.text && userText ? { text: said.by === "event" ? userMsg.text : userText, inputs: turnInputs } : undefined,
      };
      if (
        prev &&
        turnNum < maxTurn &&
        prev.userText === item.userText &&
        prev.saidBy === item.saidBy &&
        prev.editable === item.editable &&
        prev.userAt === item.userAt &&
        prev.assistantText === item.assistantText &&
        prev.images === item.images &&
        prev.turnError === item.turnError &&
        prev.durationSeconds === item.durationSeconds &&
        prev.startedAt === item.startedAt &&
        prev.toolCalls.length === item.toolCalls.length &&
        prev.thoughts.length === item.thoughts.length &&
        stableStringify(prev.before) === stableStringify(item.before) &&
        prev.previewItems.length === item.previewItems.length &&
        prev.toolCalls.every((tc, i) => {
          const nt = item.toolCalls[i];
          return tc.id === nt.id && tc.status === nt.status && tc.summary === nt.summary && tc.duration_ms === nt.duration_ms;
        }) &&
        prev.thoughts.every((th, i) => th.id === item.thoughts[i].id && th.text === item.thoughts[i].text)
      ) {
        list.push(prev);
      } else {
        list.push(item);
      }
    }
    const nextCache = new Map<number, SessionTurnItem>();
    for (const it of list) nextCache.set(it.turn, it);
    prevTurnsRef.current = nextCache;
    return list;
  }, [
    domain,
    groups,
    isActive,
    isFailed,
    isWaiting,
    messages,
    proposal.payload.inputs,
    proposal.receipt?.executed_at,
    proposal.receipt?.result_summary,
    proposal.updated_at,
    sessionLink,
    stream.snapshot?.progress?.started_at,
    stream.summary,
    stream.turnCount,
    turnMeta,
    tw.sourceBadgeAuto,
  ]);

  const liveBranch = stream.snapshot?.branch || proposal.receipt?.branch || "";
  const nextInput = lastNextInput(messages);
  useEffect(() => {
    if (!isLatestProposal) return;
    onLiveBranchChange?.(liveBranch);
    onNextInputChange?.(proposal.id, nextInput);
  }, [isLatestProposal, liveBranch, nextInput, onLiveBranchChange, onNextInputChange, proposal.id]);

  const errorText = stream.snapshot?.error ?? proposal.last_error ?? undefined;

  const handleOpenExternal = useCallback(async () => {
    try {
      await openSessionExternal(domain, proposal.id);
      onToast?.(tw.openExternalDone);
    } catch (err) {
      onToast?.(errMsg(err, tw.openExternalFailed), { tone: "error" });
    }
  }, [domain, onToast, proposal.id, tw.openExternalDone, tw.openExternalFailed]);

  const triggerOpenExternal = useCallback(() => {
    void handleOpenExternal();
  }, [handleOpenExternal]);

  const triggerOpenFullLog = useCallback(() => {
    setDrawerOpen(true);
  }, []);

  const handleEdit = useCallback((turn: SessionTurnItem) => {
    if (!turn.resend) return;
    const removed = [...prevTurnsRef.current.values()].filter((it) => it.turn >= turn.turn);
    onEditTurn?.({
      ...turn.resend, proposalId: proposal.id, turn: turn.turn, at: turn.userAt ?? "",
      keepsWork: removed.some((it) => [it, ...it.before].some((p) => changedSomething(p.toolCalls))),
    });
  }, [onEditTurn, proposal.id]);

  const cutRef = useRef<{ cut: TurnRef; snapshot: typeof stream.snapshot } | null>(null);
  if (cutTurn !== (cutRef.current?.cut ?? null)) cutRef.current = cutTurn && { cut: cutTurn, snapshot: stream.snapshot };
  const cut = cutRef.current?.snapshot === stream.snapshot && cutRef.current?.cut.proposalId === proposal.id ? cutRef.current.cut.turn : Infinity;
  const edited = editedTurn?.proposalId === proposal.id ? editedTurn.turn : Infinity;

  const shown = useMemo(() => turns.filter((turn) => turn.turn < cut).map((turn) => {
    const isLatestTurn = turn === turns[turns.length - 1];
    return {
      turn, isLatestTurn,
      turnId: `${proposal.id}:${turn.turn}`,
      turnRunning: isLatestTurn && isActive,
      activeError: turn.turnError || (isLatestTurn && isFailed ? errorText || tw.turnFailed : undefined),
    };
  }), [cut, errorText, isActive, isFailed, proposal.id, turns, tw.turnFailed]);

  const { offer, withdraw } = share;
  useLayoutEffect(() => {
    offer(proposal.id, () => shown.flatMap((s) => shareMessagesOf(s.turnId, s.turn, { running: s.turnRunning, error: s.activeError })));
  }, [offer, proposal.id, shown]);
  useLayoutEffect(() => () => withdraw(proposal.id), [proposal.id, withdraw]);

  const { title: sessionTitle } = proposal.payload;
  const saveNote = useCallback((body: string, userText: string) => onSaveNote({
    domain, title: noteTitle(body, sessionTitle, userText), content: body, sourceKind: "task_session", todoId: proposal.todo_id ?? undefined,
  }), [domain, onSaveNote, proposal.todo_id, sessionTitle]);

  return (
    <div className="space-y-5">
      {shown.map(({ turn, turnId, isLatestTurn, turnRunning, activeError }) => {
        const resend = isLatestProposal && isLatestTurn && isFailed && onRetry ? turn.resend : undefined;
        return (
          <SessionTurnRow
            key={turn.turn}
            turn={turn}
            turnId={turnId}
            share={share.rows}
            onSaveNote={saveNote}
            turnRunning={turnRunning}
            sessionId={stream.sessionId || undefined}
            onPickReply={onPickReply}
            isLatestTurn={isLatestTurn}
            activeError={activeError}
            canOpenExternal={canOpenExternal}
            onMessageId={onMessageId}
            onApplyDraft={onApplyDraft}
            onOpenExternal={triggerOpenExternal}
            onOpenFullLog={triggerOpenFullLog}
            onRetry={resend ? onRetry : undefined}
            onEdit={onEditTurn && handleEdit}
            editDisabled={editDisabled}
            faded={turn.turn > edited ? "all" : turn.turn === edited ? "answer" : undefined}
          />
        );
      })}

      <SessionDetailDrawer
        open={drawerOpen}
        onOpenChange={setDrawerOpen}
        proposal={proposal}
        canOpenExternal={canOpenExternal}
        onOpenExternal={triggerOpenExternal}
        onSessionSettled={onTurnSettled}
      />
    </div>
  );
}

export interface ZenoSessionThreadProps extends TurnEditProps {
  domain: DomainId;
  /** From `useSessionShare`; the page shows its `ShareBar` in place of the message box. */
  share: SessionShare;
  /** The session whose messages can be changed. */
  editableProposalId?: string;
  proposals: ActionProposal[];
  runners?: RunnerSummary[];
  reloadSignal: number;
  onMessageId?: (id: string) => void;
  onActiveChange?: (active: boolean) => void;
  onLiveBranchChange?: (branch: string) => void;
  onNextInputChange?: (proposalId: string, next: SessionNextInput | null) => void;
  onTurnSettled?: () => void;
  onDraftSaved?: () => void;
  /** The running turn took a message the owner sent meanwhile. */
  onSteered?: () => void;
  onApplyDraft?: (text: string) => Promise<void> | void;
  /** Sends a failed latest turn again; only passed while the session is idle. */
  onRetry?: (turn: ResendTurn) => void;
  /** Puts an answer picked on a shown page into the message box. */
  onPickReply?: (text: string) => void;
  onToast?: ToastFn;
}

export function ZenoSessionThread({
  domain,
  share,
  proposals,
  runners,
  reloadSignal,
  onMessageId,
  onActiveChange,
  onLiveBranchChange,
  onNextInputChange,
  onTurnSettled,
  onDraftSaved,
  onSteered,
  onApplyDraft,
  onRetry,
  onPickReply,
  editableProposalId,
  onEditTurn,
  editDisabled,
  editedTurn,
  cutTurn,
  onToast,
}: ZenoSessionThreadProps) {
  const bottomRef = useRef<HTMLDivElement>(null);
  const [latestActive, setLatestActive] = useState(false);
  const [noteSource, setNoteSource] = useState<SaveToObsidianSource | null>(null);

  const handleLatestActive = useCallback((act: boolean) => {
    setLatestActive(act);
    onActiveChange?.(act);
  }, [onActiveChange]);

  useEffect(() => {
    if (latestActive) {
      bottomRef.current?.scrollIntoView({ behavior: "smooth", block: "nearest" });
    }
  }, [latestActive, proposals.length]);

  if (!proposals.length) return null;

  return (
    <div className="space-y-5">
      {proposals.map((p, idx) => {
        const isLatest = idx === proposals.length - 1;
        return (
          <Fragment key={p.id}>
            {idx > 0 && <SessionDivider engine={sessionEngineName(p, runners)} />}
            <SessionSegmentStream
              share={share}
              onSaveNote={setNoteSource}
              domain={domain}
              proposal={p}
              runners={runners}
              isLatestProposal={isLatest}
              reloadSignal={reloadSignal}
              onMessageId={onMessageId}
              onActiveChange={isLatest ? handleLatestActive : undefined}
              onLiveBranchChange={isLatest ? onLiveBranchChange : undefined}
              onNextInputChange={isLatest ? onNextInputChange : undefined}
              onTurnSettled={isLatest ? onTurnSettled : undefined}
              onDraftSaved={onDraftSaved}
              onSteered={isLatest ? onSteered : undefined}
              onApplyDraft={onApplyDraft}
              onRetry={isLatest ? onRetry : undefined}
              onPickReply={onPickReply}
              onEditTurn={p.id === editableProposalId ? onEditTurn : undefined}
              editDisabled={editDisabled}
              editedTurn={editedTurn}
              cutTurn={cutTurn}
              onToast={onToast}
            />
          </Fragment>
        );
      })}
      <div ref={bottomRef} />
      <SaveToObsidianDialog open={noteSource !== null} source={noteSource} onClose={() => setNoteSource(null)} onToast={onToast} />
    </div>
  );
}
