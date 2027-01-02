import { Fragment, useState, type ReactNode, type RefObject } from "react";
import {
  ChevronDown, Mail, MailOpen, PanelLeftClose, PanelLeftOpen, Pencil, Pin, PinOff, Plus, Trash2,
} from "lucide-react";
import { DOM_CLS, domStyle, isSingleSpace, useDomains } from "../../domains";
import { useT } from "../../i18n";
import type { ChatSessionSummary, ChildView } from "../../types";
import { cn } from "../../utils/cn";
import { readJsonStorage, writeJsonStorage } from "../../utils/common";
import { Button, ContextMenu, Popover, PopoverContent, PopoverTrigger, ResizeHandle, RunningSpinner, SegmentedControl, Tooltip, useResizableWidth } from "../ui";
import { TOPICS_WIDTH } from "./askLocalState";
import { ChildrenToggle, ChildTopicRows, FOCUS } from "./ChildTopicRows";
import { allChildren, isSettled, isWorking } from "./childTopics";
import { RenameInput } from "./RenameInput";
import { CrewList, type CrewListActions } from "./crews/CrewList";
import { tabNews, type ListTab } from "./sessionTabs";
import { TopicDot } from "./TopicStatus";
import { activeAt, groupTopics, rowTime, type TopicGroup } from "./topicGroups";
import { END_CLS, sessionMark, topicRowCls } from "./TopicRowParts";

const COLLAPSED_KEY = "zeno.ask.collapsedTopics";

export interface SessionListProps {
  tab: ListTab;
  onTab: (tab: ListTab) => void;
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
  crews: CrewListActions;
}

const toggled = (ids: string[], id: string) => (ids.includes(id) ? ids.filter((x) => x !== id) : [...ids, id]);

function SessionRows({
  tab, sessions, activeId, isNewDraft, streaming, unreadIds, onSelect, onDelete, onRename, onPin, onSetUnread, openTopic, onOpenChild, onRemoveChild, onRenameChild, crews, compact,
}: Omit<SessionListProps, "onNew" | "onTab"> & { compact?: boolean }) {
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
  const childRows = (title: string, items: ChildView[]) => (
    <ChildTopicRows
      items={items} sourceTitle={title} openId={openTopic?.id} compact={compact}
      onOpen={onOpenChild} onRemove={onRemoveChild} onRename={onRenameChild}
    />
  );
  const childrenOf = (s: ChatSessionSummary, title: string) => {
    const rows = s.children ?? [];
    if (!rows.length) return { toggle: null, list: null };
    // The list folds by itself once all of it is done; the open child stays in view then.
    const allDone = rows.every(isSettled);
    const folded = allDone ? !doneOpen.includes(s.id) : collapsed.includes(s.id);
    const items = allDone && folded ? rows.filter((c) => c.id === openTopic?.id) : rows;
    return {
      toggle: <ChildrenToggle items={rows} collapsed={folded} onToggle={() => (allDone ? toggleDone : toggleChildren)(s.id)} />,
      list: items.length > 0 && (allDone || !folded) && childRows(title, items),
    };
  };
  const chats = sessions.filter((s) => !s.crew);
  const now = new Date();
  const rowCls = (selected: boolean) => topicRowCls(selected, compact);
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

  if (tab === "bots") {
    return (
      <CrewList
        crews={crews} activeId={activeId} isNewDraft={isNewDraft} streaming={streaming} unreadIds={unreadIds} topicOpen={openTopic !== null} openTopicId={openTopic?.id}
        compact={compact} onSetUnread={onSetUnread} othersOf={childRows}
      />
    );
  }
  return (
    <div className="space-y-3">
      {groupTopics(chats, now).map(({ group, items }) => {
        const name = group === "pinned" ? t.pinned : t.days[group];
        return (
          <section key={group} aria-label={name}>
            <h3 className="mb-1 px-2.5 text-xs font-medium text-stone-400">{name}</h3>
            <div className="space-y-px">{items.map((s) => topicRow(s, group))}</div>
          </section>
        );
      })}

      {chats.length === 0 && <p className="px-2.5 text-xs text-stone-400">{t.none}</p>}
    </div>
  );
}

/** The two tabs, and under them the button for a new one of what the open tab lists. `end`: beside the tabs. */
function ListHead({ tab, onTab, sessions, unreadIds, isNewDraft, openTopic, onNew, crews, end }: SessionListProps & { end?: ReactNode }) {
  const tt = useT(), t = tt.ask.sessions;
  const news = tabNews(sessions, unreadIds), bots = tab === "bots";
  const option = (value: ListTab) => ({
    value,
    label: <>{t.tabs[value]}{value !== tab && news[value] && <TopicDot status={news[value]} label={tt.ask.topics.state[news[value]]} />}</>,
  });
  const current = !bots && isNewDraft && !openTopic;
  return (
    <div className="space-y-2">
      <div className="flex items-center gap-1.5">
        <SegmentedControl options={[option("chats"), option("bots")]} value={tab} onChange={onTab} size="md" fill className="flex-1" />
        {end}
      </div>
      <Button
        variant="secondary" size="md" onClick={bots ? crews.onAdd : onNew} aria-current={current ? "page" : undefined}
        className={cn("w-full justify-center hover:border-brand-border hover:bg-brand-tint/60", current && "border-brand-border bg-brand-tint/60")}
      >
        <Plus className="h-4 w-4" aria-hidden="true" />{bots ? tt.crews.add : t.newChat}
      </Button>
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
        <div className="px-2 pt-2.5 pb-2">
          <ListHead {...props} end={(
            <Tooltip content={t.toggleSidebar} side="bottom">
              <Button variant="ghost" size="icon-sm" onClick={onToggle} aria-label={t.toggleSidebar} className="h-8 w-8 text-stone-500 hover:text-stone-900">
                <PanelLeftClose className="h-4 w-4" />
              </Button>
            </Tooltip>
          )} />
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
export function SessionSwitcher({ showExpandRail, onExpandRail, ...props }: SessionListProps & { showExpandRail?: boolean; onExpandRail?: () => void }) {
  const { sessions, activeId, isNewDraft, unreadIds, onSelect, onNew, onDelete, openTopic, onOpenChild, crews } = props;
  const t = useT().ask.sessions;
  const [open, setOpen] = useState(false);
  const current = !isNewDraft ? sessions.find((s) => s.id === activeId) : undefined;
  const currentTitle = openTopic ? openTopic.title : isNewDraft
    ? t.untitled
    : (current?.title?.trim() || t.untitled);
  const bg = backgroundCounts(sessions, activeId, isNewDraft, unreadIds, openTopic);
  const closing = <A extends unknown[]>(act: (...args: A) => void) => (...args: A) => { setOpen(false); act(...args); };
  /** What opens something else closes the list. */
  const list: SessionListProps = {
    ...props,
    onSelect: closing(onSelect), onNew: closing(onNew), onDelete: closing(onDelete), onOpenChild: closing(onOpenChild),
    crews: {
      ...crews,
      onAdd: closing(crews.onAdd), onAddMember: closing(crews.onAddMember), onOpenLead: closing(crews.onOpenLead),
      onOpenMember: closing(crews.onOpenMember), onDelete: closing(crews.onDelete),
    },
  };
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
          <div className="mb-2"><ListHead {...list} /></div>
          <div className="max-h-[340px] overflow-y-auto">
            <SessionRows {...list} compact />
          </div>
        </PopoverContent>
      </Popover>
      <Tooltip content={t.newChat} side="bottom">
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
