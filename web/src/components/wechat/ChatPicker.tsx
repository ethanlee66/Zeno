import { useId, useMemo, useRef, useState, type KeyboardEvent, type RefObject } from "react";
import { Check, Plus, RefreshCw, Search, TriangleAlert } from "lucide-react";
import type { DomainRegistry } from "../../domains";
import { useT } from "../../i18n";
import type { DomainId, WechatChat } from "../../types";
import { cn } from "../../utils/cn";
import { matchPattern, patternError } from "../../utils/rules";
import { Badge, Button, Input, Popover, PopoverAnchor, PopoverContent, PopoverTrigger, SegmentedControl, Skeleton, Tooltip } from "../ui";
import { chatKey, patternKey } from "./routing";
import type { ChatOutcome } from "./routingOverview";
import { chatTypeLabel, DomainChip, formatLast } from "./shared";
import type { ChatDirectory } from "./useChatDirectory";

const MAX_ROWS = 200;

export interface ChatRoute { workspace: DomainId; registry: DomainRegistry; outcomeOf: (chat: string) => ChatOutcome | undefined; }
interface PickerProps {
  /** The patterns this picker edits: exact chat names, keywords and `re:` regexes. */
  list: string[]; directory: ChatDirectory;
  /** `isChat`: the value is the name of a listed chat, not a typed keyword. */
  onAdd: (value: string, isChat: boolean) => void;
  /** Gets the entry as it is stored in `list`. May ask first: the search box takes the focus back once it settles. */
  onRemove: (value: string) => void | Promise<void>;
  /** Show where each chat goes now, and warn when that is not `workspace`. */
  route?: ChatRoute;
}
interface Row { chat: WechatChat; picked?: string; covered?: string; routed?: ChatOutcome; }
type TypeFilter = "all" | "group" | "p2p";

const DASHED_TRIGGER = "inline-flex items-center gap-1 rounded-md border border-dashed border-stone-300 px-2 py-0.5 text-xs text-stone-500 transition hover:border-stone-400 hover:bg-white hover:text-stone-900 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/20 disabled:cursor-not-allowed disabled:opacity-50 data-[state=open]:border-stone-500 data-[state=open]:text-stone-900";

/** Button that opens a searchable multi-select of WeChat chats; typed text can be added as a keyword or regex.
 *  `trigger`: a dashed "add" slot, or an ordinary button for a row of actions. */
export function ChatPicker({ label, trigger = "dashed", triggerClassName, ...panel }: PickerProps & { label: string; trigger?: "dashed" | "button"; triggerClassName?: string }) {
  const [open, setOpen] = useState(false);
  const triggerRef = useRef<HTMLButtonElement>(null);
  // Picking adds chips that push the button around; the list stays where it opened, so the next click hits the row aimed at.
  const anchorRef = useRef<{ getBoundingClientRect: () => DOMRect } | null>(null);

  function onOpenChange(next: boolean) {
    if (next && triggerRef.current) {
      const rect = triggerRef.current.getBoundingClientRect();
      anchorRef.current = { getBoundingClientRect: () => rect };
      panel.directory.load();
    }
    setOpen(next);
  }
  return (
    <Popover open={open} onOpenChange={onOpenChange}>
      <PopoverAnchor virtualRef={anchorRef as RefObject<{ getBoundingClientRect: () => DOMRect }>} />
      <PopoverTrigger asChild>
        {trigger === "button" ? (
          <Button ref={triggerRef} variant="secondary" size="xs" className={cn("data-[state=open]:border-border-strong data-[state=open]:bg-subtle data-[state=open]:text-stone-900", triggerClassName)}>
            <Plus className="h-3 w-3" />{label}
          </Button>
        ) : (
          <button ref={triggerRef} type="button" className={cn(DASHED_TRIGGER, triggerClassName)}><Plus className="h-3 w-3" />{label}</button>
        )}
      </PopoverTrigger>
      <PopoverContent
        align={trigger === "button" ? "end" : "start"} aria-label={label}
        className="flex h-[min(26rem,var(--radix-popover-content-available-height))] w-[440px] max-w-[calc(100vw-1.5rem)] flex-col gap-2 p-2.5"
        // Removing from the blacklist asks first; the list stays open behind that question.
        onFocusOutside={(e) => { if (e.target instanceof Element && e.target.closest("[role=alertdialog]")) e.preventDefault(); }}
      >
        <PickerPanel {...panel} />
      </PopoverContent>
    </Popover>
  );
}

function PickerPanel({ list, directory, onAdd, onRemove, route }: PickerProps) {
  const t = useT(), m = t.wechat.picker;
  const { chats, plugin } = directory;
  const [query, setQuery] = useState(""), [type, setType] = useState<TypeFilter>("all"), [active, setActive] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const id = useId(), optionId = (i: number) => `${id}-${i}`;
  const q = query.trim(), invalid = q ? patternError(q) : null;

  const found = useMemo(() => (q ? chats.filter((c) => matchPattern(q, c.chat_name)) : chats), [chats, q]);
  const byType = useMemo(() => ({ all: found, group: found.filter((c) => c.chat_type === "group"), p2p: found.filter((c) => c.chat_type === "p2p") }), [found]);
  const shown = byType[type];
  const workspace = route?.workspace, outcomeOf = route?.outcomeOf;
  const rows = useMemo<Row[]>(() => {
    const exact = new Map(list.map((p) => [chatKey(p), p]));
    return shown.slice(0, MAX_ROWS).map((chat) => {
      const picked = exact.get(chatKey(chat.chat_name));
      return { chat, picked, covered: picked === undefined ? list.find((p) => matchPattern(p, chat.chat_name)) : undefined, routed: outcomeOf?.(chat.chat_name) };
    });
  }, [shown, list, outcomeOf]);

  const canType = q !== "" && !list.some((p) => patternKey(p) === patternKey(q));
  const count = rows.length + (canType ? 1 : 0), current = Math.min(active, count - 1);
  const loading = directory.state === "loading", firstLoad = chats.length === 0 && !directory.collecting && (loading || directory.state === "idle");
  const pluginProblem = plugin?.enabled && plugin.state && plugin.state !== "ready" ? t.wechat.tester.pluginFailed(plugin.message || plugin.state) : "";
  const problem = directory.error || pluginProblem;

  async function toggle({ chat, picked, covered }: Row) {
    if (picked !== undefined) { await onRemove(picked); inputRef.current?.focus(); }
    else if (covered === undefined) onAdd(chat.chat_name.trim(), true);
  }
  function addTyped() {
    if (!invalid) onAdd(q, chats.some((c) => chatKey(c.chat_name) === chatKey(q)));
  }
  function onKeyDown(e: KeyboardEvent<HTMLInputElement>) {
    if (e.nativeEvent.isComposing || count === 0) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const next = (current + (e.key === "ArrowDown" ? 1 : -1) + count) % count;
      setActive(next);
      document.getElementById(optionId(next))?.scrollIntoView({ block: "nearest" });
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (current < rows.length) void toggle(rows[current]); else addTyped();
    }
  }
  const search = (v: string) => { setQuery(v); setActive(0); };

  return (
    <>
      <Input
        ref={inputRef} autoFocus size="sm" leftIcon={<Search className="h-3.5 w-3.5" />} clearable value={query} onChange={(e) => search(e.target.value)} onClear={() => search("")}
        onKeyDown={onKeyDown} placeholder={m.searchPlaceholder} wrapperClassName="shrink-0"
        role="combobox" aria-expanded aria-autocomplete="list" aria-label={m.searchPlaceholder} aria-controls={`${id}-list`} aria-activedescendant={count > 0 ? optionId(current) : undefined}
      />
      <div className="flex shrink-0 items-center justify-between gap-2">
        <SegmentedControl
          value={type} onChange={(v) => { setType(v); setActive(0); }}
          options={(["all", "group", "p2p"] as const).map((v) => ({ value: v, label: m[v], count: byType[v].length }))}
        />
        {chats.length > 0 && (
          <Tooltip content={directory.collecting ? t.wechat.tester.collecting : m.refresh}>
            <Button variant="ghost" size="icon-xs" aria-label={m.refresh} onClick={directory.source === "plugin" ? directory.collect : directory.load}>
              <RefreshCw className={cn("h-3.5 w-3.5", loading && "animate-spin")} />
            </Button>
          </Tooltip>
        )}
      </div>
      {chats.length > 0 && problem && <div role="alert" className="shrink-0 text-xs text-amber-700">{problem}</div>}

      {/* Clicks keep the focus in the search box, so typing and the arrow keys go on working. */}
      <div id={`${id}-list`} role="listbox" aria-multiselectable aria-label={m.listAria} className="flex min-h-0 flex-1 flex-col" onMouseDown={(e) => { if ((e.target as Element).closest("[role=option]")) e.preventDefault(); }}>
        <div role="presentation" className="min-h-0 flex-1 overflow-y-auto overscroll-contain">
          {firstLoad ? (
            <div className="space-y-2 p-1">{[0, 1, 2, 3, 4, 5].map((i) => <Skeleton key={i} className="h-6 w-full" />)}</div>
          ) : chats.length === 0 ? (
            <div className="flex flex-col items-center gap-2 px-4 py-8 text-center text-xs text-stone-500">
              {directory.state === "error" ? (
                <>
                  <span role="alert" className="text-rose-600">{directory.error}</span>
                  <Button variant="secondary" size="xs" onClick={directory.load}>{t.wechat.tester.retry}</Button>
                </>
              ) : (
                <>
                  <span>{directory.collecting ? t.wechat.tester.collecting : m.empty}</span>
                  {problem && <span role="alert" className="text-amber-700">{problem}</span>}
                  {plugin?.enabled && <Button variant="secondary" size="xs" loading={directory.collecting} onClick={directory.collect}>{m.collect}</Button>}
                </>
              )}
            </div>
          ) : rows.length === 0 ? (
            <div className="px-4 py-8 text-center text-xs text-stone-400">{m.noMatch}</div>
          ) : rows.map((row, i) => {
            const { chat, picked, covered, routed } = row;
            return (
              <div
                key={chat.chat_name} id={optionId(i)} role="option" aria-selected={picked !== undefined} aria-disabled={covered !== undefined || undefined}
                onClick={() => { setActive(i); void toggle(row); }}
                className={cn("flex items-center gap-2 rounded-md px-2 py-1.5 transition-colors", covered !== undefined ? "cursor-default" : "cursor-pointer hover:bg-stone-50", i === current && "bg-stone-100 hover:bg-stone-100")}
              >
                <Check className={cn("h-3.5 w-3.5 shrink-0", picked !== undefined ? "text-stone-900" : covered !== undefined ? "text-stone-300" : "invisible")} aria-hidden />
                <span className="min-w-0 flex-1">
                  <span title={chat.chat_name} className={cn("block truncate text-sm", covered !== undefined ? "text-stone-500" : "text-stone-800")}>{chat.chat_name}</span>
                  {covered !== undefined && <span title={m.covered(covered)} className="block truncate text-xs text-stone-400">{m.covered(covered)}</span>}
                </span>
                <span className="shrink-0 text-xs text-stone-500">{chatTypeLabel(chat.chat_type)}</span>
                <span className="shrink-0 text-xs tabular-nums text-stone-400">{formatLast(chat.last_at)}</span>
                {route && routed && <RouteNow registry={route.registry} routed={routed} elsewhere={(picked !== undefined || covered !== undefined) && routed.domain !== workspace} />}
              </div>
            );
          })}
          {shown.length > rows.length && <div className="px-2 py-2 text-center text-xs text-stone-400">{m.more(shown.length - rows.length)}</div>}
        </div>
        {canType && (
          <div role="presentation" className="mt-1.5 shrink-0 border-t border-stone-200/80 pt-1.5">
            <div
              id={optionId(rows.length)} role="option" aria-selected={false} aria-disabled={invalid !== null || undefined}
              onClick={() => { setActive(rows.length); addTyped(); }}
              className={cn("flex items-center gap-2 rounded-md px-2 py-1.5 text-xs transition-colors", invalid ? "cursor-not-allowed text-stone-400" : "cursor-pointer text-stone-800 hover:bg-stone-50", current === rows.length && "bg-stone-100 hover:bg-stone-100")}
            >
              <Plus className="h-3.5 w-3.5 shrink-0" aria-hidden />
              <span title={m.addKeyword(q)} className="min-w-0 flex-1 truncate">{m.addKeyword(q)}</span>
              {!invalid && chats.length > 0 && <span className="shrink-0 text-stone-400">{m.matches(found.length)}</span>}
            </div>
            {invalid && <div role="alert" className="px-2 pt-0.5 text-xs text-rose-600">{invalid}</div>}
          </div>
        )}
      </div>
    </>
  );
}

/** Where a chat goes with the current draft; amber when a rule of another workspace wins over this one. */
function RouteNow({ registry, routed, elsewhere }: { registry: DomainRegistry; routed: ChatOutcome; elsewhere: boolean }) {
  const t = useT().wechat;
  if (routed.ignored) return <Badge tone="neutral">{t.tester.blacklist}</Badge>;
  return (
    <span className="inline-flex max-w-[9rem] shrink-0 items-center gap-1">
      {routed.mentionOnly && <Badge tone="violet">{t.tester.mentionOnly}</Badge>}
      {elsewhere ? (
        <Tooltip content={t.picker.wonBy(routed.matched ?? "", registry.labelOf(routed.domain))}>
          <span className="inline-flex min-w-0 items-center gap-1 rounded-md bg-amber-50 px-2 py-0.5 text-xs font-medium leading-4 text-amber-800 shadow-[inset_0_0_0_1px_var(--color-amber-300)]">
            <TriangleAlert className="h-3 w-3 shrink-0" aria-hidden /><span className="truncate">{registry.labelOf(routed.domain)}</span>
          </span>
        </Tooltip>
      ) : <DomainChip registry={registry} domain={routed.domain} />}
    </span>
  );
}
