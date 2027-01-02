import { useCallback, useMemo, useRef, useState, type ReactNode } from "react";
import { ArrowUpRight, ListPlus, RotateCcw, Square } from "lucide-react";
import { addTodo } from "../../api";
import { useDomains } from "../../domains";
import { useT } from "../../i18n";
import type { CrewMemberKind } from "../../crewTypes";
import type { BotLook } from "../../logo/botLook";
import type { ActionProposal, ChildView, DispatchView, DomainId } from "../../types";
import { cn } from "../../utils/cn";
import { errMsg, useDomainRepos } from "../../utils/common";
import { todoEntityKey } from "../../utils/cockpit";
import { stripMarkdownToPlain } from "../../utils/richText";
import type { ToastFn } from "../../utils/useTodoActions";
import { ChangesButton, ChangesRow } from "../changes/ChangesParts";
import { useCodeChanges } from "../changes/useCodeChanges";
import { SessionComposer, SessionQueuedMessages, useAgentSession, useSessionShare, ZenoSessionThread } from "../session";
import { Badge, Button, Skeleton } from "../ui";
import { ShareBar } from "./AskComposerParts";
import { canRetryDispatch, childStatus, dispatchStatus, isWorking } from "./childTopics";
import { CrewTabs, EditableBot } from "./crews/CrewProfile";
import { BotProvider, useBot } from "./crews/crewLooks";
import type { CrewTab } from "./crews/useCrews";
import { QuestionPanel } from "./QuestionPanel";
import { BackLink, Notice, PageFrame } from "./TopicPageFrame";
import { TopicDot, TopicStateText } from "./TopicStatus";
import type { ChildTopics, OpenTopic } from "./useChildTopics";
import { useChildTopic } from "./useChildTopic";
import type { PlanTopic } from "./usePlanApproval";
import { usePlanDock } from "./usePlanDock";

const MAX_CONCLUSION = 200;
/** As wide as the message box of a session. */
const WIDTH = "max-w-[680px]";
const NO_REPOS: never[] = [];

export interface MemberPage { name: string; kind: CrewMemberKind; look: BotLook; leadChat: string; tab: CrewTab; onTab: (tab: CrewTab) => void; onEdit: () => void; profile: ReactNode;
  /** Its chat while it has no topic. */
  firstTalk: ReactNode;
  /** What was said before its session, and since; `box`: to write to it when there is no session to write to. */
  before: ReactNode; after: ReactNode; box: ReactNode }

export interface ChildTopicPageProps {
  topic: OpenTopic;
  /** The topic is a crew's member. */
  member?: MemberPage;
  topics: ChildTopics;
  /** Title of a chat, for the way back. */
  /** Empty while the chat is not in the list. */
  sourceTitle: (chatId: string) => string;
  onOpenSource: (chatId?: string) => void;
  onOpenTodo?: (domain: DomainId, todoId: string) => void;
  onOpenMessage: (domain: DomainId, id: string) => void;
  /** The state of a child topic changed here: read the topic list again. */
  onChanged: () => void;
  onTodoChanged?: () => void;
  onToast: ToastFn;
}

/** Stays at the latest message until the owner scrolls up. */
function useStickToBottom() {
  const nearRef = useRef(true);
  const scrollRef = useRef<HTMLDivElement>(null);
  const contentRef = useCallback((el: HTMLDivElement | null) => {
    if (!el || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(() => { const box = scrollRef.current; if (box && nearRef.current) box.scrollTop = box.scrollHeight; });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  const onScroll = () => { const box = scrollRef.current; if (box) nearRef.current = box.scrollHeight - box.scrollTop - box.clientHeight < 72; };
  return { scrollRef, contentRef, onScroll };
}

/** An instruction that did not reach the session (yet): there is no turn to show it in. */
function PendingDispatch({ dispatch }: { dispatch: DispatchView }) {
  const t = useT().ask.topics, { via = t.viaZeno } = useBot();
  const status = dispatchStatus(dispatch.state), failed = status === "failed", reason = dispatch.reason?.trim();
  return (
    <div className="flex flex-col items-end gap-1">
      <div className="bui-user-bubble">{dispatch.message}</div>
      {(!dispatch.own || dispatch.plan_only) && <span className="pr-1 text-xs text-ink-3">{[!dispatch.own && via, dispatch.plan_only && t.planOnly].filter(Boolean).join(" · ")}</span>}
      <span className={cn("inline-flex items-center gap-1.5 pr-1 text-xs", failed ? "text-red" : "text-ink-3")}>
        {failed ? t.startFailed(reason || t.state.failed) : (
          <><TopicDot status={status} />{[t.state[status], status === "stopped" && reason].filter(Boolean).join(" · ")}</>
        )}
      </span>
    </div>
  );
}

interface SessionViewProps {
  title: string;
  domain: DomainId;
  todoId?: string;
  proposalId?: string;
  sig: string;
  /** Instructions that are not in the session yet. */
  pending: DispatchView[];
  plan: PlanTopic | null;
  /** In the empty message box. */
  hint?: string;
  /** Of a crew's member. Its worktree is the crew's: the changes are those of the branch, and never those of one that only checks or investigates. */
  member?: MemberPage;
  onOpenMessage: ChildTopicPageProps["onOpenMessage"];
  onChanged: () => void;
  onToast: ToastFn;
  frame: (session: { running: boolean; stop: () => void; latest: ActionProposal | null; changesButton: ReactNode }, body: ReactNode) => ReactNode;
}

/** The agent session of a child topic: the same thread and message box as in the to-do workbench. */
function SessionView({ title, domain, todoId, proposalId, sig, pending, plan, hint, member, onOpenMessage, onChanged, onToast, frame }: SessionViewProps) {
  const memberKind = member?.kind, changesNothing = memberKind === "check" || memberKind === "look";
  const t = useT().ask.topics;
  const { repos } = useDomainRepos(todoId ? domain : undefined);
  // Same key as the workbench: a to-do has one unsent message, wherever it is written.
  const entityKey = todoId ? todoEntityKey({ domain, id: todoId }) : `s:${domain}:${proposalId}`;
  const session = useAgentSession({
    domain, todoId, proposalId, workbenchProposalSig: sig, repos: todoId ? repos : NO_REPOS, matchedRepo: null,
    entityKey, onChanged, onToast,
  });
  const share = useSessionShare({ proposals: session.sessionProposals, resetKey: entityKey, onToast });
  const sharing = share.selection.selected !== null;
  const { dock, controller, placeholder } = usePlanDock({ session, plan, onAnswered: onChanged, onToast });
  const changes = useCodeChanges({ scope: todoId ? { domain, todoId } : { domain, proposalId: proposalId ?? "" }, title, session, onToast });
  const { scrollRef, contentRef, onScroll } = useStickToBottom();
  const latest = session.activeProposal;
  const hasSession = session.sessionProposals.length > 0;
  const reclaimed = !todoId && Boolean(latest?.receipt?.workspace_reclaimed_at);
  const idle = !session.effectiveRunning && !session.sending && !session.stopping;

  return frame({ running: session.effectiveRunning, stop: () => void session.handleStop(), latest, changesButton: changes.available && !changesNothing && <ChangesButton changes={changes} /> }, (
    <>
      <div ref={scrollRef} onScroll={onScroll} className="min-h-0 flex-1 overflow-y-auto px-4 py-6 sm:px-6">
        <div ref={contentRef} className={cn("mx-auto space-y-5", WIDTH)}>
          {!session.proposalsLoaded && <div role="status" aria-label={t.loading} className="space-y-2"><Skeleton className="h-4 w-2/3" /><Skeleton className="h-4 w-1/2" /></div>}
          {member?.before}
          {hasSession && (
            <ZenoSessionThread
              domain={domain} share={share} proposals={session.sessionProposals} runners={session.runnerModels?.runners} reloadSignal={session.reloadSignal}
              onMessageId={(id) => onOpenMessage(domain, id)}
              onActiveChange={session.setSessionRunning} onLiveBranchChange={session.setLiveBranch}
              onNextInputChange={session.reportNextInput} onTurnSettled={changes.onTurnSettled} onSteered={session.reloadQueue}
              onRetry={idle && session.hasBoundSession ? session.resend : undefined} onPickReply={session.draftReply} onToast={onToast}
              editableProposalId={session.editableProposalId} onEditTurn={session.editTurn} editDisabled={!idle} editedTurn={session.editedTurn} cutTurn={session.cutTurn}
            />
          )}
          {!changesNothing && <ChangesRow changes={changes} onBranch={memberKind === "build"} />}
          {session.proposalsLoaded && !hasSession && pending.length === 0 && <Notice>{t.neverRan}</Notice>}
          {pending.map((d) => <PendingDispatch key={d.id} dispatch={d} />)}
          <SessionQueuedMessages domain={domain} session={session} />
          {member?.after}
        </div>
      </div>
      {reclaimed && (member ? pending.length === 0 && member.box : <p className="shrink-0 border-t border-line px-4 py-3 text-center text-xs text-ink-3">{t.viewOnly}</p>)}
      {sharing && <div className="shrink-0 px-4 pt-2 pb-4 sm:px-6"><div className={cn("mx-auto", WIDTH)}><ShareBar selection={share.selection} /></div></div>}
      {(todoId || session.hasBoundSession) && (
        // Only hidden: the message box holds a recording that is still being transcribed.
        <div className={sharing ? "hidden" : "flex min-h-0 flex-col"}>
          {!sharing && dock.step && <div className="flex min-h-0 flex-col px-6 sm:px-8"><QuestionPanel dock={dock} className={cn("mx-auto w-full", WIDTH)} /></div>}
          <SessionComposer domain={domain} controller={controller} placeholder={placeholder ?? (session.effectiveRunning ? undefined : hint)} onToast={onToast} />
        </div>
      )}
    </>
  ));
}

function ChildTopicView({ id, member, topics, sourceTitle, onOpenSource, onOpenTodo, onOpenMessage, onChanged, onTodoChanged, onToast }: Omit<ChildTopicPageProps, "topic"> & { id: string }) {
  const all = useT(), tt = all.ask, t = tt.topics;
  const domains = useDomains();
  const { child, dispatches, loaded, problem, refresh } = useChildTopic(id, topics.byId.get(id), onChanged);
  const [busy, setBusy] = useState<"stop" | "retry" | "save" | null>(null);
  const [saved, setSaved] = useState(false);
  const changed = useCallback(() => { refresh(); onChanged(); onTodoChanged?.(); }, [onChanged, onTodoChanged, refresh]);
  const planDomain = child?.domain, planProposal = child?.proposal_id, planTitle = child?.title, needsOwner = child?.state === "needs_owner";
  const plan = useMemo<PlanTopic | null>(
    () => (needsOwner && planDomain && planProposal ? { id, title: planTitle ?? "", domain: planDomain, proposalId: planProposal } : null),
    [id, needsOwner, planDomain, planProposal, planTitle],
  );

  const look = member?.look, via = member && all.crews.viaLead;
  const own = useMemo(() => dispatches.filter((d) => d.own).map((d) => d.message), [dispatches]);
  const bot = useMemo(() => ({ look, via, own }), [look, own, via]);

  if (!child || problem === "missing") {
    return (
      <PageFrame title={child?.title ?? ""} back={<BackLink label={t.backTip} onClick={() => onOpenSource()} />}>
        <Notice>{problem === "missing" ? t.notFound : problem ? t.loadFailed : t.loading}</Notice>
      </PageFrame>
    );
  }

  const last = dispatches.at(-1), failed = topics.byId.get(id)?.member?.failed && !isWorking(child.state);
  const act = async (kind: "stop" | "retry", dispatchId: string) => {
    setBusy(kind);
    await topics[kind](dispatchId);
    setBusy(null);
    refresh();
  };
  const saveAsTodo = async (latest: ActionProposal | null) => {
    const conclusion = stripMarkdownToPlain(latest?.receipt?.result_summary ?? "").replace(/\s+/g, " ").trim().slice(0, MAX_CONCLUSION);
    setBusy("save");
    try {
      await addTodo({ domain: child.domain, section: "active", priority: "", text: conclusion ? t.todoText(child.title, conclusion) : child.title });
      setSaved(true);
      onToast(t.savedAsTodo, { tone: "success" });
      onTodoChanged?.();
    } catch (err) {
      onToast(errMsg(err, t.saveAsTodoFailed), { tone: "error" });
    } finally {
      setBusy(null);
    }
  };

  const source = sourceTitle(child.parent_chat);
  const frame: SessionViewProps["frame"] = ({ running, stop, latest, changesButton }, body) => {
    // The running turn first; what only waits is taken back when nothing runs.
    const newestFirst = [...dispatches].reverse();
    const live = newestFirst.find((d) => d.state === "running" || d.state === "sending");
    const waiting = newestFirst.find((d) => isWorking(d.state));
    const target = live ?? (running ? undefined : waiting);
    return (
      <PageFrame
        title={member?.name ?? child.title}
        logo={member && <EditableBot look={member.look} name={member.name} onEdit={member.onEdit} />}
        meta={(
          <>
            {child.kind === "todo" && <Badge tone="neutral">{t.todoMark}</Badge>}
            <Badge color={domains.colorOf(child.domain)}>{domains.shortOf(child.domain)}</Badge>
            {failed ? <TopicStateText status="failed" text={all.crews.notPassed} /> : <TopicStateText status={childStatus(child)} />}
          </>
        )}
        back={<BackLink label={source ? t.from(source) : t.backTip} onClick={() => onOpenSource(child.parent_chat)} />}
        actions={(
          <>
            {changesButton}
            {(target || running) && (
              <Button variant="danger-ghost" size="sm" loading={busy === "stop"} disabled={busy !== null} onClick={() => (target ? void act("stop", target.id) : stop())}>
                <Square className="h-3 w-3" aria-hidden="true" />{t.stop}
              </Button>
            )}
            {child.state === "failed" && last && canRetryDispatch(last.state) && !running && (
              <Button variant="secondary" size="sm" loading={busy === "retry"} disabled={busy !== null} onClick={() => void act("retry", last.id)}>
                <RotateCcw className="h-3.5 w-3.5" aria-hidden="true" />{t.retry}
              </Button>
            )}
            {child.kind === "todo" ? (
              child.todo_id && onOpenTodo && (
                <Button variant="secondary" size="sm" onClick={() => onOpenTodo(child.domain, child.todo_id!)}>
                  <ArrowUpRight className="h-3.5 w-3.5" aria-hidden="true" />{t.openTodo}
                </Button>
              )
            ) : !member && (
              <Button variant="secondary" size="sm" loading={busy === "save"} disabled={busy !== null || saved} onClick={() => void saveAsTodo(latest)}>
                <ListPlus className="h-3.5 w-3.5" aria-hidden="true" />{saved ? t.savedAsTodo : t.saveAsTodo}
              </Button>
            )}
            {member && <CrewTabs tab={member.tab} onTab={member.onTab} />}
          </>
        )}
      >
        {/* Only hidden under the profile: the thread keeps its place. */}
        <div className={member?.tab === "profile" ? "hidden" : "contents"}><BotProvider value={bot}>{body}</BotProvider></div>
        {member?.tab === "profile" && member.profile}
      </PageFrame>
    );
  };

  // A dispatch that waits for a free place, or never started, is not part of the session.
  const pending = dispatches.filter((d) => d.state === "waiting" || (d === last && (d.state === "not_started" || (!child.proposal_id && d.state !== "completed"))));
  if (child.kind === "session" && !child.proposal_id) {
    return frame({ running: false, stop: () => {}, latest: null, changesButton: null }, (
      <>
      <div className="min-h-0 flex-1 overflow-y-auto px-4 py-6 sm:px-6">
        <div className={cn("mx-auto space-y-5", WIDTH)}>
          {member?.before}
          {pending.map((d) => <PendingDispatch key={d.id} dispatch={d} />)}
          {pending.length === 0 && <Notice>{problem ? t.loadFailed : loaded ? t.neverRan : t.loading}</Notice>}
          {member?.after}
        </div>
      </div>
      {loaded && !isWorking(child.state) && member?.box}
      </>
    ));
  }
  return (
    <SessionView
      title={child.title} domain={child.domain} todoId={child.kind === "todo" ? child.todo_id ?? undefined : undefined} proposalId={child.kind === "todo" ? undefined : child.proposal_id ?? undefined}
      sig={sessionSig(child)} pending={pending} plan={plan} hint={member && all.crews.toMember(member.name)} member={member}
      onOpenMessage={onOpenMessage} onChanged={changed} onToast={onToast} frame={frame}
    />
  );
}

function MemberBot({ look, children }: { look: BotLook; children: ReactNode }) {
  const bot = useMemo(() => ({ look }), [look]);
  return <BotProvider value={bot}>{children}</BotProvider>;
}

const sessionSig = (c: ChildView) => `${c.proposal_id ?? ""}|${c.state}|${c.updated_at}`;

/** What the workspace shows instead of the chat while a child topic, or the session of an old task, is open. */
export function ChildTopicPage({ topic, ...rest }: ChildTopicPageProps) {
  const t = useT().ask;
  if (topic.kind === "child") return <ChildTopicView key={topic.id} id={topic.id} {...rest} />;
  if (topic.kind === "member") {
    const { member } = rest;
    return member && (
      <PageFrame title={member.name} logo={<EditableBot look={member.look} name={member.name} onEdit={member.onEdit} />} back={<BackLink label={t.topics.from(rest.sourceTitle(member.leadChat))} onClick={() => rest.onOpenSource(member.leadChat)} />} actions={<CrewTabs tab={member.tab} onTab={member.onTab} />}>
        {member.tab === "profile" ? member.profile : <MemberBot look={member.look}>{member.firstTalk}</MemberBot>}
      </PageFrame>
    );
  }
  const { onOpenSource, onOpenMessage, onChanged, onToast } = rest;
  return (
    <SessionView
      key={topic.proposalId} title={topic.title} domain={topic.domain} proposalId={topic.proposalId} sig="" pending={[]} plan={null}
      onOpenMessage={onOpenMessage} onChanged={onChanged} onToast={onToast}
      frame={({ changesButton }, body) => (
        <PageFrame title={topic.title} meta={<Badge tone="neutral">{t.topics.oldTask}</Badge>} back={<BackLink label={t.topics.backTip} onClick={() => onOpenSource()} />} actions={changesButton}>
          {body}
        </PageFrame>
      )}
    />
  );
}
