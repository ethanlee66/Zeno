import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { MoreHorizontal, Plus, X } from "lucide-react";
import { DOM_CLS, domStyle, type DomainRegistry } from "../../domains";
import { useT } from "../../i18n";
import type { DomainId, RulesPolicy } from "../../types";
import { cn } from "../../utils/cn";
import { FieldError } from "../FormBits";
import {
  addCombined, addPattern, assignChat, editCombined, removePattern, workspaceRules,
  type CombinedCondition, type PatternField, type RoutingDraft, type ScopedRule,
} from "../settings/model";
import { Button, Popover, PopoverContent, PopoverTrigger, Tooltip } from "../ui";
import { ChatPicker } from "./ChatPicker";
import { chatKey } from "./routing";
import { describeChatPattern, RoutingChip, type ChipInfo } from "./RoutingChip";
import { routingOverview, type RoutingOverview } from "./routingOverview";
import { PatternAdder } from "./shared";
import type { ChatDirectory } from "./useChatDirectory";
import { WechatAutoClassifyButton, type AutoClassifyProps } from "./WechatAutoClassifyDialog";

type RoutingError = { routingKey?: string; field?: string; message: string };
/** Applies a change to the draft's rules (`addPattern`, `removePattern`, … of the draft model). */
type EditRouting = (fn: (list: RoutingDraft[]) => RoutingDraft[]) => void;

/** More chips than this in a row wait behind a button. */
const MAX_CHIPS = 24;

/** Which WeChat chats go to which workspace: one section per workspace with all its stored rules read as one.
 *  `routing` must be in match order (`sortRouting`). `only`: show just that workspace. */
export function WechatRoutingEditor({ registry, routing, policy, directory, onEdit, autoClassify, error, highlightKey, only }: {
  registry: DomainRegistry; routing: RoutingDraft[]; policy: RulesPolicy; directory: ChatDirectory; onEdit: EditRouting;
  autoClassify?: AutoClassifyProps;
  error: RoutingError | null; highlightKey?: string | null; only?: DomainId;
}) {
  const m = useT().wechat.routingRules;
  const listRef = useRef<HTMLDivElement>(null);
  const [located, setLocated] = useState<DomainId | null>(null);
  const overview = useMemo(() => routingOverview(routing, policy, directory.chats, registry), [routing, policy, directory.chats, registry]);

  useEffect(() => {
    const key = highlightKey ?? error?.routingKey;
    const workspace = key ? routing.find((r) => r.key === key)?.workspace : undefined;
    if (!workspace) return;
    setLocated(workspace);
    const raf = window.requestAnimationFrame(() => {
      const section = listRef.current?.querySelector(`[data-routing-workspace="${CSS.escape(workspace)}"]`);
      (section?.querySelector("[data-routing-error]") ?? section)?.scrollIntoView({ block: "center", behavior: "smooth" });
    });
    const t = window.setTimeout(() => setLocated(null), 2600);
    return () => { window.cancelAnimationFrame(raf); window.clearTimeout(t); };
  }, [highlightKey, error]);

  return (
    <div className="space-y-2.5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <p className="text-xs text-stone-500">{m.hint}</p>
        {!only && autoClassify && <WechatAutoClassifyButton registry={registry} routing={routing} policy={policy} chats={directory.chats} {...autoClassify} />}
      </div>
      <div ref={listRef} className="@container divide-y divide-stone-200/80 rounded-xl border border-stone-200/90 bg-white">
        {(only ? [only] : registry.ids).map((id) => (
          <WorkspaceSection key={id} workspace={id} registry={registry} routing={routing} overview={overview} directory={directory} onEdit={onEdit} error={error} located={located === id} titled={!only} />
        ))}
      </div>
    </div>
  );
}

function WorkspaceSection({ workspace, registry, routing, overview, directory, onEdit, error: anyError, located, titled }: {
  workspace: DomainId; registry: DomainRegistry; routing: RoutingDraft[]; overview: RoutingOverview; directory: ChatDirectory; onEdit: EditRouting;
  error: RoutingError | null; located: boolean;
  /** Show the workspace's name (off on its own tab). */
  titled: boolean;
}) {
  const m = useT().wechat.routingRules;
  const sectionRef = useRef<HTMLElement>(null);
  const [contentOpen, setContentOpen] = useState(false);
  const rules = useMemo(() => workspaceRules(routing, workspace), [routing, workspace]);
  const listed = overview.chats.size > 0;
  const { chats, names } = useMemo(() => {
    const isChat = (p: string) => !listed || overview.chats.has(chatKey(p));
    return { chats: rules.chat_keywords.filter(isChat), names: rules.chat_keywords.filter((p) => !isChat(p)) };
  }, [rules, overview, listed]);

  const error = anyError?.routingKey && rules.ruleKeys.includes(anyError.routingKey) ? anyError : null;
  const errorIn = (field: string) => (error?.field === field ? error.message : null);
  const nameError = errorIn("chat_keywords"), contentError = errorIn("content_keywords"), combinedError = errorIn("scoped_rules");
  const hasNameRow = chats.length + names.length > 0;
  // An error of no visible row, or of the section as a whole.
  const sectionError = error && !contentError && !combinedError && !(nameError && hasNameRow) ? error.message : null;
  const showContent = contentOpen || rules.content_keywords.length > 0 || contentError !== null;
  const showCombined = rules.combined.length > 0 || combinedError !== null;

  const isDefault = workspace === registry.defaultId, isEmpty = !hasNameRow && !showContent && !showCombined;
  const count = listed ? m.count(overview.counts.get(workspace) ?? 0) : null;
  const emptyNote = isEmpty ? m.empty : null;
  const note = isDefault ? m.defaultNote : emptyNote;
  // Without a title column the count leads this line.
  const lead = titled ? note : [!isEmpty || isDefault ? count : null, note].filter(Boolean).join(" · ");

  const remove = (field: PatternField, value: string) => onEdit((list) => removePattern(list, workspace, field, value));
  const chipOf = (value: string) => <RoutingChip key={value} value={value} info={describeChatPattern(value, workspace, overview, registry)} onRemove={() => remove("chat_keywords", value)} />;
  const focusIn = (selector: string) => sectionRef.current?.querySelector<HTMLElement>(selector)?.focus();

  function openCombined() {
    const last = rules.combined.at(-1)?.rule;
    if (!last || last.chat_keywords.length + last.content_keywords.length > 0) onEdit((list) => addCombined(list, workspace));
  }

  return (
    <section
      ref={sectionRef} data-routing-workspace={workspace} aria-label={registry.labelOf(workspace)} aria-invalid={error ? true : undefined}
      className={cn(
        "grid grid-cols-[minmax(0,1fr)_auto] items-start gap-x-4 px-4 py-3 transition-colors duration-150 first:rounded-t-xl last:rounded-b-xl",
        titled && "@2xl:grid-cols-[8.5rem_minmax(0,1fr)_auto]", located && !error && "bg-amber-50/80", error && "shadow-[inset_0_0_0_1px_var(--color-rose-300)]",
      )}
    >
      {titled && (
        <div className="flex min-w-0 items-baseline gap-2 @2xl:block">
          <div style={domStyle(registry.colorOf(workspace))} className="flex min-w-0 items-center gap-2 text-sm font-medium leading-7 text-stone-900">
            <span className={`h-2 w-2 shrink-0 rounded-full ${DOM_CLS.dot}`} aria-hidden /><span title={registry.labelOf(workspace)} className="truncate">{registry.labelOf(workspace)}</span>
          </div>
          {count && <div className="shrink-0 text-xs tabular-nums text-stone-500 @2xl:pl-4">{count}</div>}
        </div>
      )}
      <div className={cn("min-w-0 space-y-1", titled && "col-span-2 row-start-2 mt-1 @2xl:col-span-1 @2xl:mt-0 @2xl:col-start-2 @2xl:row-start-1")}>
        {lead && <p className="text-xs leading-7 text-stone-500">{lead}</p>}
        {sectionError && <div data-routing-error className="py-1"><FieldError message={sectionError} /></div>}
        {chats.length > 0 && <Row label={m.chats} error={names.length === 0 ? nameError : null}><Chips values={chats} all={nameError !== null} render={chipOf} /></Row>}
        {names.length > 0 && <Row label={m.names} error={nameError}><Chips values={names} all={nameError !== null} render={chipOf} /></Row>}
        {showContent && (
          <Row label={m.content} error={contentError}>
            <Chips values={rules.content_keywords} all={contentError !== null} render={(v) => <RoutingChip key={v} value={v} onRemove={() => remove("content_keywords", v)} />} />
            <span data-routing-content className="contents">
              <PatternAdder existing={rules.content_keywords} className="[&_input]:h-6" placeholder={m.contentPlaceholder} ariaLabel={m.contentAria} onAdd={(v) => onEdit((list) => addPattern(list, workspace, "content_keywords", v))} />
            </span>
          </Row>
        )}
        {showCombined && (
          <Row label={m.combined} error={combinedError}>
            <div className="w-full space-y-1.5">
              {rules.combined.map((c) => (
                <CombinedLine key={`${c.ruleKey}:${c.index}`} condition={c} overview={overview} directory={directory} onChange={(fn) => onEdit((list) => editCombined(list, c.ruleKey, c.index, fn))} />
              ))}
              <Button variant="ghost" size="xs" className="-ml-2 text-stone-500" onClick={() => onEdit((list) => addCombined(list, workspace))}><Plus className="h-3 w-3" />{m.addCombined}</Button>
            </div>
          </Row>
        )}
      </div>
      <div className={cn("flex items-center gap-1", titled && "col-start-2 row-start-1 @2xl:col-start-3")}>
        <ChatPicker
          trigger="button" label={m.pickChats} list={rules.chat_keywords} directory={directory}
          route={{ workspace, registry, outcomeOf: (chat) => overview.outcomes.get(chatKey(chat)) }}
          onAdd={(v, isChat) => onEdit((list) => (isChat ? assignChat(list, workspace, v) : addPattern(list, workspace, "chat_keywords", v)))}
          onRemove={(v) => remove("chat_keywords", v)}
        />
        <MoreConditions
          items={[
            { label: m.byContent, onPick: () => setContentOpen(true), focus: () => focusIn("[data-routing-content] input") },
            { label: m.byCombined, onPick: openCombined, focus: () => focusIn("[data-routing-combined]:last-of-type button[aria-haspopup]") },
          ]}
        />
      </div>
    </section>
  );
}

/** One kind of entry: its name, then the chips; wrapped ones line up with the first. */
function Row({ label, error, children }: { label: string; error: string | null; children: ReactNode }) {
  return (
    <div className="grid grid-cols-[3.75rem_minmax(0,1fr)] gap-x-2">
      <span className="text-xs leading-7 text-stone-400">{label}</span>
      <div className="min-w-0">
        <div className="flex min-h-7 flex-wrap items-center gap-1.5 py-0.5">{children}</div>
        {error && <div data-routing-error><FieldError message={error} /></div>}
      </div>
    </div>
  );
}

function Chips({ values, all, render }: { values: string[]; all: boolean; render: (value: string) => ReactNode }) {
  const m = useT().wechat.routingRules;
  const [expanded, setExpanded] = useState(false);
  const shown = all || expanded ? values : values.slice(0, MAX_CHIPS);
  return (
    <>
      {shown.map(render)}
      {shown.length < values.length && (
        <button type="button" onClick={() => setExpanded(true)} className="h-6 rounded-md px-1.5 text-xs text-stone-500 transition-colors duration-150 hover:bg-pill hover:text-stone-900 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/25">
          {m.showAll(values.length - shown.length)}
        </button>
      )}
    </>
  );
}

/** A combined condition, read as a sentence: these chats, and the message has one of these words. */
function CombinedLine({ condition, overview, directory, onChange }: {
  condition: CombinedCondition; overview: RoutingOverview; directory: ChatDirectory; onChange: (fn: ((rule: ScopedRule) => ScopedRule) | null) => void;
}) {
  const m = useT().wechat.routingRules;
  const { chat_keywords: chats, content_keywords: content } = condition.rule;
  const add = (field: PatternField, value: string) => onChange((r) => ({ ...r, [field]: [...r[field], value] }));
  const remove = (field: PatternField, value: string) => onChange((r) => ({ ...r, [field]: r[field].filter((p) => p !== value) }));
  const infoOf = (value: string): ChipInfo => ({ chat: overview.chats.get(chatKey(value)) });
  return (
    <div data-routing-combined className="flex items-start gap-1">
      <div className="flex min-w-0 flex-1 flex-wrap items-center gap-1.5">
        <span className="text-xs text-stone-500">{m.chats}</span>
        {chats.map((v) => <RoutingChip key={v} value={v} info={infoOf(v)} onRemove={() => remove("chat_keywords", v)} />)}
        <ChatPicker label={m.pickChats} triggerClassName="h-6" list={chats} directory={directory} onAdd={(v) => add("chat_keywords", v)} onRemove={(v) => remove("chat_keywords", v)} />
        <span className="text-xs text-stone-500">{m.andContent}</span>
        {content.map((v) => <RoutingChip key={v} value={v} onRemove={() => remove("content_keywords", v)} />)}
        <PatternAdder existing={content} className="[&_input]:h-6" placeholder={m.contentPlaceholder} ariaLabel={m.contentAria} onAdd={(v) => add("content_keywords", v)} />
      </div>
      <Tooltip content={m.removeCombined}>
        <Button variant="danger-ghost" size="icon-xs" className="h-6 w-6" aria-label={m.removeCombined} onClick={() => onChange(null)}><X className="h-3 w-3" /></Button>
      </Tooltip>
    </div>
  );
}

/** "⋯" menu of a workspace. Each entry shows a row and, once the menu has closed, puts the focus into it. */
function MoreConditions({ items }: { items: Array<{ label: string; onPick: () => void; focus: () => void }> }) {
  const m = useT().wechat.routingRules;
  const [open, setOpen] = useState(false);
  const focusNext = useRef<(() => void) | null>(null);
  const onCloseAutoFocus = useCallback((e: Event) => {
    if (!focusNext.current) return;
    e.preventDefault();
    focusNext.current();
    focusNext.current = null;
  }, []);
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <Tooltip content={m.more} disabled={open}>
        <PopoverTrigger asChild>
          <Button variant="ghost" size="icon-xs" aria-label={m.more} className="text-stone-400 data-[state=open]:bg-pill data-[state=open]:text-stone-900"><MoreHorizontal className="h-3.5 w-3.5" /></Button>
        </PopoverTrigger>
      </Tooltip>
      <PopoverContent align="end" aria-label={m.more} className="w-auto min-w-44 p-1" onCloseAutoFocus={onCloseAutoFocus}>
        {items.map((it) => (
          <button
            key={it.label} type="button" onClick={() => { it.onPick(); focusNext.current = it.focus; setOpen(false); }}
            className="flex w-full items-center rounded-lg px-2.5 py-1.5 text-left text-sm text-stone-700 transition-colors duration-150 hover:bg-stone-100 hover:text-stone-950 focus-visible:bg-stone-100 focus-visible:outline-none"
          >
            {it.label}
          </button>
        ))}
      </PopoverContent>
    </Popover>
  );
}
