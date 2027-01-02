import {
  useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState,
  type DragEvent,
} from "react";
import { AnimatePresence, motion } from "motion/react";
import {
  ArrowUpRight, ChevronDown, ClipboardList, Compass,
  Layers, ListChecks, Maximize2, Paperclip, ShieldAlert, Sparkles, Wrench, X,
} from "lucide-react";
import { settingsSectionRequest } from "../../configBus";
import { DOM_CLS, domStyle, isSingleSpace, useDomains } from "../../domains";
import { useT, type Messages } from "../../i18n";
import type { ChatPermissionMode, ChatSessionSummary, DomainId, DomainScope } from "../../types";
import { cn } from "../../utils/cn";
import { readJsonStorage, writeJsonStorage } from "../../utils/common";
import { FAST_EASE, SPRING_POP } from "../../utils/motion";
import { formatWhen } from "../../utils/todoMeta";
import type { ToastFn } from "../../utils/useTodoActions";
import { focusEnd } from "../composer/focusEnd";
import { QueuedMessages } from "../composer/QueuedMessages";
import { sendAction, type SendSituation } from "../composer/sendAction";
import { useSteerMode } from "../composer/steerMode";
import { useReplyDraft } from "../html-view/useReplyDraft";
import { noteTitle } from "../notes/noteTitle";
import { SaveToObsidianDialog, type SaveToObsidianSource } from "../notes/SaveToObsidianDialog";
import { Badge, Button, Tooltip, useConfirm } from "../ui";
import { ComposerBox, ShareBar } from "./AskComposerParts";
import { InteractiveZenoButton, MessageItem, type MessageCtx } from "./AskMessageRow";
import {
  imageAttachments, isReadyAttachment, joinDraftText, resendAttachments,
} from "./chatAttachments";
import { CrewDelivery } from "./crews/CrewDelivery";
import { BotProvider, leadLook } from "./crews/crewLooks";
import { CrewTabs, LeadHeader, LeadProfile, memberPage } from "./crews/CrewProfile";
import { deliveriesOf } from "./crews/crewRows";
import { EditBotDialog, NewBotDialog } from "./crews/BotDialogs";
import { useCrews } from "./crews/useCrews";
import { engineSupportsLiveSteer } from "./engineDisplay";
import { EnginePicker } from "./EnginePicker";
import { ContextUsagePill } from "./ContextUsagePill";
import { tabOf, type ListTab } from "./sessionTabs";
import { SessionSidebar, SessionSwitcher } from "./SessionRail";
import { AskVoiceComposerBridge } from "../voice/VoiceControls";
import { isThreadMessage, queuedMessage, sessionLabel } from "./askModelHelpers";
import { ChildTopicPage } from "./ChildTopicPage";
import { isUnfinished } from "./childTopics";
import { latestQuestion } from "./choice";
import { ImageLightbox } from "./ImageLightbox";
import { QuestionPanel } from "./QuestionPanel";
import { TopicAnnouncer } from "./TopicAnnouncer";
import { TopicActionsProvider, type TopicActions } from "./useChildTopics";
import type { PlanTopic } from "./usePlanApproval";
import { useQuestionDock } from "./useQuestionDock";
import { useShareSelection, withQuestion } from "./useShareSelection";
import { type AskMessage, type AskZenoController } from "./useAskZeno";

export interface AskZenoWorkspaceProps {
  controller: AskZenoController;
  mode: "page" | "drawer";
  onClose?: () => void;
  onExpandToPage?: () => void;
  domainScope?: DomainScope;
  onOpenMessage: (domain: DomainId, id: string) => void;
  onToast: ToastFn;
  onTodoChanged?: () => void;
  onOpenTodo?: (domain: DomainId, todoId: string) => void;
  /** Changes when the layout was reset: the topic list then reads its width again. */
  layoutResetNonce?: number;
}

const SETUP_ICONS = [Layers, Compass, Sparkles, Wrench];
const ALL_ICONS = [Compass, ShieldAlert, ClipboardList, ListChecks];
const DOMAIN_ICONS = [ClipboardList, Compass, Sparkles, ListChecks];
const TODO_ICONS = [ListChecks, Sparkles, ShieldAlert, Compass];

const dayOf = (at: string) => new Date(at).toDateString();

function buildSuggestions(t: Messages["ask"]["suggestions"], domain: string, hasDomains: boolean, todoId?: string, todoTitle?: string) {
  const l = todoTitle || todoId || "";
  if (todoId) return t.todo.map((s, i) => ({ Icon: TODO_ICONS[i], title: s.title, description: s.description, prompt: s.prompt(l) }));
  if (!hasDomains) return t.setup.map((s, i) => ({ Icon: SETUP_ICONS[i], ...s }));
  const [rows, icons] = domain === "all" ? [t.all, ALL_ICONS] : [t.domain, DOMAIN_ICONS];
  return rows.map((s, i) => ({ Icon: icons[i], ...s }));
}

export function AskZenoWorkspace({
  controller, mode, onClose, onExpandToPage, domainScope = "all", onOpenMessage, onToast, onTodoChanged, onOpenTodo, layoutResetNonce,
}: AskZenoWorkspaceProps) {
  const domains = useDomains();
  const tt = useT(), t = tt.ask;
  const {
    sessions, unreadIds, isNewDraft, canUnbindTodo,
    selectSession, createNewSession, deleteSession, renameSession, pinSession, setSessionUnread, enterView,
    activeDomain, sessionId, todoId, todoTitle, messages: sessionMessages, hasOlder, loadingOlder, loadOlder,
    updateDraft, input, setInput, streaming, sendMessage,
    attachments, addFiles, removeAttachment, takeAttachments, queue, queueSupported, queueAction, queueMessage, removeQueued, moveQueued, sendQueuedNow, resumeQueue,
    edit, cancelEdit, editQueued, editMessage, submitEdit,
    steerMessage, handoffToSession, syncSubagents,
    stopStreaming, stopBackgroundRun, clearBoundTodo, decidePermission, topics, refreshSessions,
    engines, enginePref, chooseEnginePref, refreshEngines,
    chatPermissionMode, savingPermissionMode, setChatPermissionMode,
  } = controller;

  const [picked, setPicked] = useState<{ tab: ListTab; at: string } | null>(null);
  const [railOpen, setRailOpen] = useState<boolean>(() => readJsonStorage<boolean>("zeno.ask.railOpen", true));
  const toggleRail = useCallback(() => {
    setRailOpen((prev) => {
      const next = !prev;
      writeJsonStorage("zeno.ask.railOpen", next);
      return next;
    });
  }, []);

  const messages = useMemo(
    () => sessionMessages.filter(isThreadMessage),
    [sessionMessages],
  );

  const choiceMeta = useMemo(() => {
    const replies = new Map<string, string>();
    let lastAsst: string | undefined, pending: string[] = [];
    let asked: AskMessage | undefined, lastAsked: AskMessage | undefined;
    for (const m of messages) {
      if (m.role === "assistant") { lastAsst = m.id; lastAsked = asked; pending.push(m.id); }
      else if (m.role === "user") { asked = m; for (const id of pending) replies.set(id, m.content); pending = []; }
      // A report turn between a question and its answer leaves the question open.
      else if (m.role === "subagent_report") asked = undefined;
    }
    /** `lastAsked`: the owner's message the latest reply answers. */
    return { lastAsst, lastAsked, replies };
  }, [messages]);

  const share = useShareSelection({ messages, resetKey: sessionId, domainShort: (id) => domains.byId[id]?.short_label, replies: choiceMeta.replies, onToast });
  const selecting = share.selected !== null;

  const { confirm, dialog: confirmDialog } = useConfirm();
  useEffect(() => {
    const leaveView = enterView();
    void refreshSessions();
    return leaveView;
  }, [enterView, refreshSessions]);

  const [showScrollBottom, setShowScrollBottom] = useState(false);
  const workspaceRef = useRef<HTMLDivElement>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const nearBottomRef = useRef(true);
  const composerRef = useRef<HTMLTextAreaElement>(null);
  const [lightboxTarget, setLightboxTarget] = useState<{ messageId: string; index: number } | null>(null);
  const lightbox = lightboxTarget ? imageAttachments(sessionMessages.find((m) => m.id === lightboxTarget.messageId)?.attachments)[lightboxTarget.index] ?? null : null;
  const [dragging, setDragging] = useState(false);
  const dragDepthRef = useRef(0);

  const isCompact = mode === "drawer";
  const hasDomains = domains.list.length > 0;
  // Single-space mode: one domain, so the scope stays on "all" and no scope chip is shown.
  const single = isSingleSpace(domains.list);
  const domainMeta = activeDomain === "all" ? undefined : domains.byId[activeDomain];
  // Message links need a concrete domain; in single-space mode that is the sole domain.
  let scopeForLinks = domainScope;
  if (activeDomain !== "all") scopeForLinks = activeDomain;
  else if (single && domains.list[0]) scopeForLinks = domains.list[0].id;
  const suggestions = useMemo(() => buildSuggestions(t.suggestions, activeDomain, hasDomains, todoId, todoTitle), [t, activeDomain, hasDomains, todoId, todoTitle]);
  const supportsLiveSteer = useMemo(() => engineSupportsLiveSteer(enginePref, engines), [enginePref, engines]);
  const steerMode = useSteerMode();
  const situation: SendSituation = { editing: edit !== undefined, running: streaming, steerLive: supportsLiveSteer, mode: steerMode, hasAttachments: attachments.length > 0 };
  const actionOf = (alt: boolean) => sendAction(situation, alt);

  const scrollToBottom = useCallback((behavior: ScrollBehavior = "smooth") => {
    const el = scrollRef.current;
    if (el) el.scrollTo({ top: el.scrollHeight, behavior });
  }, []);

  const hasMessages = messages.length > 0;
  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    nearBottomRef.current = true;
    el.scrollTop = el.scrollHeight;
  }, [sessionId, hasMessages]);

  // Older messages are added above: keep the row that was first on screen where it was.
  const anchorRef = useRef<{ el: Element; top: number } | null>(null);
  useLayoutEffect(() => {
    const el = scrollRef.current, anchor = anchorRef.current;
    anchorRef.current = null;
    if (el && anchor?.el.isConnected) el.scrollTop += anchor.el.getBoundingClientRect().top - anchor.top;
  }, [messages]);
  const showOlder = () => void loadOlder(() => {
    const first = contentRef.current?.querySelector("[data-msg]");
    nearBottomRef.current = false;
    if (first) anchorRef.current = { el: first, top: first.getBoundingClientRect().top };
  });

  useEffect(() => {
    const el = scrollRef.current, content = contentRef.current;
    if (!el || !content || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(() => { if (nearBottomRef.current) el.scrollTop = el.scrollHeight; });
    ro.observe(content);
    ro.observe(el);
    return () => ro.disconnect();
  }, [hasMessages]);

  function handleScroll() {
    const el = scrollRef.current;
    if (!el) return;
    const near = el.scrollHeight - el.scrollTop - el.clientHeight < 72;
    nearBottomRef.current = near;
    setShowScrollBottom(!near && el.scrollHeight > el.clientHeight + 80);
  }

  // The questions and plans that wait for the owner, docked on the message box.
  const activeSession = isNewDraft ? undefined : sessions.find((s) => s.id === sessionId);
  const inCrew = Boolean(activeSession?.crew);
  const question = useMemo(() => (streaming ? null : latestQuestion(messages, inCrew)), [inCrew, messages, streaming]);
  const plans = useMemo<PlanTopic[]>(() => (activeSession?.children ?? []).flatMap((c) => (
    c.state === "needs_owner" && c.proposal_id ? [{ id: c.id, title: c.title, domain: c.domain, proposalId: c.proposal_id }] : []
  )), [activeSession]);
  const asked = useQuestionDock({
    question, plans, text: input, clearText: () => setInput(""),
    hasAttachments: attachments.length > 0, blocked: attachments.some((a) => !isReadyAttachment(a)),
    sendReply: (text) => {
      const items = takeAttachments();
      setInput("");
      nearBottomRef.current = true;
      void sendMessage(text, { attachments: items, restoreText: true });
    },
    onPlanAnswered: () => void refreshSessions(), onToast,
  });
  // The message box holds another message while one is being changed: the question waits.
  const dock = edit ? { ...asked, step: null } : asked;
  const viewPlan = (childId: string) => { if (plans.some((p) => p.id === childId)) dock.showPlan(childId); else topics.openChild(childId); };
  const viewPlanRef = useRef(viewPlan);
  viewPlanRef.current = viewPlan;
  const crews = useCrews({ sessions, refreshSessions, topics, activeId: isNewDraft ? null : sessionId, onSelect: selectSession, confirm, onToast });
  const { lookOf } = crews;
  const { byId, openChild, openOld, stop: stopChild, retry: retryChild } = topics;
  const topicActions = useMemo<TopicActions>(
    () => ({ byId, openChild, openOld, stop: stopChild, retry: retryChild, memberLook: lookOf, viewPlan: (id) => viewPlanRef.current(id) }),
    [byId, lookOf, openChild, openOld, retryChild, stopChild],
  );
  const openTopic = crews.covering;
  /** The lead's profile, or a child topic, is shown instead of the chat. */
  const covered = openTopic !== null || (crews.lead !== null && crews.tab === "profile");
  const look = crews.chat ? leadLook(crews.chat.id, crews.chat.logo) : undefined;
  const bot = useMemo(() => ({ look }), [look]);
  const deliveries = selecting ? [] : deliveriesOf(crews.chat?.lead, streaming);

  const runPrompt = (prompt: string) => { nearBottomRef.current = true; void sendMessage(prompt); };
  const submitCurrentInput = (alt = false) => {
    const msg = input.trim();
    if (attachments.some((a) => !isReadyAttachment(a)) || (!msg && !attachments.length)) return;
    if (edit) { nearBottomRef.current ||= edit.kind === "sent"; void submitEdit(); return; }
    // What is typed under a plan is about the plan, also while Zeno is still writing.
    if ((!streaming || dock.step?.kind === "plan") && dock.submitText()) return;

    const action = actionOf(alt);
    if (action === "queue") {
      if (!queueSupported) { onToast(t.ctl.queueUnsupported, { tone: "error" }); return; }
      if (sendAction({ ...situation, hasAttachments: false }, alt) === "steer") onToast(t.composer.steerTextOnly, { tone: "warning" });
    }
    const items = takeAttachments();
    setInput("");
    nearBottomRef.current = true;
    if (action === "queue") void queueMessage(msg, items);
    else if (action === "steer") void steerMessage(msg);
    // During a reply this stops it first.
    else void sendMessage(msg, { attachments: items, restoreText: true });
  };

  const startQueuedEdit = (id: string) => { const opened = editQueued(id); if (opened) focusEnd(composerRef); return opened; };
  const editLastQueued = () => { const last = queue?.items.at(-1); return !edit && last !== undefined && startQueuedEdit(last.id); };
  const startMessageEdit = (id: string) => { if (editMessage(id)) focusEnd(composerRef); };

  const retryLast = () => {
    const asked = choiceMeta.lastAsked;
    if (!asked || streaming) return;
    // A message that never reached the server went back to the composer: send it from there, not twice.
    if (input.trim() === asked.content.trim() && (input.trim() || attachments.length)) { submitCurrentInput(); return; }
    nearBottomRef.current = true;
    void sendMessage(asked.content, { attachments: resendAttachments(asked.attachments) });
  };

  const handleNewSession = useCallback(() => {
    if (isNewDraft && messages.length === 0) {
      topics.close();
      composerRef.current?.focus();
      return;
    }
    createNewSession();
    requestAnimationFrame(() => composerRef.current?.focus());
  }, [createNewSession, isNewDraft, messages.length, topics.close]);
  const handleDeleteSession = useCallback(async (s: ChatSessionSummary) => {
    const finished = (s.children ?? []).filter((c) => !isUnfinished(c.state)), unfinished = (s.children?.length ?? 0) - finished.length;
    if (unfinished > 0) { onToast(t.sessions.deleteBlocked(unfinished), { tone: "warning" }); return; }
    const ok = await confirm({
      title: t.sessions.deleteConfirmTitle,
      description: [
        t.sessions.deleteConfirmDesc(Boolean(s.running)),
        finished.length > 0 && t.sessions.deleteFinishedChildrenDesc(finished.length),
      ].filter(Boolean).join(" "),
      confirmText: tt.common.delete, cancelText: tt.common.cancel, tone: "danger",
    });
    if (!ok || !(await deleteSession(s.id))) return;
    const open = topics.openRef.current;
    if (open?.kind === "child" && finished.some((c) => c.id === open.id)) topics.close();
  }, [confirm, deleteSession, onToast, topics.close, topics.openRef, t.sessions, tt.common.cancel, tt.common.delete]);
  const resumeQueued = () => { nearBottomRef.current = true; void resumeQueue(); };
  const hasFiles = (e: DragEvent) => Array.from(e.dataTransfer.types).includes("Files");
  const dropHandlers = selecting || covered ? {} : {
    onDragEnter: (e: DragEvent<HTMLDivElement>) => { if (!hasFiles(e)) return; e.preventDefault(); dragDepthRef.current += 1; setDragging(true); },
    onDragOver: (e: DragEvent<HTMLDivElement>) => { if (!hasFiles(e)) return; e.preventDefault(); e.dataTransfer.dropEffect = "copy"; },
    onDragLeave: (e: DragEvent<HTMLDivElement>) => { if (!hasFiles(e)) return; dragDepthRef.current = Math.max(0, dragDepthRef.current - 1); if (!dragDepthRef.current) setDragging(false); },
    onDrop: (e: DragEvent<HTMLDivElement>) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      dragDepthRef.current = 0; setDragging(false);
      addFiles(Array.from(e.dataTransfer.files));
    },
  };

  const startShare = (id: string) => {
    if (streaming) { onToast(t.shareBar.busy, { tone: "warning" }); return; }
    share.start(withQuestion(messages, id, (m) => m.role === "user" || m.role === "subagent_report"));
  };

  const openBrainSettings = useCallback(() => { if (mode === "drawer") onClose?.(); settingsSectionRequest.emit("brain"); }, [mode, onClose]);

  const handleSelectChatPermissionMode = useCallback(async (nextMode: ChatPermissionMode) => {
    if (nextMode === chatPermissionMode) return;
    if (nextMode === "full_access") {
      const ok = await confirm({
        title: t.fullAccessConfirm.title,
        description: t.fullAccessConfirm.description,
        confirmText: t.fullAccessConfirm.confirm, cancelText: tt.common.cancel, tone: "danger",
      });
      if (!ok) return;
    }
    void setChatPermissionMode(nextMode);
  }, [chatPermissionMode, confirm, setChatPermissionMode, t, tt]);

  const [saveNoteSource, setSaveNoteSource] = useState<SaveToObsidianSource | null>(null);
  const saveToObsidian = (id: string, body: string) => {
    const idx = messages.findIndex((m) => m.id === id);
    const asked = messages.slice(0, Math.max(0, idx)).filter((m) => m.role === "user" && m.content.trim()).at(-1);
    setSaveNoteSource({
      domain: activeDomain !== "all" ? activeDomain : undefined,
      title: noteTitle(body, todoTitle, asked?.content),
      content: body,
      sourceKind: "ask_zeno",
      todoId: todoId ?? undefined,
    });
  };

  const draftReply = useReplyDraft(setInput, composerRef);
  const latestRef = useRef({ startMessageEdit, draftReply, onOpenMessage, scopeForLinks, retryLast, decidePermission, updateDraft, stopBackgroundRun, openBrainSettings, onToast, onTodoChanged, startShare, saveToObsidian, handoffToSession, syncSubagents, sessionId });
  latestRef.current = { startMessageEdit, draftReply, onOpenMessage, scopeForLinks, retryLast, decidePermission, updateDraft, stopBackgroundRun, openBrainSettings, onToast, onTodoChanged, startShare, saveToObsidian, handoffToSession, syncSubagents, sessionId };
  const openImage = useCallback((messageId: string, index: number) => setLightboxTarget({ messageId, index }), []);
  const canOpenMsg = scopeForLinks !== "all";
  const ctx = useMemo<MessageCtx>(() => {
    const L = () => latestRef.current;
    return {
      onMsgId: canOpenMsg ? (id) => { const { scopeForLinks: sc, onOpenMessage: open } = L(); if (sc !== "all") open(sc, id); } : undefined,
      domainShort: (id) => domains.byId[id]?.short_label,
      draftReply: (text) => L().draftReply(text),
      editMessage: (id) => L().startMessageEdit(id),
      retryLast: () => L().retryLast(),
      decidePermission: (requestId, decision, extra) => L().decidePermission(requestId, decision, extra),
      updateDraft: (next) => L().updateDraft(next),
      stopBackgroundRun: (messageId, runSessionId) => L().stopBackgroundRun(messageId, runSessionId),
      openBrainSettings: () => L().openBrainSettings(),
      onToast: (...args) => L().onToast(...args),
      onTodoChanged: () => L().onTodoChanged?.(),
      toggleSelect: share.toggle,
      startShare: (id) => L().startShare(id),
      saveToObsidian: (id, body) => L().saveToObsidian(id, body),
      openImage,
      handoffToSession: (messageId) => L().handoffToSession(messageId),
      sessionId: () => L().sessionId,
      syncSubagents: (sid, followupStarted) => L().syncSubagents(sid, followupStarted),
    };
  }, [canOpenMsg, domains, share.toggle, openImage]);

  const latestContextUsage = [...sessionMessages].reverse().find((m) => m.role === "assistant" && m.status !== "running")?.contextUsage;
  const composerShared = {
    value: input, onChange: setInput, onSubmit: submitCurrentInput, onStop: stopStreaming, actionOf,
    edit, onCancelEdit: cancelEdit, onEditLast: editLastQueued,
    streaming, placeholder: !dock.step || dock.collapsed ? (crews.chat ? tt.crews.toLead : t.composer.placeholder) : dock.step.kind === "plan" ? t.plan.placeholder : t.choice.ownWordsPlaceholder, inputRef: composerRef,
    attachments, onAddFiles: addFiles, onRemoveAttachment: removeAttachment,
    enginePicker: (
      <>
        <EnginePicker
          engines={engines} value={enginePref} onChange={chooseEnginePref} onOpen={() => void refreshEngines()} disabled={streaming}
          chatPermissionMode={chatPermissionMode} savingPermissionMode={savingPermissionMode}
          onSelectPermissionMode={(next) => void handleSelectChatPermissionMode(next)} onOpenBrainSettings={openBrainSettings}
        />
        <ContextUsagePill usage={latestContextUsage} />
      </>
    ),
    // Not while something hides this composer, and per session: a recording never ends up in another input.
    rightExtra: !covered && (
      <AskVoiceComposerBridge
        key={sessionId}
        input={input}
        attachmentsCount={attachments.length}
        streaming={streaming}
        setInput={setInput}
        onAutoSend={(text) => {
          if (edit) { setInput((prev) => joinDraftText(prev, text)); return; }
          nearBottomRef.current = true;
          void sendMessage(text, { restoreText: true });
        }}
        onFocusInput={() => composerRef.current?.focus()}
        onToast={onToast}
      />
    ),
  };

  const { member } = crews;
  // Opening something shows the list it is in; a tab picked by hand stays until then.
  const openKey = `${isNewDraft ? "" : sessionId}|${openTopic ? openTopic.kind === "child" ? openTopic.id : openTopic.kind : ""}`;
  // Something else was opened since: coming back here later shows its own list again.
  if (picked && picked.at !== openKey) setPicked(null);
  const tab = picked?.at === openKey ? picked.tab : tabOf(sessions, isNewDraft ? null : sessionId, openTopic);
  const sessionListProps = {
    tab, onTab: (next: ListTab) => setPicked({ tab: next, at: openKey }),
    sessions, activeId: sessionId, isNewDraft, streaming, unreadIds,
    onSelect: selectSession, onNew: () => { setPicked(null); handleNewSession(); }, onDelete: (s: ChatSessionSummary) => void handleDeleteSession(s), onRename: renameSession,
    onPin: (id: string, pinned: boolean) => void pinSession(id, pinned), onSetUnread: setSessionUnread,
    openTopic: openTopic && (openTopic.kind === "child" ? { id: openTopic.id, title: topics.byId.get(openTopic.id)?.title ?? "" } : { title: openTopic.kind === "old" ? openTopic.title : member?.name ?? "" }),
    onOpenChild: topics.openChild, onRemoveChild: (id: string) => void topics.remove(id), onRenameChild: topics.rename, crews: crews.list,
  };
  const sourceTitle = (id: string) => { const s = sessions.find((x) => x.id === id); return s ? sessionLabel(s) : ""; };

  const queued = useMemo(() => (queue?.items ?? []).map((item) => queuedMessage(sessionId, item)), [queue, sessionId]);
  const queuedMessages = (
    <QueuedMessages
      items={queued}
      pausedNote={queue?.paused ? (queue.pause_reason && t.queue.pause[queue.pause_reason]) || t.queue.paused : undefined}
      resuming={queueAction === "resume"} busyId={queueAction}
      editingId={edit?.kind === "queued" ? edit.id : undefined}
      sendNowTip={(m) => (!streaming ? "" : supportsLiveSteer && !m.files.length ? t.composer.steer : t.composer.interrupt)}
      onResume={resumeQueued} onSendNow={(id) => { nearBottomRef.current = true; void sendQueuedNow(id); }}
      onEdit={startQueuedEdit} onCancelEdit={cancelEdit} onRemove={(id) => void removeQueued(id)} onMove={(id, to) => void moveQueued(id, to)}
    />
  );
  const editedAt = edit?.kind === "sent" ? messages.findIndex((m) => m.id === edit.id) : -1;

  const domainChip = single || openTopic || crews.lead ? null : domainMeta ? (
    <Tooltip side="bottom" content={t.header.domainTip(domainMeta.label)}>
      <span className={`inline-flex cursor-default items-center gap-1.5 rounded-chip px-2 py-0.5 text-xs font-medium leading-4 ${DOM_CLS.chip}`} style={domStyle(domainMeta.color)}>
        <span className={`size-1.5 rounded-full ${DOM_CLS.dot}`} />{domainMeta.label} · {t.header.focus}
      </span>
    </Tooltip>
  ) : (
    <Tooltip side="bottom" content={t.header.allTip}>
      <Badge tone="neutral" className="cursor-default">{tt.common.all}</Badge>
    </Tooltip>
  );

  const leadTabs = crews.lead && <CrewTabs tab={crews.tab} onTab={crews.setTab} />;
  const threadMaxW = isCompact ? "max-w-full" : "max-w-[clamp(760px,80cqi,1200px)]";
  const welcomeMaxW = isCompact ? "max-w-full" : "max-w-[clamp(660px,68cqi,920px)]";

  return (
    <TopicActionsProvider value={topicActions}>
    <div ref={workspaceRef} className="beautiful-ui flex h-full min-h-0 flex-1 overflow-hidden bg-surface text-ink">
      {!isCompact && <SessionSidebar key={layoutResetNonce} containerRef={workspaceRef} open={railOpen} onToggle={toggleRail} {...sessionListProps} />}
      <div className="@container relative flex min-w-0 flex-1 flex-col overflow-hidden bg-surface" {...dropHandlers}>
        <AnimatePresence>
          {dragging && (
            <motion.div
              aria-hidden="true"
              initial={{ opacity: 0, scale: 0.985 }}
              animate={{ opacity: 1, scale: 1 }}
              exit={{ opacity: 0, scale: 0.985 }}
              transition={FAST_EASE}
              className="pointer-events-none absolute inset-3 z-30 flex items-center justify-center rounded-2xl border-2 border-dashed border-amber-400/80 bg-amber-50/88 backdrop-blur-xs"
            >
              <span className="inline-flex items-center gap-2 text-sm font-medium text-accent-ink">
                <Paperclip className="zeno-float h-4 w-4" />{t.composer.dropHint}
              </span>
            </motion.div>
          )}
        </AnimatePresence>
        {isCompact ? (
          <header className="flex shrink-0 items-center justify-between gap-2 border-b border-line bg-surface/90 px-4 py-2 backdrop-blur-xs">
            <div className="flex min-w-0 items-center gap-2">
              <InteractiveZenoButton size={26} busy={streaming} label="Zeno" className="group flex shrink-0 items-center justify-center rounded-lg p-0.5 transition active:scale-[0.95]" />
              <SessionSwitcher {...sessionListProps} />
              {domainChip}
            </div>
            <div className="flex shrink-0 items-center gap-1">
              {leadTabs}
              {onExpandToPage && <Tooltip content={t.header.expandTip} side="bottom"><Button variant="ghost" size="xs" onClick={onExpandToPage}><Maximize2 className="h-3.5 w-3.5" />{t.header.expand}</Button></Tooltip>}
              {onClose && <Button variant="ghost" size="icon-sm" onClick={onClose} aria-label={tt.common.close}><X className="h-4 w-4" /></Button>}
            </div>
          </header>
        ) : (
          <div className={cn("shrink-0 items-center justify-between gap-2 border-b border-line bg-surface/90 px-4 py-2 backdrop-blur-xs", railOpen ? "flex md:hidden" : "flex")}>
            <SessionSwitcher {...sessionListProps} showExpandRail={!railOpen} onExpandRail={toggleRail} />
            <div className="flex shrink-0 items-center gap-2">
              {domainChip}
              {streaming && (
                <span className="inline-flex items-center gap-1.5 rounded-chip border border-amber-200/80 bg-accent-tint px-2 py-0.5 text-xs font-medium leading-4 text-accent-ink">
                  <span className="size-1.5 animate-pulse rounded-full bg-amber-500" />{t.header.thinking}
                </span>
              )}
              {leadTabs}
            </div>
          </div>
        )}
        {crews.lead && !isCompact && railOpen && <LeadHeader row={crews.lead} crews={crews} />}

        {openTopic && (
          <ChildTopicPage
            topic={openTopic} member={memberPage(crews, onToast)} topics={topics} sourceTitle={sourceTitle}
            onOpenSource={(id) => { if (id) selectSession(id); else topics.close(); }}
            onOpenTodo={onOpenTodo} onOpenMessage={onOpenMessage} onChanged={() => void refreshSessions()} onTodoChanged={onTodoChanged} onToast={onToast}
          />
        )}
        {crews.lead && crews.tab === "profile" && <LeadProfile row={crews.lead} crews={crews} />}
        {/* Only hidden while something is shown instead: the chat keeps its place. */}
        <BotProvider value={bot}>
        <div className={cn("min-h-0 flex-1 flex-col", covered ? "hidden" : "flex")}>
        {todoId && (
          <div className="shrink-0 space-y-1.5 border-b border-line bg-page px-4 py-2 sm:px-6">
            <div className={`mx-auto flex ${threadMaxW} items-center justify-between gap-2 rounded-control border border-amber-200/80 bg-accent-tint px-2.5 py-1 text-xs text-accent-ink`}>
              <span className="truncate"><span className="opacity-70">{t.header.focusLabel}</span>{todoTitle || todoId}</span>
              {canUnbindTodo && <Tooltip content={t.header.unbind}><button type="button" onClick={clearBoundTodo} aria-label={t.header.unbind} className="shrink-0 rounded p-0.5 opacity-70 transition hover:bg-amber-200/50 hover:opacity-100"><X className="h-3 w-3" /></button></Tooltip>}
            </div>
          </div>
        )}

        {messages.length === 0 ? (
          <div className="flex min-h-0 flex-1 flex-col items-center justify-center overflow-y-auto px-5 py-8">
            <motion.div
              initial={{ opacity: 0, y: 6 }}
              animate={{ opacity: 1, y: 0 }}
              transition={FAST_EASE}
              className={`w-full space-y-6 ${welcomeMaxW}`}
            >
              <div className="flex flex-col items-center space-y-3 text-center">
                <InteractiveZenoButton key={crews.chat ? "bot" : "zeno"} size={isCompact ? 48 : 96} busy={streaming} label={t.welcome.greet} glow greets={!crews.chat} logoClassName="relative" className="relative flex items-center justify-center rounded-3xl p-2 transition active:scale-[0.96]" />
                <div className="space-y-1.5">
                  <h1 className={`font-semibold tracking-tight text-ink ${isCompact ? "text-base" : "text-xl"}`}>
                    {crews.chat ? tt.crews.welcome : todoId ? t.welcome.todoTitle : !hasDomains ? t.welcome.setupTitle : t.welcome.title}
                  </h1>
                  {!crews.chat && <p className="text-sm text-ink-3">
                    {!hasDomains && !todoId
                      ? t.welcome.setupSub
                      : activeDomain === "all"
                        ? (single ? t.welcome.singleSub : t.welcome.allSub)
                        : t.welcome.domainSub(domainMeta?.label ?? activeDomain)}
                  </p>}
                </div>
              </div>
              <div>
                {queuedMessages}
                <ComposerBox variant="welcome" {...composerShared} />
              </div>
              {!crews.chat && <div className="space-y-2">
                <div className="px-0.5 text-xs font-medium text-ink-3">{!hasDomains && !todoId ? t.welcome.setupStart : t.welcome.start}</div>
                <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                  {suggestions.map(({ Icon, title, description, prompt }) => (
                    <button
                      key={title}
                      type="button"
                      onClick={() => runPrompt(prompt)}
                      className="bui-suggestion-card group"
                    >
                      <span className="flex items-center gap-2">
                        <Icon className="h-4 w-4 text-ink-2 transition-colors group-hover:text-accent-ink" />
                        <span className="text-sm font-semibold text-ink">{title}</span>
                        <ArrowUpRight className="ml-auto h-3.5 w-3.5 -translate-x-0.5 translate-y-0.5 text-ink-3 opacity-0 transition group-hover:translate-x-0 group-hover:translate-y-0 group-hover:text-accent-ink group-hover:opacity-100" />
                      </span>
                      <span className="line-clamp-2 text-xs leading-relaxed text-ink-2">{description}</span>
                    </button>
                  ))}
                </div>
              </div>}
            </motion.div>
          </div>
        ) : (
          <>
            <div ref={scrollRef} onScroll={handleScroll} className="relative min-h-0 flex-1 overflow-y-auto px-4 pt-6 pb-10 sm:px-6">
              <div ref={contentRef} className={`mx-auto space-y-6 ${threadMaxW}`}>
                {hasOlder && (
                  <div className="flex justify-center">
                    <Button variant="ghost" size="xs" loading={loadingOlder} onClick={showOlder}>{t.showOlder}</Button>
                  </div>
                )}

                {messages.map((m, idx) => (
                  <div key={m.id} className={cn("space-y-6 transition-opacity", editedAt !== -1 && idx > editedAt && "opacity-40")}>
                    {idx > 0 && dayOf(m.at) !== dayOf(messages[idx - 1].at) && (
                      <div className="flex items-center gap-3 text-xs tabular-nums text-ink-3">
                        <span aria-hidden="true" className="h-px flex-1 bg-line" />{formatWhen(m.at, false)}<span aria-hidden="true" className="h-px flex-1 bg-line" />
                      </div>
                    )}
                    <MessageItem
                      editDisabled={streaming} editing={idx === editedAt}
                      m={m} replyText={choiceMeta.replies.get(m.id)}
                      asking={!selecting && dock.step !== null && question?.id === m.id}
                      canRetry={!streaming && m.id === choiceMeta.lastAsst && choiceMeta.lastAsked !== undefined}
                      isCompact={isCompact} chatPermissionMode={chatPermissionMode} ctx={ctx}
                      selecting={selecting} selected={share.selected?.has(m.id) ?? false}
                      next={crews.chat && m.id === choiceMeta.lastAsst && deliveries.map((d) => {
                        const row = crews.chat!, builder = row.members.find((x) => x.id === d.member_id), repo = row.crew?.other_repos?.length || deliveries.length > 1 ? d.repo : undefined;
                        return (
                          <CrewDelivery
                            key={d.proposal_id} delivery={d} repo={repo} disabled={deliveries.some((x) => x.sent?.running)}
                            title={repo ? `${row.name} · ${repo}` : row.name} member={builder?.name ?? ""} confirm={confirm} onToast={onToast}
                            onSent={() => void refreshSessions()} onOpenMember={() => { if (builder) crews.openMember(row, builder); }}
                          />
                        );
                      })}
                      staggerOrder={Math.min(8, Math.max(0, messages.length - 1 - idx))}
                    />
                  </div>
                ))}
                {queuedMessages}
              </div>
            </div>

            <div className="relative flex min-h-0 flex-col bg-gradient-to-t from-surface via-surface to-surface/0 px-4 pt-2 pb-4 sm:px-6">
              <AnimatePresence>
                {showScrollBottom && !selecting && (
                  <motion.div
                    initial={{ opacity: 0, y: 10, scale: 0.9 }}
                    animate={{ opacity: 1, y: 0, scale: 1 }}
                    exit={{ opacity: 0, y: 8, scale: 0.9 }}
                    transition={SPRING_POP}
                    className="absolute -top-10 left-1/2 z-10 -translate-x-1/2"
                  >
                    <button
                      type="button" onClick={() => { nearBottomRef.current = true; scrollToBottom("smooth"); }}
                      aria-label={t.scrollBottom}
                      className="inline-flex items-center gap-1 rounded-full border border-stone-200/90 bg-surface/95 px-3 py-1 text-xs font-medium text-ink-2 shadow-md backdrop-blur-xs transition hover:border-amber-400/75 hover:text-ink focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none active:scale-95"
                    >
                      <ChevronDown className="h-3.5 w-3.5" aria-hidden="true" />
                      <span>{t.scrollBottom}</span>
                    </button>
                  </motion.div>
                )}
              </AnimatePresence>
              <div className={`mx-auto flex min-h-0 w-full flex-col ${threadMaxW}`}>
                {selecting && <ShareBar selection={share} />}
                {!selecting && !covered && <QuestionPanel dock={dock} />}
                {/* Only hidden: it holds a recording that is still being transcribed. */}
                <div className={selecting ? "hidden" : "shrink-0"}><ComposerBox variant="thread" {...composerShared} /></div>
              </div>
            </div>
          </>
        )}
        </div>
        </BotProvider>
      </div>
      {confirmDialog}
      <SaveToObsidianDialog open={saveNoteSource !== null} source={saveNoteSource} onClose={() => setSaveNoteSource(null)} onToast={onToast} />
      <TopicAnnouncer items={topics.children} />
      <ImageLightbox image={lightbox} onClose={() => setLightboxTarget(null)} />
      {crews.adding && <NewBotDialog {...crews.adding} onToast={onToast} />}
      {crews.editing && <EditBotDialog {...crews.editing} onToast={onToast} />}
    </div>
    </TopicActionsProvider>
  );
}
