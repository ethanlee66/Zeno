import { useEffect, useRef, useState } from "react";
import { ArrowDown, ArrowUp, ChevronDown, ChevronRight, Info, Plus, Trash2, X } from "lucide-react";
import { DOM_CLS, domStyle, type DomainRegistry } from "../../domains";
import { useT } from "../../i18n";
import type { DomainId } from "../../types";
import { FieldError } from "../FormBits";
import { newRoutingRule, type RoutingDraft } from "../settings/model";
import { Badge, Button, Select, Tooltip } from "../ui";
import { PatternAdder, PatternChip, type ConfirmFn } from "./shared";

type KwKey = "chat_keywords" | "content_keywords";

/** WeChat routing rules (chat name / keyword → workspace), in match order: by workspace, then rule order within it.
 *  `routing` must already be sorted that way (`sortRouting`); rule names stay hidden.
 *  `only`: show just that workspace's rules. `routing` and `onChange` still carry the whole list, since the caller
 *  replaces the draft's list with what is emitted. */
export function WechatRoutingEditor({ registry, routing, onChange, error, highlightKey, confirm, only }: {
  registry: DomainRegistry; routing: RoutingDraft[]; onChange: (next: RoutingDraft[]) => void;
  error: { routingKey?: string; field?: string; message: string } | null; highlightKey?: string | null; confirm: ConfirmFn; only?: DomainId;
}) {
  const m = useT().wechat.routingRules;
  const listRef = useRef<HTMLDivElement>(null);
  const [focused, setFocused] = useState<string | null>(null);
  const defaultLabel = registry.labelOf(registry.defaultId);

  useEffect(() => {
    const key = highlightKey ?? error?.routingKey;
    if (!key) return;
    setFocused(key);
    const raf = window.requestAnimationFrame(() => {
      for (const el of listRef.current?.querySelectorAll<HTMLElement>("[data-routing-rule]") ?? []) {
        if (el.dataset.routingRule === key) { el.scrollIntoView({ block: "center", behavior: "smooth" }); break; }
      }
    });
    const t = window.setTimeout(() => setFocused(null), 2600);
    return () => { window.cancelAnimationFrame(raf); window.clearTimeout(t); };
  }, [highlightKey, error]);

  const patch = (key: string, fn: (r: RoutingDraft) => RoutingDraft) => onChange(routing.map((r) => (r.key === key ? fn(r) : r)));
  const move = (i: number, dir: -1 | 1) => {
    const j = i + dir;
    if (j < 0 || j >= routing.length || routing[j].workspace !== routing[i].workspace) return;
    const next = [...routing]; [next[i], next[j]] = [next[j], next[i]]; onChange(next);
  };
  async function remove(r: RoutingDraft) {
    const kw = r.chat_keywords.length + r.content_keywords.length;
    if (kw + r.scoped_rules.length > 0 && !(await confirm({ title: m.deleteTitle, description: m.deleteDesc(kw, r.scoped_rules.length, defaultLabel), confirmText: m.deleteConfirm, tone: "danger" }))) return;
    onChange(routing.filter((x) => x.key !== r.key));
  }
  const firstIsolated = registry.list.find((d) => d.id !== registry.defaultId)?.id ?? registry.defaultId;
  const shown = only ? routing.filter((r) => r.workspace === only).length : routing.length;
  const firstShown = routing.findIndex((r) => r.workspace === only); // one workspace's rules are contiguous
  const emptyText = !only ? m.empty(defaultLabel) : only === registry.defaultId ? m.emptyDefault(defaultLabel) : m.emptyIn(registry.labelOf(only));

  return (
    <div className="space-y-3">
      <div className="flex items-start gap-2 rounded-lg bg-stone-100/70 px-3 py-2 text-xs text-stone-500">
        <Info className="mt-0.5 h-3.5 w-3.5 shrink-0 text-stone-400" />
        <span>{m.hint(defaultLabel, <code className="font-mono text-violet-600">re:</code>)}</span>
      </div>
      {shown === 0 && <div className="rounded-lg border border-dashed border-stone-300 px-3 py-4 text-center text-xs text-stone-400">{emptyText}</div>}
      <div ref={listRef} className="space-y-2">
        {/* Mapped over the full list so `i` stays a real index for moves. */}
        {routing.map((r, i) => only && r.workspace !== only ? null : (
          <RuleRow
            key={r.key} rule={r} registry={registry} ordinal={only ? i - firstShown + 1 : undefined} highlighted={focused === r.key}
            canUp={i > 0 && routing[i - 1].workspace === r.workspace} canDown={i < routing.length - 1 && routing[i + 1].workspace === r.workspace}
            error={error && error.routingKey === r.key ? error : null}
            onPatch={(fn) => patch(r.key, fn)} onMove={(dir) => move(i, dir)} onDelete={() => void remove(r)}
          />
        ))}
      </div>
      <button type="button" onClick={() => onChange([...routing, newRoutingRule(only ?? firstIsolated)])}
        className="flex w-full items-center justify-center gap-1 rounded-lg border border-dashed border-stone-300 py-2 text-xs font-medium text-stone-500 transition hover:border-stone-400 hover:bg-white hover:text-stone-900">
        <Plus className="h-3.5 w-3.5" />{m.add}
      </button>
    </div>
  );
}

function KeywordRow({ label, list, placeholder, ariaLabel, chip, small, error, onChange }: {
  label: string; list: string[]; placeholder: string; ariaLabel: string; chip?: string; small?: boolean; error?: string | null; onChange: (next: string[]) => void;
}) {
  return (
    <div>
      <div className="flex flex-wrap items-start gap-1">
        <span className="w-16 shrink-0 pt-0.5 text-xs text-stone-500">{label}</span>
        {list.map((kw) => <PatternChip key={kw} value={kw} small={small} tone={chip} onRemove={() => onChange(list.filter((k) => k !== kw))} />)}
        <PatternAdder existing={list} placeholder={placeholder} ariaLabel={ariaLabel} onAdd={(kw) => onChange([...list, kw])} />
      </div>
      <FieldError message={error} />
    </div>
  );
}

function RuleRow({ rule, registry, ordinal, canUp, canDown, highlighted, error, onPatch, onMove, onDelete }: {
  /** Set when the list shows one workspace: number the rule instead of repeating (or changing) its workspace. */
  ordinal?: number;
  rule: RoutingDraft; registry: DomainRegistry; canUp: boolean; canDown: boolean; highlighted: boolean;
  error: { field?: string; message: string } | null; onPatch: (fn: (r: RoutingDraft) => RoutingDraft) => void;
  onMove: (dir: -1 | 1) => void; onDelete: () => void;
}) {
  const m = useT().wechat.routingRules;
  const [advanced, setAdvanced] = useState(rule.scoped_rules.length > 0 && error?.field === "scoped_rules");
  const color = registry.byId[rule.workspace]?.color;
  const chip = `${DOM_CLS.chip} ${DOM_CLS.ring}`;
  const errFor = (k: string) => (error && error.field === k ? error.message : null);
  const general = error && !["chat_keywords", "content_keywords", "scoped_rules"].includes(error.field ?? "") ? error.message : null;
  const setKw = (key: KwKey) => (next: string[]) => onPatch((r) => ({ ...r, [key]: next }));
  const setScoped = (i: number, key: KwKey, next: string[]) =>
    onPatch((r) => ({ ...r, scoped_rules: r.scoped_rules.map((s, j) => (j === i ? { ...s, [key]: next } : s)) }));
  useEffect(() => { if (error?.field === "scoped_rules") setAdvanced(true); }, [error]);

  return (
    <div data-routing-rule={rule.key} style={color ? domStyle(color) : undefined} aria-invalid={!!error || undefined} tabIndex={error ? -1 : undefined}
      className={`rounded-lg p-2.5 ring-1 transition-colors ${error ? "bg-white ring-rose-300" : highlighted ? "bg-amber-50/80 ring-amber-300" : "bg-white ring-stone-200"}`}>
      <div className="flex items-center gap-1">
        <span className="flex min-w-0 flex-1 items-center gap-1.5">
          <span className="text-xs text-stone-500">{ordinal ? m.nth(ordinal) : m.to}</span>
          {ordinal ? null : rule.is_default ? (
            <span className={`inline-flex items-center gap-1 rounded-md px-2 py-0.5 text-xs font-medium leading-4 ${chip}`}>
              <span className={`h-1.5 w-1.5 rounded-full ${DOM_CLS.dot}`} />{registry.labelOf(rule.workspace)}
            </span>
          ) : (
            <Select value={rule.workspace} onValueChange={(v) => onPatch((r) => ({ ...r, workspace: v as DomainId }))} aria-label={m.workspaceAria}
              triggerClassName="h-7 min-w-[8rem]" options={registry.list.map((d) => ({ value: d.id, label: d.label }))} />
          )}
          {rule.is_default && <Tooltip content={m.fallbackTip}><span><Badge tone="neutral" ring>{m.fallback}</Badge></span></Tooltip>}
          {highlighted && <Badge tone="warn">{m.located}</Badge>}
        </span>
        <Tooltip content={m.moveUp}><Button variant="ghost" size="icon-xs" disabled={!canUp} onClick={() => onMove(-1)} aria-label={m.moveUp}><ArrowUp className="h-3 w-3" /></Button></Tooltip>
        <Tooltip content={m.moveDown}><Button variant="ghost" size="icon-xs" disabled={!canDown} onClick={() => onMove(1)} aria-label={m.moveDown}><ArrowDown className="h-3 w-3" /></Button></Tooltip>
        {!rule.is_default && <Tooltip content={m.deleteTip}><Button variant="danger-ghost" size="icon-xs" onClick={onDelete} aria-label={m.deleteTip}><Trash2 className="h-3 w-3" /></Button></Tooltip>}
      </div>
      <FieldError message={general} className="mt-0.5" />
      <div className="mt-2 space-y-1.5">
        <KeywordRow label={m.chatKeywords} list={rule.chat_keywords} placeholder={m.chatKeywordsPlaceholder} ariaLabel={m.addAria(m.chatKeywords)} chip={chip} error={errFor("chat_keywords")} onChange={setKw("chat_keywords")} />
        <KeywordRow label={m.contentKeywords} list={rule.content_keywords} placeholder={m.contentKeywordsPlaceholder} ariaLabel={m.addAria(m.contentKeywords)} small error={errFor("content_keywords")} onChange={setKw("content_keywords")} />
        <div>
          <button type="button" onClick={() => setAdvanced((v) => !v)} className="inline-flex items-center gap-1 text-xs text-stone-500 transition hover:text-stone-900">
            {advanced ? <ChevronDown className="h-3 w-3" /> : <ChevronRight className="h-3 w-3" />}{m.scoped(rule.scoped_rules.length)}
          </button>
          {advanced && (
            <div className="mt-1.5 space-y-1.5 rounded-md border border-stone-200/80 bg-stone-50/60 p-2">
              <div className="text-xs text-stone-400">{m.scopedHint}</div>
              {rule.scoped_rules.map((s, i) => (
                <div key={i} className="space-y-1 rounded-md bg-white p-2 ring-1 ring-stone-200/80">
                  <div className="flex items-start justify-between gap-1">
                    <div className="min-w-0 flex-1 space-y-1">
                      <KeywordRow label={m.chatKeywords} list={s.chat_keywords} placeholder={m.chatKeywordsPlaceholder} ariaLabel={m.addAria(m.chatKeywords)} small onChange={(n) => setScoped(i, "chat_keywords", n)} />
                      <KeywordRow label={m.contentKeywords} list={s.content_keywords} placeholder={m.contentKeywordsPlaceholder} ariaLabel={m.addAria(m.contentKeywords)} small onChange={(n) => setScoped(i, "content_keywords", n)} />
                    </div>
                    <Tooltip content={m.removeScoped}>
                      <Button variant="ghost" size="icon-xs" aria-label={m.removeScoped} onClick={() => onPatch((r) => ({ ...r, scoped_rules: r.scoped_rules.filter((_, j) => j !== i) }))}><X className="h-3 w-3" /></Button>
                    </Tooltip>
                  </div>
                </div>
              ))}
              <Button variant="soft" size="xs" onClick={() => onPatch((r) => ({ ...r, scoped_rules: [...r.scoped_rules, { chat_keywords: [], content_keywords: [] }] }))}><Plus className="h-3 w-3" />{m.addScoped}</Button>
              <FieldError message={errFor("scoped_rules")} />
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
