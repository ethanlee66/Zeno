import { useEffect, useId, useState, type ReactNode } from "react";
import { ChevronDown, ChevronRight, Info, Lock, Plus, Trash2 } from "lucide-react";
import { tr, useT } from "../../i18n";
import type { CollectorField, CollectorFieldOption, CollectorShowIf } from "../../types";
import { CollapsibleSection, FieldError, StatusDot } from "../FormBits";
import { Button, Input, Switch, Tooltip } from "../ui";

/** Generic editor for an `object_list` collector field driven by its schema `item_fields` (e.g. mail accounts). */

export type Item = Record<string, unknown>;
export interface ItemError { index: number; key: string; message: string; }

const DEFAULT_PATTERN = /^[a-z0-9][a-z0-9_-]{0,31}$/;

const fieldDefault = (fields: CollectorField[], key: string): unknown => fields.find((f) => f.key === key)?.default;
const valueOf = (item: Item, fields: CollectorField[], key: string): unknown => item[key] ?? fieldDefault(fields, key);

export function matchesShowIf(cond: CollectorShowIf | undefined, item: Item, fields: CollectorField[]): boolean {
  if (!cond) return true;
  return Object.entries(cond).every(([k, allowed]) => allowed.some((a) => a === valueOf(item, fields, k)));
}

export const isFieldVisible = (f: CollectorField, item: Item, fields: CollectorField[]) => matchesShowIf(f.show_if, item, fields);
export const visibleOptions = (f: CollectorField, item: Item, fields: CollectorField[]): CollectorFieldOption[] =>
  (f.options ?? []).filter((o) => matchesShowIf(o.show_if, item, fields));

/** Clears enum values that are no longer valid for the item (e.g. `auth: ntlm` after switching EWS → IMAP). */
export function normalizeItem(item: Item, fields: CollectorField[]): Item {
  let out = item;
  for (const f of fields) {
    if (!f.options || typeof item[f.key] !== "string") continue;
    const opts = visibleOptions(f, out, fields);
    if (!opts.some((o) => o.value === item[f.key] && !o.disabled)) { out = { ...out }; delete out[f.key]; }
  }
  return out;
}

export function slugKey(raw: string): string {
  return raw.trim().toLowerCase().replace(/[^a-z0-9_-]+/g, "-").replace(/^[^a-z0-9]+/, "").replace(/-{2,}/g, "-").slice(0, 32).replace(/[-_]+$/, "");
}

export function uniqueKey(base: string, taken: string[], fallback = "item"): string {
  const b = slugKey(base) || fallback;
  if (!taken.includes(b)) return b;
  const stem = b.slice(0, 28).replace(/[-_]+$/, "");
  for (let i = 2; i < 1000; i++) if (!taken.includes(`${stem}-${i}`)) return `${stem}-${i}`;
  return `${stem}-${Date.now().toString(36).slice(-4)}`;
}

/** Client-side mirror of the backend's object_list rules: key required, slug pattern, unique; required visible fields. */
export function objectListError(field: CollectorField, items: Item[], active: boolean, adjust?: (f: CollectorField, item: Item) => CollectorField): ItemError | null {
  const m = tr().sources.list;
  const fields = field.item_fields ?? [], keyName = field.item_key ?? "id", noun = field.item_noun ?? m.defaultNoun;
  let pattern = DEFAULT_PATTERN;
  try { const p = fields.find((f) => f.key === keyName)?.pattern; if (p) pattern = new RegExp(p); } catch { /* keep the default */ }
  const seen = new Set<string>();
  for (const [index, item] of items.entries()) {
    const key = typeof item[keyName] === "string" ? (item[keyName] as string) : "";
    if (!key) return { index, key: keyName, message: m.idEmpty(noun) };
    if (!pattern.test(key)) return { index, key: keyName, message: m.idInvalid(noun, key) };
    if (seen.has(key)) return { index, key: keyName, message: m.idDuplicate(noun, key) };
    seen.add(key);
    if (!active || item.enabled === false) continue;
    for (const raw of fields) {
      const f = adjust?.(raw, item) ?? raw;
      if (!f.required || f.key === keyName || !isFieldVisible(f, item, fields)) continue;
      const v = item[f.key];
      if (v === undefined || v === null || (typeof v === "string" && !v.trim())) return { index, key: f.key, message: m.requiredField(noun, key, f.label) };
    }
  }
  return null;
}

/** Parses a server / client error path relative to the list (`accounts[2].host`). */
export function parseItemErrorKey(errorKey: string | null, listKey: string): { index: number; key: string } | null {
  const m = errorKey?.match(new RegExp(`^${listKey}\\[(\\d+)\\](?:\\.(.+))?$`));
  return m ? { index: Number(m[1]), key: m[2] ?? "" } : null;
}

export interface ObjectListEditorProps {
  field: CollectorField; items: Item[]; savedKeys: Set<string>; active: boolean;
  errorKey: string | null; errorMessage?: string; onChange: (items: Item[]) => void;
  /** Renders a plain (non-key) item field; `item` is the whole object so option / visibility rules can use siblings. */
  renderField: (f: CollectorField, item: Item, value: unknown, error: string | null, onChange: (v: unknown) => void) => ReactNode;
  /** New item template; `taken` are the current keys. */
  newItem?: (taken: string[]) => Item;
  /** Extra chips after the row summary (status, credentials). */
  renderRowMeta?: (item: Item, index: number) => ReactNode;
  /** Row actions before the enable switch (e.g. connection test). */
  renderRowActions?: (item: Item, index: number) => ReactNode;
  /** Shown under the row whether expanded or not (e.g. last test result). */
  renderRowFooter?: (item: Item, index: number) => ReactNode;
  renderItemHeader?: (item: Item, index: number, patch: (p: Item) => void) => ReactNode;
  renderItemExtras?: (item: Item, index: number, patch: (p: Item) => void) => ReactNode;
  /** Field keys handled by the extras slot or the row (hidden from the generic form). */
  hiddenKeys?: string[];
  adjustField?: (f: CollectorField, item: Item) => CollectorField;
  /** Why the key cannot be edited for an unsaved item (e.g. a secret is already stored under it). */
  keyLockReason?: (item: Item) => string | null;
  onKeyChange?: (prev: Item, next: Item) => Item;
  confirmRemove?: (item: Item, index: number) => Promise<boolean>;
  rowSummary?: (item: Item) => ReactNode;
  emptyState?: (add: (template?: Item) => void) => ReactNode;
}

export function ObjectListEditor({
  field, items, savedKeys, active, errorKey, errorMessage, onChange, renderField, newItem, renderRowMeta, renderRowActions, renderRowFooter,
  renderItemHeader, renderItemExtras, hiddenKeys = [], adjustField, keyLockReason, onKeyChange, confirmRemove, rowSummary, emptyState,
}: ObjectListEditorProps) {
  const m = useT().sources.list;
  const fields = field.item_fields ?? [], keyName = field.item_key ?? "id", labelKey = field.item_label ?? "label", noun = field.item_noun ?? m.defaultNoun;
  const labelField = fields.find((f) => f.key === labelKey), keyField = fields.find((f) => f.key === keyName);
  const serverErr = parseItemErrorKey(errorKey, field.key);
  const localErr = objectListError(field, items, active, adjustField);
  const [open, setOpen] = useState<number | null>(() => (items.length === 1 && !savedKeys.size ? 0 : null));
  useEffect(() => { if (serverErr) setOpen(serverErr.index); }, [serverErr?.index, serverErr?.key]);

  const errFor = (index: number, key: string): string | null => {
    if (serverErr && serverErr.index === index && (serverErr.key === key || (!serverErr.key && key === keyName))) return errorMessage || m.invalid;
    if (localErr && localErr.index === index && localErr.key === key && (key === keyName ? Boolean(items[index][keyName]) || open === index : true)) return localErr.message;
    return null;
  };
  const taken = (except?: number) => items.filter((_, i) => i !== except).map((it) => String(it[keyName] ?? "")).filter(Boolean);
  const setItem = (index: number, next: Item) => onChange(items.map((it, i) => (i === index ? normalizeItem(next, fields) : it)));
  const add = (template?: Item) => {
    const base = { ...(newItem?.(taken()) ?? {}), ...(template ?? {}) };
    onChange([...items, normalizeItem(base, fields)]);
    setOpen(items.length);
  };
  async function remove(index: number) {
    if (confirmRemove && !(await confirmRemove(items[index], index))) return;
    onChange(items.filter((_, i) => i !== index));
    setOpen((o) => {
      if (o === null || o === index) return null;
      return o > index ? o - 1 : o;
    });
  }

  const visible = (item: Item) => fields.filter((f) => f.key !== keyName && f.key !== labelKey && f.key !== "enabled" && !hiddenKeys.includes(f.key) && isFieldVisible(f, item, fields))
    .map((f) => adjustField?.(f, item) ?? f);

  return (
    <div className="space-y-2">
      {items.length === 0 && (emptyState ? emptyState(add) : <div className="rounded-lg border border-dashed border-stone-200 px-3 py-4 text-center text-xs text-stone-400">{m.empty(noun)}</div>)}
      {items.map((item, index) => {
        const key = String(item[keyName] ?? ""), label = String(item[labelKey] ?? "").trim(), isOpen = open === index;
        const itemOn = item.enabled !== false, saved = savedKeys.has(key);
        const rowErr = (serverErr?.index === index) || (localErr?.index === index && (Boolean(key) || isOpen));
        const patch = (p: Item) => setItem(index, { ...item, ...p });
        const lockReason = saved ? m.idLocked(noun) : keyLockReason?.(item) ?? null;
        const shown = visible(item);
        const basic = shown.filter((f) => !f.advanced && f.section !== "scope"), scope = shown.filter((f) => !f.advanced && f.section === "scope"), adv = shown.filter((f) => f.advanced);
        const changeKeyed = (next: Item) => setItem(index, onKeyChange?.(item, next) ?? next);
        /** While the ID is still the label-derived suggestion, it follows the label. */
        const changeLabel = (v: unknown) => {
          const next: Item = { ...item, [labelKey]: v };
          const auto = !lockReason && (!key || key === uniqueKey(label, taken(index), ""));
          const nextLabel = typeof v === "string" ? v : "";
          const sug = auto && slugKey(nextLabel) ? uniqueKey(nextLabel, taken(index)) : key;
          if (sug !== key) changeKeyed({ ...next, [keyName]: sug });
          else setItem(index, next);
        };
        const renderOne = (f: CollectorField) => <div key={f.key} className={f.type === "string_list" ? "md:col-span-2" : ""}>{renderField(f, item, item[f.key], errFor(index, f.key), (v) => patch({ [f.key]: v }))}</div>;
        return (
          <div key={index} data-object-item={index} className={`overflow-hidden rounded-lg border bg-white ${rowErr ? "border-rose-300 ring-2 ring-rose-100" : "border-stone-200/90"}`}>
            <div className="flex flex-wrap items-center gap-2 px-3 py-2">
              <button type="button" onClick={() => setOpen(isOpen ? null : index)} aria-expanded={isOpen} className="flex min-w-0 flex-1 items-center gap-2 text-left">
                {isOpen ? <ChevronDown className="h-3.5 w-3.5 shrink-0 text-stone-400" /> : <ChevronRight className="h-3.5 w-3.5 shrink-0 text-stone-400" />}
                <StatusDot ok={active && itemOn} />
                <span className="truncate text-sm font-medium text-stone-900">{label || key || m.newItem(noun)}</span>
                {key && <span className="shrink-0 rounded-md bg-stone-100 px-1.5 py-0.5 font-mono text-xs leading-4 text-stone-500">{key}</span>}
                {rowSummary?.(item)}
              </button>
              <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                {renderRowMeta?.(item, index)}
                {renderRowActions?.(item, index)}
                <Switch checked={itemOn} onCheckedChange={(v) => patch({ enabled: v })} aria-label={m.toggleAria(itemOn, noun, label || key)} />
                <Tooltip content={m.removeTip(noun)}><Button variant="danger-ghost" size="icon-xs" onClick={() => void remove(index)} aria-label={m.removeAria(noun, label || key)}><Trash2 className="h-3.5 w-3.5" /></Button></Tooltip>
              </div>
            </div>
            {renderRowFooter?.(item, index)}
            {isOpen && (
              <div className={`space-y-3 border-t border-stone-100 px-3 py-3 ${active && itemOn ? "" : "opacity-70"}`}>
                {renderItemHeader?.(item, index, patch)}
                <div className="grid grid-cols-1 gap-x-4 gap-y-3 md:grid-cols-2">
                  {labelField && renderField(labelField, item, item[labelKey], errFor(index, labelKey), changeLabel)}
                  <KeyField field={keyField} value={key} lockReason={lockReason} error={errFor(index, keyName)} onChange={(v) => changeKeyed({ ...item, [keyName]: v })} />
                  {basic.map(renderOne)}
                </div>
                {renderItemExtras?.(item, index, patch)}
                <SubSection title={m.scope} fields={scope} render={renderOne} forceOpen={scope.some((f) => errFor(index, f.key))} />
                <SubSection title={m.advanced(adv.length)} fields={adv} render={renderOne} forceOpen={adv.some((f) => errFor(index, f.key))} />
                {serverErr?.index === index && serverErr.key && !shown.some((f) => f.key === serverErr.key) && serverErr.key !== keyName && <FieldError message={errorMessage} />}
              </div>
            )}
          </div>
        );
      })}
      {items.length > 0 && <Button variant="soft" size="xs" onClick={() => add()}><Plus className="h-3 w-3" />{m.add(noun)}</Button>}
    </div>
  );
}

function KeyField({ field, value, lockReason, error, onChange }: { field?: CollectorField; value: string; lockReason: string | null; error: string | null; onChange: (v: string) => void }) {
  const id = useId();
  const help = field?.help;
  return (
    <div className="min-w-0">
      <div className="mb-1 flex items-center gap-1 text-xs font-medium text-stone-600">
        <label htmlFor={id}>{field?.label ?? "ID"}<span className="ml-0.5 text-rose-500" aria-hidden>*</span></label>
        {help && <Tooltip content={help}><span tabIndex={0} role="note" aria-label={help} className="inline-flex"><Info className="h-3 w-3 text-stone-400" aria-hidden /></span></Tooltip>}
      </div>
      <div className="relative">
        <Input id={id} size="sm" value={value} readOnly={Boolean(lockReason)} error={Boolean(error)} aria-invalid={Boolean(error) || undefined} placeholder={field?.placeholder}
          onChange={(e) => onChange(e.target.value.toLowerCase())} className={`font-mono ${lockReason ? "bg-stone-50 pr-8 text-stone-500 focus:ring-0" : ""}`} />
        {lockReason && <Tooltip content={lockReason}><span tabIndex={0} aria-label={lockReason} className="absolute top-1/2 right-2 inline-flex -translate-y-1/2 text-stone-400"><Lock className="h-3 w-3" /></span></Tooltip>}
      </div>
      <FieldError message={error} className="mt-1" />
    </div>
  );
}

function SubSection({ title, fields, render, forceOpen }: { title: string; fields: CollectorField[]; render: (f: CollectorField) => ReactNode; forceOpen: boolean }) {
  const [open, setOpen] = useState(forceOpen);
  useEffect(() => { if (forceOpen) setOpen(true); }, [forceOpen]);
  if (fields.length === 0) return null;
  return (
    <CollapsibleSection title={title} open={open} onToggle={() => setOpen((v) => !v)} className="rounded-lg">
      <div className="grid grid-cols-1 gap-x-4 gap-y-3 bg-stone-50/30 px-3 py-3 md:grid-cols-2">{fields.map(render)}</div>
    </CollapsibleSection>
  );
}
