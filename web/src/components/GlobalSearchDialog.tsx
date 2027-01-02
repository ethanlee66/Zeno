import { Fragment, useCallback, useEffect, useId, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import {
  CalendarClock, CornerDownLeft, Home, Keyboard,
  MessageSquare, Plus, RefreshCw, Search, Settings, WandSparkles, X,
} from "lucide-react";
import { generalSettingsTabRequest } from "../configBus";
import { DOM_CLS, domStyle, useDomains } from "../domains";
import { useT } from "../i18n";
import type { ChatSessionSummary, DomainId, DomainScope, OverviewResponse, TodoItem } from "../types";
import { compareOpenTodos, extractCardSource, parseRowDisplay, todoEntityKey, type CardSourceChannel, type Segment } from "../utils/cockpit";
import { isMacPlatform, shortcutHint } from "../utils/shortcuts";
import { dueState, formatWhen, isSnoozedNow } from "../utils/todoMeta";
import { MAIN_SESSION_ID } from "./ask/useAskZeno";
import type { SettingsSection } from "./SettingsModal";
import { SpaceIconBadge, type NavView } from "./SidebarParts";
import { SourceIcon } from "./SourceIcon";
import { Dialog, DialogContent, DialogDescription, DialogTitle, Kbd } from "./ui";

export interface GlobalSearchDialogProps {
  open: boolean;
  onClose: () => void;
  data: OverviewResponse | null;
  sessions: ChatSessionSummary[];
  domainCounts: Record<DomainId, number>;
  activeView: NavView;
  onSelectTodo: (todo: TodoItem, segment: Segment) => void;
  onSelectSession: (sessionId: string) => void;
  onSelectDomain: (scope: DomainScope) => void;
  onSelectView: (view: NavView) => void;
  onQuickAdd: () => void;
  onSync: () => void;
  onOpenSettings: (section?: SettingsSection) => void;
  onAskPrompt: (prompt: string) => void;
}

interface SearchRow {
  id: string;
  group: "todos" | "sessions" | "quick";
  title: string;
  subtitle?: string;
  subtitleNode?: ReactNode;
  icon?: ReactNode;
  trailing?: ReactNode;
  accentColor?: string;
  muted?: boolean;
  run: () => void;
}

function segmentOfTodo(t: TodoItem, now: Date): Segment {
  if (t.done) return "done";
  if (isSnoozedNow(t, now)) return "snoozed";
  return "queue";
}

function escapeRegExp(s: string): string {
  return s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function HighlightText({ text, tokens }: { text: string; tokens: string[] }) {
  if (!tokens.length || !text) return <>{text}</>;
  const sorted = [...new Set(tokens.filter((t) => t.length > 0))].sort((a, b) => b.length - a.length);
  if (!sorted.length) return <>{text}</>;
  const re = new RegExp(`(${sorted.map(escapeRegExp).join("|")})`, "gi");
  const parts = text.split(re);
  if (parts.length === 1) return <>{text}</>;
  return (
    <>
      {parts.map((part, i) =>
        i % 2 === 1 ? (
          <mark key={i} className="rounded bg-brand-tint px-0.5 font-semibold text-brand-ink">{part}</mark>
        ) : (
          <Fragment key={i}>{part}</Fragment>
        ),
      )}
    </>
  );
}

const SEG_ORDER: Record<Segment, number> = { queue: 0, snoozed: 1, done: 2 };

export function GlobalSearchDialog({
  open, onClose, data, sessions, domainCounts, activeView,
  onSelectTodo, onSelectSession, onSelectDomain, onSelectView,
  onQuickAdd, onSync, onOpenSettings, onAskPrompt,
}: GlobalSearchDialogProps) {
  const domains = useDomains();
  const t = useT();
  const tg = t.shell.globalSearch;
  const ts = t.shell;
  const tt = t.todos;
  const isMac = isMacPlatform(window.zenoDesktop?.platform);

  const [query, setQuery] = useState("");
  const [activeIdx, setActiveIdx] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const rowRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const listboxId = useId();

  useEffect(() => {
    if (!open) return;
    setQuery("");
    setActiveIdx(0);
    const id = window.requestAnimationFrame(() => inputRef.current?.focus());
    return () => window.cancelAnimationFrame(id);
  }, [open]);

  const now = useMemo(() => new Date(), [open, data]);
  const trimmed = query.trim();
  const tokens = useMemo(() => trimmed.toLowerCase().split(/\s+/).filter(Boolean), [trimmed]);
  const isQuerying = tokens.length > 0;

  const matchesAll = useCallback((haystack: string) => {
    if (!tokens.length) return true;
    const lower = haystack.toLowerCase();
    return tokens.every((tok) => lower.includes(tok));
  }, [tokens]);

  const todoRows = useMemo<SearchRow[]>(() => {
    if (!open || !data) return [];
    const all: Array<{
      todo: TodoItem; seg: Segment; title: string; subtitle: string;
      domShort: string; sourceChannel: CardSourceChannel; sourceText: string; timePart: string; titleHit: boolean;
    }> = [];
    for (const domId of domains.ids) {
      const domLabel = domains.labelOf(domId);
      const domShort = domains.shortOf(domId);
      for (const todo of data.todos[domId] ?? []) {
        if (todo.rejected) continue;
        const seg = segmentOfTodo(todo, now);
        const parsed = parseRowDisplay(todo.text_untagged ?? todo.text);
        const src = extractCardSource(todo.details, todo.source_ids, parsed.context);
        const detailBlob = todo.details.join(" ");
        const segLabel = tt.segment[seg];
        const haystack = `${parsed.title} ${(todo.tags ?? []).map((tg) => `#${tg}`).join(" ")} ${parsed.context} ${src.label} ${detailBlob} ${domLabel} ${domShort} ${todo.priority ?? ""} ${segLabel} ${todo.id}`;
        if (isQuerying && !matchesAll(haystack)) continue;
        if (!isQuerying && seg !== "queue") continue;
        const titleLower = parsed.title.toLowerCase();
        const titleHit = tokens.every((tok) => titleLower.includes(tok));
        const timePart = seg === "snoozed" && todo.snooze
          ? tt.cockpit.wakeAt(formatWhen(todo.snooze, true, now))
          : seg === "queue" && todo.due
            ? (dueState(todo, now) === "overdue" ? tt.cockpit.overduePrefix(formatWhen(todo.due, todo.due_has_time, now)) : formatWhen(todo.due, todo.due_has_time, now))
            : "";
        const sourceText = src.channel ? (src.peer || src.channelLabel) : (src.label || parsed.context);
        const subParts = [domShort, src.label || parsed.context, timePart].filter(Boolean);
        all.push({ todo, seg, title: parsed.title, subtitle: subParts.join(" · "), domShort, sourceChannel: src.channel, sourceText, timePart, titleHit });
      }
    }

    all.sort((a, b) => {
      if (isQuerying && a.titleHit !== b.titleHit) return a.titleHit ? -1 : 1;
      if (SEG_ORDER[a.seg] !== SEG_ORDER[b.seg]) return SEG_ORDER[a.seg] - SEG_ORDER[b.seg];
      if (a.seg === "queue") return compareOpenTodos(a.todo, b.todo, now);
      if (a.seg === "snoozed") return (a.todo.snooze || "").localeCompare(b.todo.snooze || "");
      return a.todo.line - b.todo.line;
    });

    const limit = isQuerying ? 16 : 5;
    return all.slice(0, limit).map(({ todo, seg, title, subtitle, domShort, sourceChannel, sourceText, timePart }) => {
      const color = domains.colorOf(todo.domain);
      const isOverdue = seg === "queue" && Boolean(todo.due) && dueState(todo, now) === "overdue";
      const prio = todo.priority && ["P0", "P1", "P2"].includes(todo.priority) ? todo.priority : "";
      const subtitleNode = sourceChannel ? (
        <span className="inline-flex max-w-full items-center gap-1.5">
          {domShort && <span className="shrink-0"><HighlightText text={domShort} tokens={tokens} /></span>}
          {domShort && (sourceText || timePart) && <span aria-hidden="true" className="shrink-0 text-stone-300">·</span>}
          <span className="inline-flex min-w-0 items-center gap-1">
            <SourceIcon source={sourceChannel} size={13} />
            {sourceText && <span className="min-w-0 truncate"><HighlightText text={sourceText} tokens={tokens} /></span>}
          </span>
          {timePart && (
            <>
              <span aria-hidden="true" className="shrink-0 text-stone-300">·</span>
              <span className="shrink-0"><HighlightText text={timePart} tokens={tokens} /></span>
            </>
          )}
        </span>
      ) : undefined;
      return {
        id: `todo:${todoEntityKey(todo)}`,
        group: "todos",
        title,
        subtitle,
        subtitleNode,
        accentColor: color,
        muted: seg === "done",
        trailing: (
          <div className="flex shrink-0 items-center gap-1.5">
            {seg === "queue" && prio && (
              <span className={`rounded-full px-1.5 py-0.5 text-2xs font-semibold leading-none ${
                prio === "P0" ? "bg-rose-50 text-rose-600" : prio === "P1" ? "bg-amber-50 text-amber-700" : "bg-pill text-stone-500"
              }`}>{prio}</span>
            )}
            {isOverdue && (
              <span className="size-1.5 shrink-0 rounded-full bg-rose-500" aria-hidden="true" />
            )}
            {seg !== "queue" && (
              <span className="rounded-md bg-pill px-1.5 py-0.5 text-2xs font-medium text-stone-500">{tt.segment[seg]}</span>
            )}
          </div>
        ),
        run: () => {
          onClose();
          onSelectTodo(todo, seg);
        },
      };
    });
  }, [open, data, domains, now, isQuerying, matchesAll, tokens, tt, onClose, onSelectTodo]);

  const sessionRows = useMemo<SearchRow[]>(() => {
    if (!open) return [];
    const matched = sessions.filter((s) => {
      const label = s.is_main || s.id === MAIN_SESSION_ID ? t.ask.sessions.main : (s.title?.trim() || t.ask.sessions.untitled);
      const domLabel = s.domain && s.domain !== "all" ? domains.labelOf(s.domain) : "";
      return matchesAll(`${label} ${domLabel} ${s.id}`);
    });
    const list = matched.slice(0, isQuerying ? 6 : 3);
    return list.map((s) => {
      const label = s.is_main || s.id === MAIN_SESSION_ID ? t.ask.sessions.main : (s.title?.trim() || t.ask.sessions.untitled);
      const domShort = s.domain && s.domain !== "all" ? domains.shortOf(s.domain) : undefined;
      return {
        id: `session:${s.id}`,
        group: "sessions",
        title: label,
        subtitle: domShort,
        icon: <MessageSquare className="h-4 w-4 shrink-0 text-stone-400" aria-hidden="true" />,
        trailing: s.pending_permission ? (
          <span className="size-2 shrink-0 rounded-full bg-rose-500" aria-hidden="true" />
        ) : s.running ? (
          <span className="size-2 shrink-0 animate-pulse rounded-full bg-brand" aria-hidden="true" />
        ) : undefined,
        run: () => {
          onClose();
          onSelectSession(s.id);
        },
      };
    });
  }, [open, sessions, domains, matchesAll, isQuerying, t.ask.sessions, onClose, onSelectSession]);

  const quickRows = useMemo<SearchRow[]>(() => {
    if (!open) return [];
    const items: Array<SearchRow & { keywords: string }> = [];

    // Domain shortcuts
    domains.list.forEach((d, idx) => {
      const cnt = domainCounts[d.id] ?? 0;
      items.push({
        id: `domain:${d.id}`,
        group: "quick",
        title: tg.switchDomain(d.label),
        subtitle: cnt > 0 ? tg.openCount(cnt) : undefined,
        icon: <SpaceIconBadge domain={d} index={idx} />,
        keywords: `${d.label} ${d.short_label} ${d.id} ${ts.sidebar.spaces} domain space`,
        run: () => {
          onClose();
          onSelectDomain(d.id);
        },
      });
    });

    // View switches
    if (activeView !== "today") {
      items.push({
        id: "action:view-today",
        group: "quick",
        title: tg.switchView(ts.views.today),
        icon: <Home className="h-4 w-4 shrink-0 text-stone-500" aria-hidden="true" />,
        keywords: `${ts.views.today} today home focus queue`,
        run: () => { onClose(); onSelectView("today"); },
      });
    }
    if (activeView !== "ask") {
      items.push({
        id: "action:view-ask",
        group: "quick",
        title: tg.switchView(ts.views.ask),
        icon: <WandSparkles className="h-4 w-4 shrink-0 text-brand" aria-hidden="true" />,
        trailing: <Kbd>{isMac ? "⌘J" : "Ctrl+J"}</Kbd>,
        keywords: `${ts.views.ask} ask zeno chat ai`,
        run: () => { onClose(); onSelectView("ask"); },
      });
    }
    if (activeView !== "schedules") {
      items.push({
        id: "action:view-schedules",
        group: "quick",
        title: tg.switchView(ts.views.schedules),
        icon: <CalendarClock className="h-4 w-4 shrink-0 text-stone-500" aria-hidden="true" />,
        keywords: `${ts.views.schedules} scheduled tasks schedule timer cron`,
        run: () => { onClose(); onSelectView("schedules"); },
      });
    }

    // Common commands
    items.push(
      {
        id: "action:quick-add",
        group: "quick",
        title: tg.actionQuickAdd,
        icon: <Plus className="h-4 w-4 shrink-0 text-stone-500" aria-hidden="true" />,
        trailing: <Kbd>{shortcutHint("quickAdd", isMac)}</Kbd>,
        keywords: `${tg.actionQuickAdd} add new create todo task`,
        run: () => { onClose(); onQuickAdd(); },
      },
      {
        id: "action:sync",
        group: "quick",
        title: tg.actionSync,
        icon: <RefreshCw className="h-4 w-4 shrink-0 text-stone-500" aria-hidden="true" />,
        keywords: `${tg.actionSync} sync refresh fetch`,
        run: () => { onClose(); onSync(); },
      },
      {
        id: "action:settings",
        group: "quick",
        title: tg.actionSettings,
        icon: <Settings className="h-4 w-4 shrink-0 text-stone-500" aria-hidden="true" />,
        trailing: <Kbd>{isMac ? "⌘," : "Ctrl+,"}</Kbd>,
        keywords: `${tg.actionSettings} settings preferences config theme`,
        run: () => { onClose(); onOpenSettings("general"); },
      },
      {
        id: "action:shortcuts",
        group: "quick",
        title: tg.actionShortcuts,
        icon: <Keyboard className="h-4 w-4 shrink-0 text-stone-500" aria-hidden="true" />,
        keywords: `${tg.actionShortcuts} keyboard hotkey shortcut`,
        run: () => { onClose(); generalSettingsTabRequest.emit("network"); onOpenSettings("general"); },
      },
    );

    const filtered = isQuerying ? items.filter((it) => matchesAll(`${it.title} ${it.keywords}`)) : items;
    const out: SearchRow[] = filtered.map(({ keywords: _kw, ...row }) => row);

    if (isQuerying) {
      out.push({
        id: "action:ask-query",
        group: "quick",
        title: tg.askWithQuery(trimmed),
        subtitle: tg.askWithQueryHint,
        icon: <WandSparkles className="h-4 w-4 shrink-0 text-brand" aria-hidden="true" />,
        run: () => {
          onClose();
          onAskPrompt(trimmed);
        },
      });
    }
    return out;
  }, [
    open, domains.list, domainCounts, activeView, isMac, isQuerying, trimmed, matchesAll, tg, ts,
    onClose, onSelectDomain, onSelectView, onQuickAdd, onSync, onOpenSettings, onAskPrompt,
  ]);

  const sections = useMemo(() => {
    const out: Array<{ key: "todos" | "sessions" | "quick"; label: string; rows: SearchRow[] }> = [];
    if (todoRows.length > 0) out.push({ key: "todos", label: isQuerying ? tg.groupTodos : tg.groupRecentTodos, rows: todoRows });
    if (sessionRows.length > 0) out.push({ key: "sessions", label: tg.groupSessions, rows: sessionRows });
    if (quickRows.length > 0) out.push({ key: "quick", label: tg.groupQuick, rows: quickRows });
    return out;
  }, [todoRows, sessionRows, quickRows, isQuerying, tg]);

  const flatRows = useMemo(() => sections.flatMap((s) => s.rows), [sections]);
  const clampedIdx = flatRows.length === 0 ? 0 : Math.min(activeIdx, flatRows.length - 1);

  useEffect(() => {
    setActiveIdx(0);
  }, [trimmed]);

  useEffect(() => {
    if (!open) return;
    rowRefs.current.length = flatRows.length;
    rowRefs.current[clampedIdx]?.scrollIntoView({ block: "nearest" });
  }, [open, clampedIdx, flatRows.length]);

  const onInputKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.nativeEvent.isComposing || e.keyCode === 229) return;
    if (e.key === "ArrowDown") {
      if (!flatRows.length) return;
      e.preventDefault();
      setActiveIdx((i) => (i + 1) % flatRows.length);
    } else if (e.key === "ArrowUp") {
      if (!flatRows.length) return;
      e.preventDefault();
      setActiveIdx((i) => (i - 1 + flatRows.length) % flatRows.length);
    } else if (e.key === "Enter" && flatRows[clampedIdx]) {
      e.preventDefault();
      flatRows[clampedIdx].run();
    }
  };

  let flatCursor = 0;
  const activeOptionId = flatRows[clampedIdx] ? `${listboxId}-${clampedIdx}` : undefined;
  const noLocalMatch = isQuerying && todoRows.length === 0 && sessionRows.length === 0;

  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()}>
      <DialogContent
        aria-label={tg.title}
        className="top-[12vh] max-w-[580px] translate-y-0 border-border-strong p-0 shadow-2xl focus-within:border-brand/50"
      >
        <DialogTitle className="sr-only">{tg.title}</DialogTitle>
        <DialogDescription className="sr-only">{tg.desc}</DialogDescription>

        {/* Floating search input header */}
        <div className="flex h-12 items-center gap-2.5 border-b border-border-subtle px-4">
          <Search className="h-4 w-4 shrink-0 text-stone-400" aria-hidden="true" />
          <input
            ref={inputRef}
            autoFocus
            type="text"
            role="combobox"
            aria-expanded="true"
            aria-controls={listboxId}
            aria-activedescendant={activeOptionId}
            aria-autocomplete="list"
            aria-label={tg.inputAria}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={onInputKeyDown}
            placeholder={tg.placeholder}
            className="min-w-0 flex-1 bg-transparent text-sm text-stone-900 placeholder:text-stone-400 focus-visible:outline-none"
          />
          {query && (
            <button
              type="button"
              onClick={() => { setQuery(""); inputRef.current?.focus(); }}
              aria-label={t.common.clear}
              className="flex size-6 shrink-0 items-center justify-center rounded-md text-stone-400 transition hover:bg-pill hover:text-stone-800"
            >
              <X className="h-3.5 w-3.5" aria-hidden="true" />
            </button>
          )}
          <Kbd className="shrink-0">Esc</Kbd>
        </div>

        {/* Grouped results list */}
        <div
          id={listboxId}
          role="listbox"
          aria-label={tg.resultsAria}
          className="max-h-[min(60dvh,420px)] overflow-y-auto px-2 py-2"
        >
          {noLocalMatch && (
            <div className="px-3 py-4 text-center">
              <p className="text-sub font-medium text-stone-600">{tg.emptyTitle}</p>
              <p className="mt-0.5 text-xs text-stone-400">{tg.emptyHint}</p>
            </div>
          )}

          {sections.map((sec, sIdx) => (
            <div key={sec.key} className={sIdx > 0 ? "mt-2.5 border-t border-border-subtle pt-2" : ""}>
              <div className="flex items-center justify-between px-2.5 pb-1 text-xs font-medium text-stone-400">
                <span>{sec.label}</span>
                <span className="tabular-nums">{sec.rows.length}</span>
              </div>
              <div className="space-y-0.5">
                {sec.rows.map((row) => {
                  const idx = flatCursor++;
                  const active = idx === clampedIdx;
                  return (
                    <button
                      key={row.id}
                      id={`${listboxId}-${idx}`}
                      ref={(el) => { rowRefs.current[idx] = el; }}
                      type="button"
                      role="option"
                      aria-selected={active}
                      onMouseEnter={() => setActiveIdx(idx)}
                      onClick={row.run}
                      style={row.accentColor ? domStyle(row.accentColor) : undefined}
                      className={`group flex w-full items-center gap-2.5 rounded-xl px-2.5 py-2 text-left transition-colors duration-100 ${
                        active ? "bg-pill text-stone-900" : "text-stone-700 hover:bg-pill/65"
                      }`}
                    >
                      {row.accentColor && (
                        <span aria-hidden="true" className={`h-6 w-[3px] shrink-0 rounded-full ${row.muted ? "bg-stone-300" : DOM_CLS.dot}`} />
                      )}
                      {row.icon}
                      <div className="min-w-0 flex-1">
                        <div className={`truncate text-sm leading-snug ${row.muted ? "text-stone-400 line-through" : "font-medium text-stone-900"}`}>
                          <HighlightText text={row.title} tokens={tokens} />
                        </div>
                        {(row.subtitleNode || row.subtitle) && (
                          <div className="mt-0.5 truncate text-xs text-stone-400">
                            {row.subtitleNode ?? <HighlightText text={row.subtitle ?? ""} tokens={tokens} />}
                          </div>
                        )}
                      </div>
                      {row.trailing}
                      {active && (
                        <CornerDownLeft className="h-3.5 w-3.5 shrink-0 text-stone-400" aria-hidden="true" />
                      )}
                    </button>
                  );
                })}
              </div>
            </div>
          ))}
        </div>

        {/* Keyboard navigation footer */}
        <div className="flex items-center justify-between gap-2 border-t border-border-subtle bg-subtle/70 px-4 py-2 text-xs text-stone-400">
          <div className="flex items-center gap-3">
            <span className="inline-flex items-center gap-1"><Kbd>↑↓</Kbd>{tg.hintNavigate}</span>
            <span className="inline-flex items-center gap-1"><Kbd>↵</Kbd>{tg.hintOpen}</span>
            <span className="inline-flex items-center gap-1"><Kbd>Esc</Kbd>{tg.hintClose}</span>
          </div>
          <span className="tabular-nums">
            {isQuerying ? tg.resultCount(todoRows.length + sessionRows.length) : shortcutHint("search", isMac)}
          </span>
        </div>
      </DialogContent>
    </Dialog>
  );
}
