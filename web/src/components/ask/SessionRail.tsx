import { Fragment, useState } from "react";
import {
  ChevronDown, PanelLeftClose, PanelLeftOpen, Pencil, Pin, Plus, ShieldAlert, Trash2,
} from "lucide-react";
import { isSingleSpace, useDomains } from "../../domains";
import { useT } from "../../i18n";
import type { ChatSessionSummary } from "../../types";
import { cn } from "../../utils/cn";
import { formatStamp, readJsonStorage, writeJsonStorage } from "../../utils/common";
import { ZenoLogo } from "../ZenoLogo";
import { Badge, Button, Popover, PopoverContent, PopoverTrigger, RunningSpinner, Tooltip } from "../ui";
import { ChildrenToggle, ChildTopicRows } from "./ChildTopicRows";
import { allChildren, isWorking } from "./childTopics";
import { RenameInput } from "./RenameInput";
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
  /** The child topic (or old task) shown instead of the chat. */
  openTopic: { id?: string; title: string } | null;
  onOpenChild: (id: string) => void;
  onRemoveChild: (id: string) => void;
  onRenameChild: (id: string, title: string) => Promise<boolean>;
}

function SessionStatusIndicator({ running, pendingPermission, unread }: { running?: boolean; pendingPermission?: boolean; unread?: boolean }) {
  const t = useT().ask.sessions;
  if (pendingPermission) {
    return (
      <Tooltip content={t.waitingPermission}>
        <span className="inline-flex shrink-0 items-center gap-1 rounded-full bg-amber-100 px-1.5 py-0.5 text-xs font-medium text-amber-800">
          <ShieldAlert className="h-3 w-3 shrink-0" />
          <span>{t.waitingPermission}</span>
        </span>
      </Tooltip>
    );
  }
  if (running) {
    return (
      <Tooltip content={t.running}>
        <RunningSpinner label={t.running} />
      </Tooltip>
    );
  }
  if (unread) {
    return (
      <Tooltip content={t.unread}>
        <span role="img" className="inline-flex size-2 shrink-0 rounded-full bg-emerald-500" aria-label={t.unread} />
      </Tooltip>
    );
  }
  return null;
}

function SessionRows({
  sessions, activeId, isNewDraft, streaming, unreadIds, onSelect, onDelete, onRename, openTopic, onOpenChild, onRemoveChild, onRenameChild, compact,
}: Omit<SessionListProps, "onNew"> & { compact?: boolean }) {
  const domains = useDomains();
  const t = useT().ask.sessions;
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [collapsed, setCollapsed] = useState<string[]>(() => { const saved = readJsonStorage<unknown>(COLLAPSED_KEY, []); return Array.isArray(saved) ? saved.map(String) : []; });
  const toggleChildren = (id: string) => {
    const next = collapsed.includes(id) ? collapsed.filter((x) => x !== id) : [...collapsed.filter((x) => sessions.some((s) => s.id === x)), id];
    setCollapsed(next); writeJsonStorage(COLLAPSED_KEY, next);
  };
  const childrenOf = (s: ChatSessionSummary, title: string) => {
    const rows = s.children ?? [];
    return {
      rows,
      toggle: rows.length > 0 && <ChildrenToggle items={rows} collapsed={collapsed.includes(s.id)} onToggle={() => toggleChildren(s.id)} />,
      list: rows.length > 0 && !collapsed.includes(s.id) && (
        <ChildTopicRows items={rows} sourceTitle={title} openId={openTopic?.id} compact={compact} onOpen={onOpenChild} onRemove={onRemoveChild} onRename={onRenameChild} />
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
  const mainUnread = unreadIds.has(MAIN_SESSION_ID);
  const mainHasStatus = Boolean(mainRunning || main.pending_permission || mainUnread);
  const mainChildren = childrenOf(main, t.main);
  const mainQueueCount = main.queue_count ?? 0;
  const mainCardCls = compact
    ? mainSelected
      ? "border-brand-border bg-brand-tint/80 text-stone-950"
      : "border-border-subtle bg-subtle text-stone-800 hover:border-brand-border/75 hover:bg-brand-tint/40 hover:text-stone-950"
    : mainSelected
      ? "border-brand-border bg-brand-tint/80 text-stone-950 shadow-2xs"
      : "border-border-default/80 bg-white/90 text-stone-800 shadow-2xs hover:border-brand-border/80 hover:bg-white hover:text-stone-950";
  const rowSelectedCls = compact
    ? "bg-pill text-stone-950"
    : "bg-white text-stone-950 shadow-pill-active";
  const rowIdleCls = compact
    ? "text-stone-700 hover:bg-pill/70 hover:text-stone-950"
    : "text-stone-700 hover:bg-pill/80 hover:text-stone-950";

  return (
    <div className={compact ? "space-y-2.5" : "space-y-3"}>
      <div>
        <div className="relative">
          <button
            type="button"
            aria-current={mainSelected ? "page" : undefined}
            onClick={() => onSelect(MAIN_SESSION_ID)}
            className={cn(
              "group flex w-full items-center gap-2.5 rounded-xl border px-2.5 text-left transition-colors",
              compact ? "py-1.5" : "py-2",
              mainChildren.toggle && "pr-11",
              mainCardCls,
            )}
          >
            <ZenoLogo size={compact ? 20 : 24} animated={false} trackCursor={false} />
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-1.5">
                <span className={cn("truncate text-sm", mainSelected ? "font-semibold" : "font-medium")}>{t.main}</span>
                {mainQueueCount > 0 && <Badge tone="neutral">{t.queued(mainQueueCount)}</Badge>}
              </div>
            </div>
            {mainHasStatus ? (
              <SessionStatusIndicator running={mainRunning} pendingPermission={main.pending_permission} unread={mainUnread} />
            ) : (
              <Pin
                aria-hidden="true"
                className={cn(
                  "h-3.5 w-3.5 shrink-0 transition-colors",
                  mainSelected ? "text-brand" : "text-stone-400 group-hover:text-stone-500",
                )}
              />
            )}
          </button>
          {mainChildren.toggle && <span className="absolute inset-y-0 right-1.5 flex items-center">{mainChildren.toggle}</span>}
        </div>
        {mainChildren.list}
      </div>

      <div>
        <div className="mb-1 flex items-center justify-between px-2 text-xs font-medium text-stone-400">
          <span>{t.parallel}</span>
          {parallels.length > 0 && <span className="tabular-nums">{parallels.length}</span>}
        </div>

        <div className="space-y-0.5">
          {isNewDraft && (
            <div className="flex items-center gap-2 rounded-lg border border-dashed border-brand-border bg-brand-tint/70 px-2.5 py-2 text-left text-stone-900">
              <Plus className="h-3.5 w-3.5 shrink-0 text-brand-ink" />
              <span className="min-w-0 flex-1 truncate text-sm font-medium">{t.untitled}</span>
            </div>
          )}

          {parallels.map((s) => {
            const current = activeId === s.id && !isNewDraft;
            const selected = current && !openTopic;
            const running = current ? streaming || s.running : s.running;
            const domLabel = s.domain !== "all" && !isSingleSpace(domains.list) ? (domains.byId[s.domain]?.short_label || domains.byId[s.domain]?.label) : undefined;
            const time = formatStamp(s.updated_at);
            const title = s.title?.trim() || t.untitled;
            if (renamingId === s.id) return <RenameInput key={s.id} title={title} label={t.renameTip} onSave={(next) => onRename(s.id, next)} onClose={() => setRenamingId(null)} />;
            const children = childrenOf(s, title);
            const actionCls = cn(
              "flex size-6 items-center justify-center rounded-md text-stone-400 transition",
              selected ? "opacity-70 hover:opacity-100" : "opacity-0 group-hover:opacity-100 focus:opacity-100",
            );
            return (
              <Fragment key={s.id}>
                <div
                  className={cn(
                    "group relative flex items-center gap-1.5 rounded-lg px-2.5 py-1.5 transition-colors",
                    selected ? rowSelectedCls : rowIdleCls,
                  )}
                >
                  <button
                    type="button"
                    aria-current={selected ? "page" : undefined}
                    onClick={() => onSelect(s.id)}
                    className="flex min-w-0 flex-1 items-center gap-2 text-left"
                  >
                    <div className="min-w-0 flex-1">
                      <div className="truncate text-sm font-medium leading-snug" title={title}>{title}</div>
                      <div className="mt-0.5 flex items-center gap-1.5 text-xs text-stone-400">
                        {domLabel && <span className="truncate font-medium text-stone-500">{domLabel}</span>}
                        {domLabel && time && <span aria-hidden>·</span>}
                        {time && <span className="tabular-nums">{time}</span>}
                        {(s.queue_count ?? 0) > 0 && <span className="text-stone-500">· {t.queued(s.queue_count!)}</span>}
                      </div>
                    </div>
                  </button>
                  <div className="flex shrink-0 items-center gap-1">
                    <SessionStatusIndicator running={running} pendingPermission={s.pending_permission} unread={unreadIds.has(s.id)} />
                    {!running && (
                      <Tooltip content={t.renameTip}>
                        <button type="button" onClick={() => setRenamingId(s.id)} aria-label={t.renameTip} className={cn(actionCls, "hover:bg-stone-200/60 hover:text-stone-800")}>
                          <Pencil className="h-3.5 w-3.5" />
                        </button>
                      </Tooltip>
                    )}
                    <Tooltip content={t.deleteTip}>
                      <button
                        type="button"
                        onClick={(e) => { e.stopPropagation(); onDelete(s); }}
                        aria-label={t.deleteTip}
                        className={cn(actionCls, "hover:bg-rose-50 hover:text-rose-600")}
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </button>
                    </Tooltip>
                    {children.toggle}
                  </div>
                </div>
                {children.list}
              </Fragment>
            );
          })}

          {!isNewDraft && parallels.length === 0 && (
            <p className="px-2 py-2 text-xs leading-relaxed text-stone-400">{t.emptyParallel}</p>
          )}
        </div>
      </div>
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

/** Left collapsible session rail for the full Ask Zeno page. */
export function SessionSidebar({
  open, onToggle, ...props
}: SessionListProps & { open: boolean; onToggle: () => void }) {
  const t = useT().ask.sessions;

  if (!open) return null;
  return (
    <aside className="hidden w-[232px] shrink-0 flex-col border-r border-border-subtle bg-subtle md:flex">
      <div className="flex items-center justify-between gap-1.5 border-b border-border-subtle px-3 py-2.5">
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
      <div className="relative min-h-0 flex-1 overflow-y-auto px-2 py-2.5">
        <SessionRows {...props} />
      </div>
    </aside>
  );
}

/** Compact popover switcher + one-click "+ New chat" button for the drawer and collapsed/mobile page header. */
export function SessionSwitcher({
  sessions, activeId, isNewDraft, streaming, unreadIds, onSelect, onNew, onDelete, onRename, openTopic, onOpenChild, onRemoveChild, onRenameChild, showExpandRail, onExpandRail,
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
              onRename={onRename}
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
