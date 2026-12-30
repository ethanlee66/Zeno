import { Fragment, useState, type RefObject } from "react";
import {
  ChevronDown, Mail, MailOpen, PanelLeftClose, PanelLeftOpen, Pencil, Pin, PinOff, Plus, Trash2,
} from "lucide-react";
import { DOM_CLS, domStyle, isSingleSpace, useDomains } from "../../domains";
import { useT, type Messages } from "../../i18n";
import type { ChatSessionSummary } from "../../types";
import { cn } from "../../utils/cn";
import { readJsonStorage, writeJsonStorage } from "../../utils/common";
import { ZenoLogo } from "../ZenoLogo";
import { Button, ContextMenu, Popover, PopoverContent, PopoverTrigger, ResizeHandle, RunningSpinner, Tooltip, useResizableWidth } from "../ui";
import { TOPICS_WIDTH } from "./askLocalState";
import { ChildrenToggle, ChildTopicRows, FOCUS } from "./ChildTopicRows";
import { allChildren, isSettled, isWorking } from "./childTopics";
import { RenameInput } from "./RenameInput";
import { activeAt, groupTopics, rowTime, type TopicGroup } from "./topicGroups";
import { MAIN_SESSION_ID } from "./useAskZeno";

const COLLAPSED_KEY = "zeno.ask.collapsedTopics";

export interface SessionListProps {
  sessions: ChatSessionSummary[];
  activeId: string;
  isNewDraft: boolean;
  streaming: boolean;
  unreadIds: Set<string>;
  onSelect: (id: string) => void;
  onNew: () => void;
  onDelete: (session: ChatSessionSummary) => void;
  /** Resolves to false (with a toast) when the title was not saved. */
  onRename: (id: string, title: string) => Promise<boolean>;
  onPin: (id: string, pinned: boolean) => void;
  onSetUnread: (session: ChatSessionSummary, unread: boolean) => void;
  /** The child topic (or old task) shown instead of the chat. */
  openTopic: { id?: string; title: string } | null;
  onOpenChild: (id: string) => void;
  onRemoveChild: (id: string) => void;
  onRenameChild: (id: string, title: string) => Promise<boolean>;
}

/** The last column has one width in every row, so the arrows before it line up; wider text goes before the arrow. */
const END_CLS = "flex w-11 shrink-0 items-center justify-end pr-1.5 text-xs font-normal whitespace-nowrap text-stone-400 tabular-nums";

/** The mark in a row's last column; null when nothing is going on, or when the row's note says it. */
function sessionMark(t: Messages["ask"]["sessions"], { running, pendingPermission, unread }: { running?: boolean; pendingPermission?: boolean; unread?: boolean }) {
  if (pendingPermission) return null;
  if (running) return <Tooltip content={t.running}><RunningSpinner label={t.running} /></Tooltip>;
  if (unread) {
    return (
      <Tooltip content={t.unread}>
        <span role="img" className="inline-flex size-2 shrink-0 rounded-full bg-emerald-500" aria-label={t.unread} />
      </Tooltip>
    );
  }
  return null;
}

const toggled = (ids: string[], id: string) => (ids.includes(id) ? ids.filter((x) => x !== id) : [...ids, id]);

function SessionRows({
  sessions, activeId, isNewDraft, streaming, unreadIds, onSelect, onDelete, onRename, onPin, onSetUnread, openTopic, onOpenChild, onRemoveChild, onRenameChild, compact,
}: Omit<SessionListProps, "onNew"> & { compact?: boolean }) {
  const domains = useDomains();
  const t = useT().ask.sessions;
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [collapsed, setCollapsed] = useState<string[]>(() => { const saved = readJsonStorage<unknown>(COLLAPSED_KEY, []); return Array.isArray(saved) ? saved.map(String) : []; });
  /** Topics with only finished children start folded; these were opened. */
  const [doneOpen, setDoneOpen] = useState<string[]>([]);
  const toggleChildren = (id: string) => {
    const next = toggled(collapsed.filter((x) => x === id || sessions.some((s) => s.id === x)), id);
    setCollapsed(next); writeJsonStorage(COLLAPSED_KEY, next);
  };
  const toggleDone = (id: string) => setDoneOpen((ids) => toggled(ids, id));
  const childrenOf = (s: ChatSessionSummary, title: string) => {
    const rows = s.children ?? [];
    if (!rows.length) return { toggle: null, list: null };
    // The list folds by itself once all of it is done; the open child stays in view then.
    const allDone = rows.every(isSettled);
    const folded = allDone ? !doneOpen.includes(s.id) : collapsed.includes(s.id);
    const items = allDone && folded ? rows.filter((c) => c.id === openTopic?.id) : rows;
    return {
      toggle: <ChildrenToggle items={rows} collapsed={folded} onToggle={() => (allDone ? toggleDone : toggleChildren)(s.id)} />,
      list: items.length > 0 && (allDone || !folded) && (
        <ChildTopicRows
          items={items} sourceTitle={title} openId={openTopic?.id} compact={compact}
          onOpen={onOpenChild} onRemove={onRemoveChild} onRename={onRenameChild}
        />
      ),
    };
  };
  const main = sessions.find((s) => s.is_main || s.id === MAIN_SESSION_ID) ?? {
    id: MAIN_SESSION_ID, domain: "all" as const, title: t.main, created_at: "", updated_at: "",
    message_count: 0, is_main: true, running: activeId === MAIN_SESSION_ID && streaming,
  };
  const parallels = sessions.filter((s) => !s.is_main && s.id !== MAIN_SESSION_ID);
  const mainSelected = !openTopic && activeId === MAIN_SESSION_ID && !isNewDraft;
  const mainRunning = activeId === MAIN_SESSION_ID && !isNewDraft ? streaming || main.running : main.running;
  const mainMark = sessionMark(t, { running: mainRunning, pendingPermission: main.pending_permission, unread: unreadIds.has(MAIN_SESSION_ID) });
  const mainChildren = childrenOf(main, t.main);
  const now = new Date();
  const rowCls = (selected: boolean) => cn(
    "group flex items-center rounded-lg transition-colors",
    selected
      ? cn("font-medium text-stone-950", compact ? "bg-pill" : "bg-white shadow-pill-active")
      : "text-stone-700 hover:bg-pill/80 hover:text-stone-950 data-[state=open]:bg-pill/80",
  );
  /** One note at most, so the title keeps its room; the approval is what holds the queue up. */
  const note = (s: ChatSessionSummary) => {
    if (s.pending_permission) return <span className="shrink-0 text-xs font-medium text-amber-800">{t.waitingPermission}</span>;
    return !!s.queue_count && <span className="shrink-0 text-xs font-normal text-stone-500">{t.queued(s.queue_count)}</span>;
  };

  const topicRow = (s: ChatSessionSummary, group: TopicGroup) => {
    const current = activeId === s.id && !isNewDraft;
    const selected = current && !openTopic;
    const running = current ? streaming || s.running : s.running;
    const domLabel = s.domain !== "all" && !isSingleSpace(domains.list) ? (domains.byId[s.domain]?.short_label || domains.byId[s.domain]?.label) : undefined;
    const title = s.title?.trim() || t.untitled;
    if (renamingId === s.id) return <RenameInput key={s.id} title={title} label={t.rename} onSave={(next) => onRename(s.id, next)} onClose={() => setRenamingId(null)} />;
    const children = childrenOf(s, title), unread = unreadIds.has(s.id);
    const menu = [
      // A topic is stored with its first reply; before that there is nothing to pin.
      { icon: s.pinned ? PinOff : Pin, label: s.pinned ? t.unpin : t.pin, disabled: !s.message_count, onSelect: () => onPin(s.id, !s.pinned) },
      { icon: unread ? MailOpen : Mail, label: unread ? t.markRead : t.markUnread, disabled: selected, onSelect: () => onSetUnread(s, !unread) },
      { icon: Pencil, label: t.rename, disabled: running, takesFocus: true, onSelect: () => setRenamingId(s.id) },
      { icon: Trash2, label: t.delete, danger: true, separated: true, onSelect: () => onDelete(s) },
    ];
    return (
      <Fragment key={s.id}>
        <ContextMenu items={menu} label={t.menuOf(title)}>
          <div className={cn(rowCls(selected), "pr-1")}>
            <button
              type="button"
              aria-current={selected ? "page" : undefined}
              onClick={() => onSelect(s.id)}
              className={cn("flex h-8 min-w-0 flex-1 items-center gap-1.5 rounded-lg pl-2.5 text-left", FOCUS)}
            >
              <span className="min-w-0 truncate text-sm" title={title}>{title}</span>
              {domLabel && (
                <Tooltip content={domLabel}>
                  <span role="img" aria-label={domLabel} className={cn("size-1.5 shrink-0 rounded-full", DOM_CLS.dot)} style={domStyle(domains.colorOf(s.domain))} />
                </Tooltip>
              )}
              <span className="flex-1" />
              {note(s)}
            </button>
            {children.toggle}
            <span className={END_CLS}>
              {sessionMark(t, { running, pendingPermission: s.pending_permission, unread }) ?? rowTime(activeAt(s), now, group)}
            </span>
          </div>
        </ContextMenu>
        {children.list}
      </Fragment>
    );
  };

  return (
    <div className="space-y-3">
      <div>
        <div className={cn(rowCls(mainSelected), "pr-1")}>
          <button
            type="button"
            aria-current={mainSelected ? "page" : undefined}
            onClick={() => onSelect(MAIN_SESSION_ID)}
            className={cn("flex h-9 min-w-0 flex-1 items-center gap-2 rounded-lg pl-2 text-left", FOCUS)}
          >
            <ZenoLogo size={20} animated={false} trackCursor={false} />
            <span className="min-w-0 flex-1 truncate text-sm font-medium">{t.main}</span>
            {note(main)}
          </button>
          {mainChildren.toggle}
          {(mainMark || mainChildren.toggle) && <span className={END_CLS}>{mainMark}</span>}
        </div>
        {mainChildren.list}
      </div>

      {isNewDraft && (
        <div aria-current="page" className={cn(rowCls(true), "h-8 gap-2 px-2.5")}>
          <Plus className="h-3.5 w-3.5 shrink-0 text-brand" aria-hidden="true" />
          <span className="min-w-0 flex-1 truncate text-sm">{t.untitled}</span>
        </div>
      )}

      {groupTopics(parallels, now).map(({ group, items }) => {
        const name = group === "pinned" ? t.pinned : t.days[group];
        return (
          <section key={group} aria-label={name}>
            <h3 className="mb-1 px-2.5 text-xs font-medium text-stone-400">{name}</h3>
            <div className="space-y-px">{items.map((s) => topicRow(s, group))}</div>
          </section>
        );
      })}

      {!isNewDraft && parallels.length === 0 && (
        <p className="px-2.5 text-xs leading-relaxed text-stone-400">{t.emptyParallel}</p>
      )}
    </div>
  );
}

/** Counts background activity on sessions OTHER than the currently displayed one. */
function backgroundCounts(sessions: ChatSessionSummary[], activeId: string, isNewDraft: boolean, unreadIds: Set<string>, openTopic: SessionListProps["openTopic"]) {
  let running = 0, pendingPermission = 0, unread = 0;
  for (const s of sessions) {
    const isCurrent = !isNewDraft && !openTopic && s.id === activeId;
    if (isCurrent) continue;
    if (s.pending_permission) pendingPermission++;
    if (s.running) running++;
    if (unreadIds.has(s.id)) unread++;
  }
  for (const c of allChildren(sessions)) {
    if (c.id === openTopic?.id) continue;
    if (c.state === "needs_owner") pendingPermission++;
    else if (isWorking(c.state)) running++;
    else if (c.unseen) unread++;
  }
  return { running, pendingPermission, unread };
}

/** Left collapsible session rail for the full Ask Zeno page; `containerRef` is the row it shares with the chat. */
export function SessionSidebar({
  open, onToggle, containerRef, ...props
}: SessionListProps & { open: boolean; onToggle: () => void; containerRef: RefObject<HTMLElement | null> }) {
  const t = useT().ask.sessions;
  const { width, handleProps } = useResizableWidth({ ...TOPICS_WIDTH, containerRef });

  if (!open) return null;
  return (
    <>
      <aside style={{ width }} className="hidden shrink-0 flex-col bg-subtle md:flex">
        <div className="flex items-center justify-between gap-1.5 px-2 pt-2.5 pb-2">
          <Tooltip content={t.newChatTip} side="bottom">
            <Button variant="secondary" size="md" onClick={props.onNew} className="flex-1 justify-center hover:border-brand-border hover:bg-brand-tint/60">
              <Plus className="h-4 w-4" />{t.newChat}
            </Button>
          </Tooltip>
          <Tooltip content={t.toggleSidebar} side="bottom">
            <Button variant="ghost" size="icon-sm" onClick={onToggle} aria-label={t.toggleSidebar} className="h-8 w-8 text-stone-500 hover:text-stone-900">
              <PanelLeftClose className="h-4 w-4" />
            </Button>
          </Tooltip>
        </div>
        <div className="relative min-h-0 flex-1 overflow-y-auto px-2 pb-3">
          <SessionRows {...props} />
        </div>
      </aside>
      <ResizeHandle {...handleProps} label={t.resizeSidebar} className="hidden md:block" />
    </>
  );
}

/** Compact popover switcher + one-click "+ New chat" button for the drawer and collapsed/mobile page header. */
export function SessionSwitcher({
  sessions, activeId, isNewDraft, streaming, unreadIds, onSelect, onNew, onDelete, onRename, onPin, onSetUnread, openTopic, onOpenChild, onRemoveChild, onRenameChild, showExpandRail, onExpandRail,
}: SessionListProps & { showExpandRail?: boolean; onExpandRail?: () => void }) {
  const t = useT().ask.sessions;
  const [open, setOpen] = useState(false);
  const current = !isNewDraft ? sessions.find((s) => s.id === activeId) : undefined;
  const currentTitle = openTopic ? openTopic.title : isNewDraft
    ? t.untitled
    : (activeId === MAIN_SESSION_ID ? t.main : (current?.title?.trim() || t.untitled));
  const bg = backgroundCounts(sessions, activeId, isNewDraft, unreadIds, openTopic);
  const hasBgBadge = bg.pendingPermission > 0 || bg.running > 0 || bg.unread > 0;

  return (
    <div className="flex min-w-0 items-center gap-1">
      {showExpandRail && onExpandRail && (
        <Tooltip content={t.toggleSidebar} side="bottom">
          <button
            type="button"
            onClick={onExpandRail}
            aria-label={t.toggleSidebar}
            className="relative hidden size-7 shrink-0 items-center justify-center rounded-md text-stone-500 transition hover:bg-stone-200/60 hover:text-stone-900 md:inline-flex"
          >
            <PanelLeftOpen className="h-4 w-4" />
            {hasBgBadge && (
              <span className={cn("absolute top-1 right-1 size-1.5 rounded-full", bg.pendingPermission > 0 ? "bg-rose-500" : bg.running > 0 ? "bg-brand" : "bg-emerald-500")} />
            )}
          </button>
        </Tooltip>
      )}
      <Popover open={open} onOpenChange={setOpen}>
        <Tooltip content={t.switchChat} side="bottom" disabled={open}>
          <PopoverTrigger asChild>
            <button
              type="button"
              className={cn(
                "inline-flex max-w-[200px] items-center gap-1.5 rounded-lg border border-stone-200/90 bg-white px-2 py-1 text-xs font-medium text-stone-800 transition hover:border-stone-300 hover:bg-stone-50",
                open && "border-stone-300 bg-stone-50",
              )}
            >
              <span className="truncate">{currentTitle}</span>
              {bg.pendingPermission > 0 ? (
                <span className="inline-flex size-2 shrink-0 rounded-full bg-rose-500" />
              ) : bg.running > 0 ? (
                <RunningSpinner label={t.running} size="sm" />
              ) : bg.unread > 0 ? (
                <span className="inline-flex size-2 shrink-0 rounded-full bg-emerald-500" />
              ) : null}
              <ChevronDown className="h-3.5 w-3.5 shrink-0 text-stone-400" />
            </button>
          </PopoverTrigger>
        </Tooltip>
        <PopoverContent align="start" side="bottom" sideOffset={6} className="w-[288px] max-w-[calc(100vw-24px)] p-2"
          onEscapeKeyDown={(e) => { if (document.activeElement?.hasAttribute("data-rename")) e.preventDefault(); }}
        >
          <div className="mb-2 flex items-center justify-between gap-2 px-1">
            <span className="text-xs font-medium text-stone-500">{t.switchChat}</span>
            <Button variant="secondary" size="sm" onClick={() => { setOpen(false); onNew(); }}>
              <Plus className="h-3.5 w-3.5" />{t.newChat}
            </Button>
          </div>
          <div className="max-h-[340px] overflow-y-auto">
            <SessionRows
              sessions={sessions} activeId={activeId} isNewDraft={isNewDraft} streaming={streaming} unreadIds={unreadIds}
              onSelect={(id) => { setOpen(false); onSelect(id); }}
              onDelete={(s) => { setOpen(false); onDelete(s); }}
              onRename={onRename} onPin={onPin} onSetUnread={onSetUnread}
              openTopic={openTopic} onOpenChild={(id) => { setOpen(false); onOpenChild(id); }} onRemoveChild={onRemoveChild} onRenameChild={onRenameChild}
              compact
            />
          </div>
        </PopoverContent>
      </Popover>
      <Tooltip content={t.newChatTip} side="bottom">
        <button
          type="button"
          onClick={onNew}
          aria-label={t.newChat}
          className="inline-flex size-7 shrink-0 items-center justify-center rounded-md text-stone-500 transition hover:bg-stone-200/60 hover:text-stone-900"
        >
          <Plus className="h-4 w-4" />
        </button>
      </Tooltip>
    </div>
  );
}
