import { useId, useMemo, useState } from "react";
import { ArrowLeft, ArrowRight, ChevronDown, ChevronRight, Lock, Merge, Pencil, Plus, Trash2, TriangleAlert, X } from "lucide-react";
import { DOM_CLS, domStyle } from "../../domains";
import { tr, useT } from "../../i18n";
import type { DomainConfig, DomainUsage } from "../../types";
import { FieldError, StatusDot } from "../FormBits";
import {
  Badge, Button, COLOR_SWATCHES, ColorPicker, Dialog, DialogContent, DialogDescription, DialogTitle,
  Input, SegmentedControl, Switch, Textarea, Tooltip,
} from "../ui";
import { ErrorAlert, LabelRow, TextField } from "./formBits";
import type { SaveError } from "./ConfigDraftProvider";

// Workspaces on the Sources page: workspace card, basic edit dialog, alias chips and the "new isolated workspace" dialog.

export const EMPTY_USAGE: DomainUsage = { todo_items: 0, todo_open: 0, buckets: [], recent_messages: 0, spellings_in_use: [] };
const norm = (s: string) => s.trim().toLowerCase();
const spellingsOf = (d: DomainConfig) => [d.id, d.label, d.short_label, d.brief_tag, ...(d.aliases ?? [])].filter((s): s is string => typeof s === "string" && s.trim() !== "");
const slugify = (s: string) => s.trim().toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^[^a-z]+/, "").replace(/-+$/g, "");

function deriveUniqueDomainId(label: string, domains: DomainConfig[], reserved: string[], idPattern: RegExp | null): string {
  if (!label.trim()) return "";
  const taken = (c: string) =>
    (idPattern && !idPattern.test(c)) || reserved.some((r) => norm(r) === norm(c)) ||
    domains.some((d) => norm(d.id) === norm(c) || spellingsOf(d).some((s) => norm(s) === norm(c)) || norm(d.inbox_dir.replace(/\/+$/, "").split("/").pop() ?? "") === norm(c));
  const base = slugify(label).slice(0, 28).replace(/-+$/g, "");
  if (base && !taken(base)) return base;
  const prefix = (base || "space").slice(0, 27).replace(/-+$/g, "") || "space";
  for (let i = 1; i < 1000; i++) if (!taken(`${prefix}-${i}`)) return `${prefix}-${i}`;
  return `d-${Date.now().toString(36).slice(-6)}`;
}

/** Header of a workspace tab. `connections` / `repos` / `routes`: how many sources, repositories and WeChat rules point here (delete blockers).
 *  `onMerge`: only for a saved, non-default workspace (opens the merge wizard). */
export function WorkspaceCard({ domain: d, index, total, isNew, isDirty, usage, connections, repos, routes, hasError, onPatch, onEdit, onMove, onDelete, onMerge }: {
  domain: DomainConfig; index: number; total: number; isNew: boolean; isDirty: boolean; usage: DomainUsage;
  connections: number; repos: number; routes: number; hasError: boolean; onPatch: (patch: Partial<DomainConfig>) => void;
  onEdit: () => void; onMove: (dir: -1 | 1) => void; onDelete: () => void; onMerge?: () => void;
}) {
  const tc = useT().settings.domains.card, tm = useT().settings.workspaces.merge;
  const blockers = [
    !isNew && usage.todo_items > 0 && tc.todoItems(usage.todo_items),
    !isNew && usage.recent_messages > 0 && tc.recentMessages(usage.recent_messages),
    connections > 0 && tc.hasSources(connections),
    repos > 0 && tc.hasRepos(repos),
    d.is_default && tc.isDefault,
    total <= 1 && tc.lastOne,
  ].filter(Boolean) as string[];
  const deleteTip = blockers.length ? tc.cantDelete(blockers) : isNew ? tc.deleteNew : routes > 0 ? tc.deleteWithRoutes(routes) : tc.deleteUnused;

  return (
    <div
      data-domain-card={d.id} style={domStyle(d.color)}
      onClick={(e) => { if (!(e.target as HTMLElement).closest("button, input, a, [role='button']")) onEdit(); }}
      className={`group flex cursor-pointer items-start justify-between gap-3 rounded-xl border bg-white px-4 py-3 transition-colors ${hasError ? "border-rose-300 ring-2 ring-rose-100" : "border-stone-200/90 hover:border-stone-300 hover:bg-stone-50/40"}`}
    >
      <div className="flex min-w-0 flex-1 items-start gap-3">
        <div className="pt-0.5"><ColorPicker value={d.color} onChange={(color) => onPatch({ color })} ariaLabel={tc.colorAria(d.label || d.id)} /></div>
        <div className="min-w-0 flex-1 space-y-1">
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="text-sm font-semibold text-stone-900">{d.label || d.id}</span>
            <Tooltip content={isNew ? tc.idNewTip : tr().settings.domains.idTooltip}>
              <span className="rounded-md bg-stone-100 px-1.5 py-0.5 font-mono text-xs leading-4 text-stone-500">{d.id}</span>
            </Tooltip>
            {isNew && <Badge tone="indigo">{tc.isNew}</Badge>}
            {!isNew && isDirty && <Badge tone="warn">{tc.unsaved}</Badge>}
            {d.is_default && <Badge tone="dark">{tc.defaultDomain}</Badge>}
            {d.isolation === "strict" && <Badge tone="neutral"><Lock className="h-3 w-3" />{tc.strict}</Badge>}
            {d.work && <Badge tone="neutral">{tc.work}</Badge>}
          </div>
          {d.description && <p className="truncate text-xs leading-relaxed text-stone-500">{d.description}</p>}
        </div>
      </div>
      <div className="flex shrink-0 items-center gap-0.5">
        <Tooltip content={tc.moveLeft}><Button variant="ghost" size="icon-xs" disabled={index === 0} onClick={() => onMove(-1)} aria-label={tc.moveLeftAria(d.label)}><ArrowLeft className="h-3.5 w-3.5" /></Button></Tooltip>
        <Tooltip content={tc.moveRight}><Button variant="ghost" size="icon-xs" disabled={index === total - 1} onClick={() => onMove(1)} aria-label={tc.moveRightAria(d.label)}><ArrowRight className="h-3.5 w-3.5" /></Button></Tooltip>
        {onMerge && <Tooltip content={`${tm.action}\n${tm.actionTip}`}><Button variant="ghost" size="icon-xs" onClick={onMerge} aria-label={tm.actionAria(d.label || d.id)}><Merge className="h-3.5 w-3.5" /></Button></Tooltip>}
        <Tooltip content={deleteTip}><span tabIndex={blockers.length ? 0 : -1} className="inline-flex"><Button variant="danger-ghost" size="icon-xs" disabled={blockers.length > 0} onClick={onDelete} aria-label={tc.deleteAria(d.label)}><Trash2 className="h-3.5 w-3.5" /></Button></span></Tooltip>
        <span className="mx-1 h-4 w-px bg-stone-200/90" aria-hidden="true" />
        <Button variant="secondary" size="xs" onClick={onEdit}><Pencil className="h-3 w-3" />{tc.configure}</Button>
      </div>
    </div>
  );
}

export function WorkspaceEditDialog({ domain: d, isNew, isDirty, anyDirty, saving, baseline, others, usage, error, onPatch, onMakeDefault, onSave, onClose }: {
  domain: DomainConfig; isNew: boolean; isDirty: boolean; anyDirty: boolean; saving: boolean; baseline?: DomainConfig;
  others: DomainConfig[]; usage: DomainUsage; error: SaveError | null; onPatch: (patch: Partial<DomainConfig>) => void;
  onMakeDefault: () => void; onSave: () => Promise<void>; onClose: () => void;
}) {
  const td = useT().settings.domains, tg = td.dialog;
  const descId = useId(), labelId = useId(), replyStyleId = useId();
  const errField = error?.field;
  const errOn = (f: string) => !!error && errField === f;
  const errText = (f: string) => (errOn(f) ? error?.message : null);
  const showCustomTags = d.short_label !== d.label || d.brief_tag !== d.label || errOn("short_label") || errOn("brief_tag");
  const inUse = new Set(usage.spellings_in_use.map(norm));
  const otherSpellings = new Map<string, string>();
  for (const o of others) for (const s of spellingsOf(o)) if (!otherSpellings.has(norm(s))) otherSpellings.set(norm(s), o.label || o.id);
  const orphaned = baseline
    ? (["label", "short_label", "brief_tag"] as const).map((k) => baseline[k]).filter((old, i, arr) => old && arr.indexOf(old) === i && inUse.has(norm(old)) && !spellingsOf(d).some((s) => norm(s) === norm(old)))
    : [];
  const toggleCards = [
    { key: "isolation", title: tg.isolation, desc: d.isolation === "strict" ? tg.isolationStrictDesc : tg.isolationNormalDesc, control: <SegmentedControl value={d.isolation} onChange={(v) => onPatch({ isolation: v })} options={[{ value: "strict", label: tg.strict }, { value: "normal", label: tg.normal }]} /> },
    { key: "work", title: tg.work, desc: d.work ? tg.workOnDesc : tg.workOffDesc, control: <Switch checked={d.work} onCheckedChange={(v) => onPatch({ work: v })} label={d.work ? tg.on : tg.off} /> },
    { key: "calendar", title: tg.calendar, desc: d.calendar ? tg.calendarOnDesc : tg.calendarOffDesc, control: <Switch checked={Boolean(d.calendar)} onCheckedChange={(v) => onPatch({ calendar: v })} label={d.calendar ? tg.on : tg.off} /> },
  ];

  return (
    <Dialog open onOpenChange={(next) => !next && onClose()}>
      <DialogContent overlayClassName="z-[60]" className="z-[60] flex max-h-[min(84vh,720px)] w-[calc(100vw-2rem)] max-w-3xl flex-col" aria-label={tg.aria(d.label || d.id)}>
        <div data-domain-dialog={d.id} style={domStyle(d.color)} className="flex min-h-0 flex-1 flex-col">
          <div className="flex shrink-0 items-center justify-between gap-3 border-b border-stone-100 px-5 py-3">
            <div className="flex min-w-0 flex-1 items-center gap-2.5">
              <fieldset disabled={saving} className="m-0 flex min-w-0 border-0 p-0">
                <ColorPicker value={d.color} onChange={(color) => onPatch({ color })} ariaLabel={td.card.colorAria(d.label || d.id)} invalid={errOn("color")} />
              </fieldset>
              <DialogTitle className="truncate text-base font-semibold text-stone-900">{d.label || d.id}</DialogTitle>
              <DialogDescription className="sr-only">{tg.description}</DialogDescription>
              {isNew && <Badge tone="indigo">{tg.isNew}</Badge>}
              {d.is_default && <Badge tone="dark">{tg.defaultDomain}</Badge>}
            </div>
            <div className="flex shrink-0 items-center gap-1">
              {!d.is_default && <Button variant="ghost" size="xs" disabled={saving} onClick={onMakeDefault} className="text-stone-500 hover:text-stone-900">{tg.makeDefault}</Button>}
              <Tooltip content={tg.close} shortcut="Esc"><Button variant="ghost" size="icon-sm" onClick={onClose} aria-label={tg.closeAria}><X className="h-4 w-4" /></Button></Tooltip>
            </div>
          </div>

          <div className="min-h-0 flex-1 overflow-y-auto bg-white">
            {/* Frozen while a save is in flight: the reply replaces the draft. */}
            <fieldset disabled={saving} className="m-0 min-w-0 space-y-4 border-0 px-5 py-4">
              {errOn("color") && <FieldError message={error?.message} className="mt-1" />}
              <div className="grid grid-cols-1 gap-3 md:grid-cols-12">
                <div className="min-w-0 md:col-span-4">
                  <LabelRow htmlFor={labelId} label={tg.name} required />
                  <Input id={labelId} size="sm" value={d.label} error={errOn("label")} placeholder={tg.namePlaceholder} aria-invalid={errOn("label") || undefined}
                    onChange={(e) => onPatch(showCustomTags ? { label: e.target.value } : { label: e.target.value, short_label: e.target.value, brief_tag: e.target.value })} />
                  <FieldError message={errText("label")} className="mt-1" />
                </div>
                {isNew && (
                  <div className="min-w-0 md:col-span-3">
                    <TextField label={tg.inbox} value={d.inbox_dir} onChange={(v) => onPatch({ inbox_dir: v })} mono tooltip={tg.inboxTip} error={errOn("inbox_dir")} errorText={errText("inbox_dir")} />
                  </div>
                )}
                <div className={`min-w-0 ${isNew ? "md:col-span-5" : "md:col-span-8"}`}>
                  <LabelRow label={tg.aliases} tooltip={tg.aliasesTip} />
                  <AliasInput aliases={d.aliases ?? []} inUse={inUse} ownSpellings={[d.id, d.label, d.short_label, d.brief_tag]} otherSpellings={otherSpellings} error={errOn("aliases")} onChange={(aliases) => onPatch({ aliases })} />
                  <FieldError message={errText("aliases")} className="mt-1" />
                  {orphaned.length > 0 && (
                    <div className="mt-1.5 flex flex-wrap items-center gap-1.5 text-xs text-amber-700">
                      <TriangleAlert className="h-3.5 w-3.5" />{tg.orphaned(orphaned)}
                      <Button variant="soft" size="xs" onClick={() => onPatch({ aliases: [...(d.aliases ?? []), ...orphaned] })}><Plus className="h-3 w-3" />{tg.addAliases}</Button>
                    </div>
                  )}
                </div>
              </div>
              {showCustomTags && (
                <div className="grid grid-cols-1 gap-3 rounded-lg border border-stone-200/75 bg-stone-50/45 p-3 sm:grid-cols-2">
                  <TextField label={tg.shortLabel} value={d.short_label} onChange={(v) => onPatch({ short_label: v })} error={errOn("short_label")} errorText={errText("short_label")} placeholder={tg.shortLabelPlaceholder} />
                  <TextField label={tg.tag} value={d.brief_tag} onChange={(v) => onPatch({ brief_tag: v })} error={errOn("brief_tag")} errorText={errText("brief_tag")} placeholder={tg.tagPlaceholder} />
                </div>
              )}
              <div className="min-w-0">
                <LabelRow htmlFor={descId} label={tg.descLabel} tooltip={tg.descTip} />
                {d.description.includes("\n")
                  ? <Textarea id={descId} rows={2} value={d.description} error={errOn("description")} onChange={(e) => onPatch({ description: e.target.value })} placeholder={tg.descPlaceholder} className="resize-none rounded-lg px-2.5 py-1.5 text-sm" />
                  : <Input id={descId} size="sm" value={d.description} error={errOn("description")} onChange={(e) => onPatch({ description: e.target.value })} placeholder={tg.descPlaceholder} title={d.description || undefined} />}
                <FieldError message={errText("description")} className="mt-1" />
              </div>
              <div className="min-w-0">
                <LabelRow htmlFor={replyStyleId} label={tg.replyStyle} />
                <Textarea id={replyStyleId} rows={2} maxLength={300} value={d.reply_style ?? ""} error={errOn("reply_style")} aria-describedby={`${replyStyleId}-hint`} onChange={(e) => onPatch({ reply_style: e.target.value || undefined })} placeholder={tg.replyStylePlaceholder} className="resize-none rounded-lg px-2.5 py-1.5 text-sm" />
                <p id={`${replyStyleId}-hint`} className="mt-1 text-xs leading-relaxed text-stone-500">{tg.replyStyleHint}</p>
                <FieldError message={errText("reply_style")} className="mt-1" />
              </div>
              <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                {toggleCards.map((c) => (
                  <div key={c.key} className={`rounded-lg border px-3.5 py-3 ${errOn(c.key) ? "border-rose-300 bg-rose-50/30" : "border-stone-200/80 bg-stone-50/50"}`}>
                    <div className="flex min-h-7 items-center justify-between gap-2"><span className="text-sm font-medium text-stone-900">{c.title}</span>{c.control}</div>
                    <p className="mt-1 text-xs leading-relaxed text-stone-500">{c.desc}</p>
                    <FieldError message={errText(c.key)} className="mt-1" />
                  </div>
                ))}
              </div>
              {(errOn("id") || errOn("inbox_dir") || errOn("is_default") || (error && !errField)) && <FieldError message={error?.message} className="mt-1" />}
            </fieldset>
          </div>

          <div className="shrink-0 border-t border-stone-100 bg-white px-5 py-3">
            {error && <ErrorAlert className="mb-2.5">{error.message}</ErrorAlert>}
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="text-xs text-stone-500">
                {isDirty ? <span className="inline-flex items-center gap-1.5 font-medium text-amber-700"><StatusDot warn />{tg.thisDirty}</span>
                  : anyDirty ? <span className="inline-flex items-center gap-1.5 text-amber-700"><span className="h-1.5 w-1.5 rounded-full bg-amber-400" />{tg.otherDirty}</span> : null}
              </span>
              <div className="flex items-center gap-1.5">
                <Button variant={anyDirty ? "secondary" : "primary"} size="sm" onClick={onClose}>{anyDirty ? tg.closeDraft : tg.done}</Button>
                {anyDirty && <Button variant="primary" size="sm" loading={saving} onClick={() => void onSave()}>{saving ? tg.saving : tg.saveChanges}</Button>}
              </div>
            </div>
          </div>
        </div>
      </DialogContent>
    </Dialog>
  );
}

function AliasInput({ aliases, inUse, ownSpellings, otherSpellings, error, onChange }: {
  aliases: string[]; inUse: Set<string>; ownSpellings: string[]; otherSpellings: Map<string, string>;
  error?: boolean; onChange: (aliases: string[]) => void;
}) {
  const ta = useT().settings.domains.alias;
  const [val, setVal] = useState("");
  const [err, setErr] = useState("");

  function addParts(parts: string[], tail: string) {
    const next = [...aliases];
    for (let i = 0; i < parts.length; i++) {
      const v = parts[i].trim();
      if (!v) continue;
      const reason = next.some((a) => norm(a) === norm(v)) ? ta.already(v)
        : ownSpellings.some((s) => s && norm(s) === norm(v)) ? ta.own(v)
        : otherSpellings.get(norm(v)) ? ta.taken(v, otherSpellings.get(norm(v)) ?? "") : null;
      if (reason) { setErr(reason); if (next.length !== aliases.length) onChange(next); setVal([...parts.slice(i), tail].join(",")); return; }
      next.push(v);
    }
    if (next.length !== aliases.length) onChange(next);
    setErr(""); setVal(tail);
  }

  return (
    <div>
      <div className={`flex min-h-8 flex-wrap items-center gap-1 rounded-lg border bg-white px-1.5 py-0.5 transition focus-within:ring-2 focus-within:ring-stone-900/10 ${error || err ? "border-rose-300 focus-within:border-rose-500" : "border-stone-200 focus-within:border-stone-900"}`}>
        {aliases.map((a) => (
          <span key={a} className={`inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 text-xs font-medium ${DOM_CLS.chip} ${DOM_CLS.ring}`}>
            {a}
            {inUse.has(norm(a)) ? (
              <Tooltip content={ta.inUseTip}>
                <span className="inline-flex" tabIndex={0} aria-label={ta.inUseAria(a)}><Lock className="h-3 w-3 opacity-70" /></span>
              </Tooltip>
            ) : (
              <button type="button" onClick={() => onChange(aliases.filter((x) => x !== a))} aria-label={ta.removeAria(a)} className="opacity-60 transition hover:text-rose-600 hover:opacity-100"><X className="h-3 w-3" /></button>
            )}
          </span>
        ))}
        <input
          value={val} aria-label={ta.addAria} placeholder={aliases.length ? ta.morePlaceholder : ta.firstPlaceholder}
          onChange={(e) => { setErr(""); /* i18n-ignore: accepts ASCII and full-width commas */ if (/[,，]/.test(e.target.value)) { const parts = e.target.value.split(/[,，]/); const tail = parts.pop() ?? ""; addParts(parts, tail); } else setVal(e.target.value); }}
          onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); addParts([val], ""); } else if (e.key === "Escape") { setVal(""); setErr(""); } }}
          onBlur={() => { if (val.trim()) addParts([val], ""); }}
          className="min-w-[6rem] flex-1 bg-transparent px-1 py-0.5 text-sm text-stone-900 placeholder:text-stone-400 focus:outline-none"
        />
      </div>
      <FieldError message={err} className="mt-1" />
    </div>
  );
}

export function AddWorkspaceDialog({ domains, reserved, idPattern, idPatternText, usedColors, onAdd, onCancel }: {
  domains: DomainConfig[]; reserved: string[]; idPattern: RegExp | null; idPatternText: string; usedColors: string[]; onAdd: (d: DomainConfig) => void; onCancel: () => void;
}) {
  const tn = useT().settings.domains.add;
  const [label, setLabel] = useState(""), [id, setId] = useState(""), [idTouched, setIdTouched] = useState(false);
  const [inbox, setInbox] = useState(""), [inboxTouched, setInboxTouched] = useState(false), [showAdvanced, setShowAdvanced] = useState(false), [submitted, setSubmitted] = useState(false);
  const [color, setColor] = useState(() => COLOR_SWATCHES.find((c) => !usedColors.includes(c)) ?? COLOR_SWATCHES[0]);
  const autoId = useMemo(() => deriveUniqueDomainId(label, domains, reserved, idPattern), [label, domains, reserved, idPattern]);
  const effectiveId = idTouched ? id : autoId, effectiveInbox = inboxTouched ? inbox : effectiveId ? `inbox/${effectiveId}` : "";
  const idError = useMemo(() => {
    const v = effectiveId.trim();
    if (!v) return tn.idRequired;
    if (idPattern && !idPattern.test(v)) return tn.idPattern(idPatternText);
    if (reserved.some((r) => norm(r) === norm(v))) return tn.reserved(v);
    if (domains.some((d) => norm(d.id) === norm(v))) return tn.idExists(v);
    const clash = domains.find((d) => spellingsOf(d).some((s) => norm(s) === norm(v)));
    return clash ? tn.clash(clash.label || clash.id) : null;
  }, [effectiveId, idPattern, idPatternText, reserved, domains]);
  const labelError = label.trim() ? null : tn.labelRequired, inboxError = effectiveInbox.trim() ? null : tn.inboxRequired;

  function submit() {
    setSubmitted(true);
    if (labelError) return;
    if (idError || inboxError) { setShowAdvanced(true); return; }
    const l = label.trim();
    onAdd({ id: effectiveId.trim(), label: l, short_label: l, brief_tag: l, aliases: [], color, inbox_dir: effectiveInbox.trim(), isolation: "strict", work: false, is_default: false, description: "" });
  }

  return (
    <Dialog open onOpenChange={(next) => !next && onCancel()}>
      <DialogContent overlayClassName="z-[60]" className="z-[60] flex w-[calc(100vw-2rem)] max-w-lg flex-col" aria-label={tn.aria}>
        <div style={domStyle(color)} className="flex flex-col">
          <div className="flex shrink-0 items-center justify-between gap-3 border-b border-stone-100 px-5 py-3.5">
            <div className="flex min-w-0 items-center gap-2.5">
              <ColorPicker value={color} onChange={setColor} used={usedColors} ariaLabel={tn.colorAria} />
              <div className="min-w-0">
                <DialogTitle className="text-base font-semibold text-stone-900">{tn.title}</DialogTitle>
                <DialogDescription className="sr-only">{tn.description}</DialogDescription>
              </div>
            </div>
            <Tooltip content={tn.close} shortcut="Esc"><Button variant="ghost" size="icon-sm" onClick={onCancel} aria-label={tn.closeAria}><X className="h-4 w-4" /></Button></Tooltip>
          </div>
          <form onSubmit={(e) => { e.preventDefault(); submit(); }}>
            <div className="space-y-3.5 px-5 py-4">
              <TextField label={tn.name} required autoFocus value={label} onChange={setLabel} placeholder={tn.namePlaceholder} error={submitted && !!labelError} errorText={submitted ? labelError : null} />
              <div className="rounded-lg border border-stone-200/80 bg-stone-50/60">
                <button type="button" onClick={() => setShowAdvanced((v) => !v)} className="flex w-full items-center justify-between gap-2 px-3 py-2 text-left text-xs text-stone-500 transition hover:text-stone-900">
                  <span className="flex min-w-0 items-center gap-1.5 truncate">
                    {showAdvanced ? <ChevronDown className="h-3.5 w-3.5 shrink-0 text-stone-400" /> : <ChevronRight className="h-3.5 w-3.5 shrink-0 text-stone-400" />}
                    {effectiveId ? <span className="truncate">{tn.preview(<span className="font-mono text-stone-700">{effectiveId}</span>, <span className="font-mono text-stone-700">{effectiveInbox}</span>, <span className="mx-1 text-stone-300">·</span>)}</span> : <span>{tn.autoGen}</span>}
                  </span>
                  <span className="shrink-0 font-medium text-stone-500">{showAdvanced ? tn.collapse : tn.customize}</span>
                </button>
                {showAdvanced && (
                  <div className="grid grid-cols-1 gap-3 border-t border-stone-200/70 bg-white px-3 py-3 sm:grid-cols-2">
                    <TextField label="id" required mono value={effectiveId} onChange={(v) => { setIdTouched(true); setId(v); }} placeholder={tn.idPlaceholder} tooltip={tr().settings.domains.idTooltip} error={!!idError && (submitted || idTouched)} errorText={submitted || idTouched ? idError : null} />
                    <TextField label={tn.inbox} required mono value={effectiveInbox} onChange={(v) => { setInboxTouched(true); setInbox(v); }} placeholder="inbox/<id>" error={submitted && !!inboxError} errorText={submitted ? inboxError : null} />
                  </div>
                )}
              </div>
            </div>
            <div className="flex items-center justify-end gap-1.5 border-t border-stone-100 bg-stone-50/50 px-5 py-3">
              <Button variant="secondary" size="sm" onClick={onCancel}>{tn.cancel}</Button>
              <Button variant="primary" size="sm" type="submit" disabled={submitted && !!(labelError || (showAdvanced && (idError || inboxError)))}>{tn.create}</Button>
            </div>
          </form>
        </div>
      </DialogContent>
    </Dialog>
  );
}
