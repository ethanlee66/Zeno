import { useEffect, useMemo, useRef, useState } from "react";
import { AlertCircle, ExternalLink, GitBranch, Maximize2 } from "lucide-react";
import { fetchRunners, openSessionExternal } from "../../api";
import { useT } from "../../i18n";
import type { ActionProposal, ChatToolRecord, DomainId } from "../../types";
import { errMsg } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import { AgentProcessPanel } from "../ask/AgentProcessPanel";
import { formatModelDisplay, ProviderIcon } from "../ask/engineDisplay";
import { MarkdownBody } from "../MarkdownBody";
import { SessionDetailDrawer } from "../SessionDetailDrawer";
import { TaskDeliveryPanel } from "../TaskSessionSections";
import { ZenoLogo } from "../ZenoLogo";
import { buildTurnGroups, type TimelineToolStep } from "../sessionDetailHelpers";
import { isSessionStateActive, useSessionDetailStream } from "../useSessionDetailStream";
import { Tooltip } from "../ui";

export interface TodoAdeTimelineProps {
  domain: DomainId;
  proposals: ActionProposal[];
  reloadSignal: number;
  onMessageId?: (id: string) => void;
  onActiveChange?: (active: boolean) => void;
  onTurnSettled?: () => void;
  onToast?: ToastFn;
}

function cleanOwnerPrompt(raw: string): string {
  const zhMatch = raw.match(/^主人针对本条待办[^\n]*的当前指令：\n([\s\S]*?)\n\n（提示：当前会话已挂载/); // i18n-ignore: matches backend prompt wrapper
  if (zhMatch) return zhMatch[1].trim();
  const enMatch = raw.match(/^Owner instruction for this todo[^\n]*:\n([\s\S]*?)\n\n\(Note: `zeno-mcp` is bound/);
  if (enMatch) return enMatch[1].trim();
  return raw;
}

function formatRunnerShort(provider: string, model: string): string {
  if (model.trim()) return formatModelDisplay(model).short;
  const p = provider.trim().toLowerCase();
  if (p === "agy" || p === "antigravity") return "Antigravity";
  if (p === "claude" || p === "claudeagent") return "Claude";
  if (p === "codex") return "Codex";
  if (p === "opencode") return "OpenCode";
  return provider;
}

interface TurnView {
  turn: number;
  userText: string;
  assistantText: string;
  toolCalls: ChatToolRecord[];
  durationSeconds?: number;
}

interface ProposalStreamSectionProps {
  domain: DomainId;
  proposal: ActionProposal;
  isLatestProposal: boolean;
  reloadSignal: number;
  onMessageId?: (id: string) => void;
  onActiveChange?: (active: boolean) => void;
  onTurnSettled?: () => void;
  onToast?: ToastFn;
}

function ProposalStreamSection({
  domain,
  proposal,
  isLatestProposal,
  reloadSignal,
  onMessageId,
  onActiveChange,
  onTurnSettled,
  onToast,
}: ProposalStreamSectionProps) {
  const t = useT();
  const tw = t.todos.workbench;
  const ta = t.ask;
  const stream = useSessionDetailStream(domain, proposal.id, true);
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [canOpenExternal, setCanOpenExternal] = useState(false);

  useEffect(() => {
    if (reloadSignal > 0 && isLatestProposal) stream.refresh();
  }, [reloadSignal, isLatestProposal, stream.refresh]);

  const runnerId = stream.runnerId || proposal.receipt?.runner_id || "";
  useEffect(() => {
    let cancelled = false;
    void fetchRunners()
      .then((res) => {
        if (cancelled) return;
        const target = runnerId || res.active;
        const found = res.runners.find((r) => r.id === target);
        setCanOpenExternal(Boolean(found?.capabilities.supports_open_external));
      })
      .catch(() => {});
    return () => { cancelled = true; };
  }, [runnerId]);

  const rawState = stream.snapshot?.state ?? stream.snapshot?.status ?? proposal.receipt?.session_status;
  const isActive = isSessionStateActive(rawState ?? undefined) || proposal.status === "executing";
  const isFailed = rawState === "failed" || proposal.status === "failed";
  const prevActiveRef = useRef(isActive);

  useEffect(() => {
    if (!isLatestProposal) return;
    onActiveChange?.(isActive);
    if (prevActiveRef.current && !isActive) {
      onTurnSettled?.();
    }
    prevActiveRef.current = isActive;
  }, [isActive, isLatestProposal, onActiveChange, onTurnSettled]);

  const groups = useMemo(
    () => buildTurnGroups(stream.events, isActive, isFailed),
    [stream.events, isActive, isFailed],
  );
  const messages = stream.snapshot?.messages ?? [];

  const turnDurations = useMemo(() => {
    const bounds = new Map<number, { min: number; max: number }>();
    for (const ev of stream.events) {
      const turnNum = ev.turn > 0 ? ev.turn : 1;
      const ms = Date.parse(ev.ts);
      if (Number.isNaN(ms)) continue;
      const cur = bounds.get(turnNum);
      if (!cur) bounds.set(turnNum, { min: ms, max: ms });
      else {
        if (ms < cur.min) cur.min = ms;
        if (ms > cur.max) cur.max = ms;
      }
    }
    const map = new Map<number, number>();
    for (const [turnNum, b] of bounds) {
      if (b.max > b.min) map.set(turnNum, Math.max(1, Math.round((b.max - b.min) / 1000)));
    }
    return map;
  }, [stream.events]);

  const turns = useMemo<TurnView[]>(() => {
    const userMsgs: string[] = [];
    const asstMsgs: string[] = [];
    for (const m of messages) {
      if (m.role === "user") userMsgs.push(m.text);
      else if (m.role === "assistant") asstMsgs.push(m.text);
    }
    const count = Math.max(groups.length, userMsgs.length, stream.turnCount || 1);
    const list: TurnView[] = [];
    for (let i = 0; i < count; i++) {
      const turnNum = i + 1;
      const g = groups[i];
      const steps = (g?.items ?? []).filter((it): it is TimelineToolStep => it.kind === "tool");
      const toolCalls: ChatToolRecord[] = steps.map((s) => ({
        id: s.id,
        name: s.name,
        status: s.status === "done" ? "complete" : s.status,
        summary: s.summary || s.chip || undefined,
        arguments: s.arguments,
      }));
      const textNotes = (g?.items ?? [])
        .filter((it) => it.kind === "text")
        .map((it) => (it.kind === "text" ? it.text : ""))
        .join("\n\n");
      const fallbackSummary = i === count - 1 ? (stream.summary || proposal.receipt?.result_summary || "") : "";
      const stepSumMs = steps.reduce((acc, s) => acc + (s.durationMs ?? 0), 0);
      const durationSeconds = turnDurations.get(turnNum)
        ?? (stepSumMs > 0 ? Math.max(1, Math.round(stepSumMs / 1000)) : undefined);
      const rawUser = userMsgs[i] ?? g?.promptPreview ?? "";
      list.push({
        turn: turnNum,
        userText: cleanOwnerPrompt(rawUser),
        assistantText: asstMsgs[i] || textNotes || fallbackSummary,
        toolCalls,
        durationSeconds,
      });
    }
    return list;
  }, [groups, messages, proposal.receipt?.result_summary, stream.summary, stream.turnCount, turnDurations]);

  const branchOrWorkspace = stream.snapshot?.branch
    || proposal.receipt?.branch
    || proposal.payload.repo_name
    || "";

  const rawProvider = stream.snapshot?.provider
    || proposal.receipt?.provider
    || proposal.payload.provider
    || (runnerId && !runnerId.startsWith("external:") ? runnerId : "");
  const rawModel = stream.snapshot?.model
    || proposal.receipt?.model
    || proposal.payload.model
    || "";
  const runnerBadge = rawProvider ? formatRunnerShort(rawProvider, rawModel) : "";
  const errorText = stream.snapshot?.error ?? proposal.last_error;

  async function handleOpenExternal() {
    try {
      await openSessionExternal(domain, proposal.id);
      onToast?.(tw.openExternalDone);
    } catch (err) {
      onToast?.(errMsg(err, tw.openExternalFailed));
    }
  }

  return (
    <div className="space-y-5">
      {turns.map((turn, idx) => {
        const isLatestTurn = idx === turns.length - 1;
        const turnRunning = isLatestTurn && isActive;
        return (
          <div key={turn.turn} className="space-y-4">
            {turn.userText && (
              <div className="flex justify-end">
                <div className="bui-user-bubble">{turn.userText}</div>
              </div>
            )}

            <article className="flex items-start gap-2.5 sm:gap-3">
              <div className="shrink-0 pt-0.5">
                <ZenoLogo
                  key={turnRunning ? "run" : "idle"}
                  size={28}
                  animated={turnRunning}
                  busy={turnRunning}
                  trackCursor={false}
                />
              </div>
              <div className={`min-w-0 flex-1 space-y-2.5 ${!turnRunning ? "pt-1" : ""}`}>
                {turnRunning && (
                  <div className="flex h-7 items-center gap-2">
                    <span className="text-2xs font-medium text-accent-ink">{ta.message.responding}</span>
                  </div>
                )}

                <AgentProcessPanel
                  toolCalls={turn.toolCalls}
                  running={turnRunning}
                  hasText={Boolean(turn.assistantText)}
                  hasError={isLatestTurn && isFailed}
                  durationSeconds={!turnRunning ? turn.durationSeconds : undefined}
                />

                {turn.assistantText && (
                  <div className="min-w-0">
                    <MarkdownBody
                      markdown={turn.assistantText}
                      onMessageId={onMessageId}
                      className="text-sm leading-[1.7] text-ink"
                    />
                    {turnRunning && <span aria-hidden="true" className="bui-caret" />}
                  </div>
                )}

                {isLatestTurn && isFailed && errorText && (
                  <div role="alert" className="flex items-start gap-2 rounded-card border border-rose-200 bg-red-tint px-3.5 py-2.5 text-xs leading-relaxed text-red">
                    <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                    <span className="min-w-0 break-words">{errorText}</span>
                  </div>
                )}

                {!turnRunning && isLatestTurn && (
                  <footer className="flex flex-wrap items-center gap-2 pt-0.5 text-xs text-ink-3">
                    {branchOrWorkspace && (
                      <span className="inline-flex items-center gap-1 rounded-chip border border-line bg-inset px-2 py-0.5 font-mono text-2xs text-ink-2">
                        <GitBranch className="h-3 w-3 shrink-0 opacity-70" aria-hidden="true" />
                        <span>{branchOrWorkspace}</span>
                      </span>
                    )}
                    {rawProvider && runnerBadge && (
                      <span className="inline-flex items-center gap-1 rounded-chip border border-line bg-inset px-2 py-0.5 text-2xs text-ink-3">
                        <ProviderIcon engine="cli" provider={rawProvider} size={12} />
                        <span>{runnerBadge}</span>
                      </span>
                    )}
                    <span className="ml-auto flex items-center gap-1">
                      {canOpenExternal && (
                        <button
                          type="button"
                          onClick={() => void handleOpenExternal()}
                          className="inline-flex items-center gap-1 rounded-chip px-1.5 py-1 text-xs text-ink-3 transition hover:bg-hover-2 hover:text-ink"
                        >
                          <span>{tw.openExternal}</span>
                          <ExternalLink className="h-3 w-3" aria-hidden="true" />
                        </button>
                      )}
                      <Tooltip content={tw.openFullLog}>
                        <button
                          type="button"
                          aria-label={tw.openFullLog}
                          onClick={() => setDrawerOpen(true)}
                          className="inline-flex items-center gap-1 rounded-chip px-1.5 py-1 text-xs text-ink-3 transition hover:bg-hover-2 hover:text-ink"
                        >
                          <Maximize2 className="h-3.5 w-3.5" aria-hidden="true" />
                          <span>{tw.openFullLog}</span>
                        </button>
                      </Tooltip>
                    </span>
                  </footer>
                )}
              </div>
            </article>
          </div>
        );
      })}

      {Boolean(proposal.receipt?.delivery) && (
        <div className="sm:pl-10">
          <TaskDeliveryPanel proposal={proposal} onToast={onToast} />
        </div>
      )}

      <SessionDetailDrawer
        open={drawerOpen}
        onOpenChange={setDrawerOpen}
        proposal={proposal}
        canOpenExternal={canOpenExternal}
        onOpenExternal={() => void handleOpenExternal()}
        onSessionSettled={onTurnSettled}
      />
    </div>
  );
}

export function TodoAdeTimeline({
  domain,
  proposals,
  reloadSignal,
  onMessageId,
  onActiveChange,
  onTurnSettled,
  onToast,
}: TodoAdeTimelineProps) {
  const bottomRef = useRef<HTMLDivElement>(null);
  const [latestActive, setLatestActive] = useState(false);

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
          <ProposalStreamSection
            key={p.id}
            domain={domain}
            proposal={p}
            isLatestProposal={isLatest}
            reloadSignal={reloadSignal}
            onMessageId={onMessageId}
            onActiveChange={isLatest ? (act) => { setLatestActive(act); onActiveChange?.(act); } : undefined}
            onTurnSettled={isLatest ? onTurnSettled : undefined}
            onToast={onToast}
          />
        );
      })}
      <div ref={bottomRef} />
    </div>
  );
}
