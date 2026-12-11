import { useEffect, useRef, useState } from "react";
import { ArrowDown, ArrowUp, Info, Pencil, Plus, Trash2, TriangleAlert, X } from "lucide-react";
import { DOM_CLS, type DomainRegistry } from "../../domains";
import { tr, useT } from "../../i18n";
import type { BucketRule, BucketsConfig, DomainId } from "../../types";
import { bucketDomainOf, cloneBuckets } from "../../utils/rules";
import { FieldError } from "../FormBits";
import { Badge, Button, Input, Tooltip } from "../ui";
import { PatternAdder, PatternChip, type ConfirmFn } from "./shared";

export interface BucketRename { from: string; to: string; }

export function bucketNameError(name: string, buckets: BucketsConfig, except?: string): string | null {
  const n = name.trim();
  if (!n) return tr().wechat.buckets.nameEmpty;
  if (Object.keys(buckets.buckets).some((k) => k !== except && k.trim().toLowerCase() === n.toLowerCase())) return tr().wechat.buckets.nameTaken;
  return null;
}

export function DomainBucketsEditor({
  domainId, registry, buckets, derivedDefault, defaultDomainLabel, savedNames, renames, error, confirm, onChange, highlightBucket,
}: {
  domainId: DomainId; registry: DomainRegistry; buckets: BucketsConfig; derivedDefault: string; defaultDomainLabel: string;
  savedNames: Set<string>; renames: Record<string, string>; error: { field?: string; message: string } | null;
  confirm: ConfirmFn; onChange: (next: BucketsConfig, rename?: BucketRename) => void; highlightBucket?: string | null;
}) {
  const m = useT().wechat.buckets;
  const mine = Object.entries(buckets.buckets).filter(([, b]) => bucketDomainOf(registry, b.domain) === domainId).map(([n]) => n);
  const autoCreated = registry.defaultId === domainId && !buckets.buckets[derivedDefault] ? derivedDefault : null;
  const [adding, setAdding] = useState(false);
  const [focusedBucket, setFocusedBucket] = useState<string | null>(null);
  const listRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!highlightBucket) return;
    setFocusedBucket(highlightBucket);
    const raf = window.requestAnimationFrame(() => {
      const container = listRef.current;
      if (!container) return;
      for (const el of container.querySelectorAll<HTMLElement>("[data-bucket]")) {
        if (el.dataset.bucket === highlightBucket) {
          el.scrollIntoView({ block: "center", behavior: "smooth" });
          break;
        }
      }
    });
    const t = window.setTimeout(() => setFocusedBucket(null), 2600);
    return () => { window.cancelAnimationFrame(raf); window.clearTimeout(t); };
  }, [highlightBucket]);

  const update = (fn: (next: BucketsConfig) => void, rename?: BucketRename) => { const next = cloneBuckets(buckets); fn(next); onChange(next, rename); };
  const rebuild = (list: [string, BucketRule][], rename?: BucketRename) => {
    const next = cloneBuckets(buckets); next.buckets = Object.fromEntries(list);
    if (rename && next.default_bucket === rename.from) next.default_bucket = rename.to;
    onChange(next, rename);
  };
  function move(name: string, dir: -1 | 1) {
    const pos = mine.indexOf(name), other = mine[pos + dir];
    if (pos < 0 || !other) return;
    const list = Object.entries(cloneBuckets(buckets).buckets), i = list.findIndex(([n]) => n === name), j = list.findIndex(([n]) => n === other);
    [list[i], list[j]] = [list[j], list[i]]; rebuild(list);
  }
  function rename(oldName: string, newName: string): string | null {
    const n = newName.trim();
    if (n === oldName) return null;
    const e = bucketNameError(n, buckets, oldName);
    if (e) return e;
    rebuild(Object.entries(cloneBuckets(buckets).buckets).map(([k, v]) => [k === oldName ? n : k, v]), { from: oldName, to: n });
    return null;
  }
  async function remove(name: string) {
    const b = buckets.buckets[name], kw = (b?.chat_keywords.length ?? 0) + (b?.content_keywords?.length ?? 0);
    const ok = await confirm({
      title: m.deleteTitle(name),
      description: m.deleteDesc(kw, b?.scoped_rules?.length ?? 0, defaultDomainLabel),
      confirmText: m.deleteConfirm, tone: "danger",
    });
    if (ok) update((next) => { delete next.buckets[name]; });
  }
  function add(name: string): string | null {
    const e = bucketNameError(name, buckets);
    if (e) return e;
    update((next) => { next.buckets[name.trim()] = { domain: domainId, chat_keywords: [] }; });
    return null;
  }

  return (
    <div className="space-y-3">
      <div className="flex items-center gap-2 rounded-lg bg-stone-100/70 px-3 py-2 text-xs text-stone-500">
        <Info className="h-3.5 w-3.5 shrink-0 text-stone-400" />
        <span>{m.matchHint(defaultDomainLabel, <code className="font-mono text-violet-600">re:</code>)}</span>
      </div>
      {mine.length === 0 && !autoCreated && <div className="rounded-lg border border-dashed border-stone-300 px-3 py-4 text-center text-xs text-stone-400">{m.none}</div>}
      {autoCreated && <div className="rounded-lg border border-dashed border-stone-300 px-3 py-2.5 text-xs text-stone-500">{m.autoCreate(autoCreated)}</div>}
      <div ref={listRef} className="space-y-2">
        {mine.map((name, i) => (
          <BucketRow
            key={name} name={name} rule={buckets.buckets[name]} first={i === 0} last={i === mine.length - 1}
            isCatchAll={derivedDefault === name} renamedFrom={renames[name] ?? null} isSaved={savedNames.has(name)}
            highlighted={focusedBucket === name}
            error={error?.field === `buckets.${name}` || error?.field?.startsWith(`buckets.${name}.`) ? error : null}
            onMove={(dir) => move(name, dir)} onRename={(v) => rename(name, v)} onDelete={() => void remove(name)}
            onEdit={(fn) => update((next) => fn(next.buckets[name]))}
          />
        ))}
      </div>
      {adding ? <NewBucketInput onCreate={add} onCancel={() => setAdding(false)} onDone={() => setAdding(false)} /> : (
        <button type="button" onClick={() => setAdding(true)} className="flex w-full items-center justify-center gap-1 rounded-lg border border-dashed border-stone-300 py-2 text-xs font-medium text-stone-500 transition hover:border-stone-400 hover:bg-white hover:text-stone-900">
          <Plus className="h-3.5 w-3.5" />{m.add}
        </button>
      )}
    </div>
  );
}

const KW_ROWS: Array<{ key: "chat_keywords" | "content_keywords"; label: "chatKeywords" | "contentKeywords"; placeholder: "chatKeywordsPlaceholder" | "contentKeywordsPlaceholder"; small?: boolean }> = [
  { key: "chat_keywords", label: "chatKeywords", placeholder: "chatKeywordsPlaceholder" },
  { key: "content_keywords", label: "contentKeywords", placeholder: "contentKeywordsPlaceholder", small: true },
];

function BucketRow({ name, rule, first, last, isCatchAll, renamedFrom, isSaved, highlighted, error, onMove, onRename, onDelete, onEdit }: {
  name: string; rule: BucketRule; first: boolean; last: boolean; isCatchAll: boolean; renamedFrom: string | null; isSaved: boolean; highlighted?: boolean;
  error: { field?: string; message: string } | null; onMove: (dir: -1 | 1) => void; onRename: (v: string) => string | null;
  onDelete: () => void; onEdit: (fn: (b: BucketRule) => void) => void;
}) {
  const m = useT().wechat.buckets;
  const [editing, setEditing] = useState(false), [val, setVal] = useState(name), [err, setErr] = useState("");
  const chip = `${DOM_CLS.chip} ${DOM_CLS.ring}`;
  const fieldErr = (k: string) => (error?.field === `buckets.${name}.${k}` ? error.message : null);
  const nameErr = error && (error.field === `buckets.${name}` || error.field === `buckets.${name}.name`) ? error.message : null;
  const commit = () => { const e = onRename(val); if (e) setErr(e); else { setEditing(false); setErr(""); } };

  return (
    <div data-bucket={name} className={`rounded-lg p-2.5 ring-1 transition-colors ${error ? "bg-white ring-rose-300" : highlighted ? "bg-amber-50/80 ring-amber-300" : "bg-white ring-stone-200"}`} aria-invalid={!!error || undefined} tabIndex={error ? -1 : undefined}>
      <div className="flex items-center gap-1">
        {editing ? (
          <Input autoFocus size="sm" value={val} error={!!err} aria-label={m.nameAria} wrapperClassName="min-w-0 flex-1" className="h-7 px-1.5"
            onChange={(e) => { setVal(e.target.value); setErr(""); }}
            onKeyDown={(e) => { if (e.key === "Enter") commit(); else if (e.key === "Escape") { setVal(name); setEditing(false); setErr(""); } }} onBlur={commit} />
        ) : (
          <span className="flex min-w-0 flex-1 items-center gap-1.5">
            <span className="truncate text-sm font-semibold text-stone-800">{name}</span>
            {isCatchAll && <Tooltip content={m.catchAllTip}><span><Badge tone="neutral" ring>{m.catchAll}</Badge></span></Tooltip>}
            {!isSaved && !renamedFrom && <Badge tone="indigo">{m.isNew}</Badge>}
            {highlighted && <Badge tone="warn">{m.located}</Badge>}
          </span>
        )}
        <Tooltip content={m.moveUpTip}><Button variant="ghost" size="icon-xs" disabled={first} onClick={() => onMove(-1)} aria-label={m.moveUpAria(name)}><ArrowUp className="h-3 w-3" /></Button></Tooltip>
        <Tooltip content={m.moveDownTip}><Button variant="ghost" size="icon-xs" disabled={last} onClick={() => onMove(1)} aria-label={m.moveDownAria(name)}><ArrowDown className="h-3 w-3" /></Button></Tooltip>
        <Tooltip content={m.renameTip}><Button variant="ghost" size="icon-xs" onClick={() => { setVal(name); setEditing(true); }} aria-label={m.renameAria(name)}><Pencil className="h-3 w-3" /></Button></Tooltip>
        <Tooltip content={m.deleteTip}><Button variant="danger-ghost" size="icon-xs" onClick={onDelete} aria-label={m.deleteAria(name)}><Trash2 className="h-3 w-3" /></Button></Tooltip>
      </div>
      <FieldError message={err} className="mt-0.5" /><FieldError message={nameErr} className="mt-0.5" />
      {renamedFrom && (
        <div className="mt-1 flex items-start gap-1 text-xs text-amber-700"><TriangleAlert className="mt-0.5 h-3 w-3 shrink-0" />{m.renamedFrom(renamedFrom)}</div>
      )}
      <div className="mt-2 space-y-1.5">
        {KW_ROWS.map((row) => {
          const list = rule[row.key] ?? [];
          return (
            <div key={row.key}>
              <div className="flex flex-wrap items-start gap-1">
                <span className="w-16 shrink-0 pt-0.5 text-xs text-stone-500">{m[row.label]}</span>
                {list.map((kw) => <PatternChip key={kw} value={kw} small={row.small} tone={row.small ? undefined : chip} onRemove={() => onEdit((b) => void (b[row.key] = (b[row.key] ?? []).filter((k) => k !== kw)))} />)}
                <PatternAdder existing={list} placeholder={m[row.placeholder]} ariaLabel={m.addKeywordAria(name, m[row.label])} onAdd={(kw) => onEdit((b) => void (b[row.key] = [...(b[row.key] ?? []), kw]))} />
              </div>
              <FieldError message={fieldErr(row.key)} />
            </div>
          );
        })}
        {(rule.scoped_rules?.length ?? 0) > 0 && <div className="text-xs text-stone-400">{m.scopedRules(rule.scoped_rules!.length)}</div>}
        <FieldError message={fieldErr("scoped_rules")} />
      </div>
    </div>
  );
}

function NewBucketInput({ onCreate, onCancel, onDone }: { onCreate: (name: string) => string | null; onCancel: () => void; onDone: () => void }) {
  const m = useT().wechat.buckets;
  const [val, setVal] = useState(""), [err, setErr] = useState("");
  const submit = () => { const e = onCreate(val); if (e) setErr(e); else onDone(); };
  return (
    <div>
      <div className="flex items-center gap-1">
        <Input autoFocus size="sm" value={val} error={!!err} aria-label={m.newNameAria} placeholder={m.newNamePlaceholder} wrapperClassName="min-w-0 flex-1"
          onChange={(e) => { setVal(e.target.value); setErr(""); }} onKeyDown={(e) => { if (e.key === "Enter") submit(); else if (e.key === "Escape") onCancel(); }} />
        <Button variant="secondary" size="sm" onClick={submit}>{m.addBtn}</Button>
        <Button variant="ghost" size="icon-sm" onClick={onCancel} aria-label={m.cancelNew}><X className="h-3.5 w-3.5" /></Button>
      </div>
      <FieldError message={err} className="mt-0.5" />
    </div>
  );
}
