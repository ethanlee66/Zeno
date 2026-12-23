import { Fragment, type MouseEvent, type ReactNode } from "react";
import { Archive, Check, ChevronRight, Copy, Pencil, RotateCcw, Undo2, X } from "lucide-react";
import { useT } from "../../i18n";
import { FACT_KINDS, type FactKind, type HabitState, type LearnedHabit, type MemoryFact } from "../../memoryTypes";
import { renderInlineRich } from "../../utils/richText";
import { Badge, Button, Checkbox, Select, Textarea, Tooltip } from "../ui";
import { ExpiryDatePicker } from "./ExpiryDatePicker";
import { parsePipeRecord, rowText, shortKind } from "./memoryGroups";

export interface Draft { text: string; kind: FactKind; until: string; }
/** Checkbox of a row in split mode. */
export interface RowPick { checked: boolean; disabled: boolean; onChange: (on: boolean) => void; }

const THIS_YEAR = String(new Date().getFullYear());
const shortDate = (d: string) => (d.startsWith(`${THIS_YEAR}-`) ? d.slice(5) : d);

const FLAG_CLS = "text-xs leading-5.5";

interface RowShellProps {
  label: string; flags: ReactNode[]; open: boolean; onToggle: () => void;
  muted?: boolean; highlight?: boolean;
  /** Split mode: every row reserves the checkbox column, only those with `pick` fill it. */
  splitMode: boolean; pick?: RowPick;
  details: ReactNode;
  /** Entity-page toggle (stays visible while collapsed) and the opened page. */
  pageToggle?: ReactNode; pageBody?: ReactNode;
  children: ReactNode;
}

function RowShell({ label, flags, open, onToggle, muted, highlight, splitMode, pick, details, pageToggle, pageBody, children }: RowShellProps) {
  const tp = useT().memory.panel;
  // The text holds links and buttons of its own, so the row is a plain container; the chevron serves the keyboard.
  function onRowClick(e: MouseEvent<HTMLDivElement>) {
    if ((e.target as Element).closest("a, button, input")) return;
    if (window.getSelection()?.toString()) return;
    onToggle();
  }
  const shownFlags = flags.filter(Boolean);
  return (
    <div className={`${highlight ? "bg-amber-50/70" : ""} ${muted ? "opacity-70" : ""}`}>
      <div className="group flex cursor-pointer items-start gap-2.5 px-3.5 py-2 transition-colors hover:bg-stone-100/50" onClick={onRowClick}>
        {splitMode && (
          <span className="w-4 shrink-0">
            {pick && <Checkbox className="mt-[3px]" checked={pick.checked} disabled={pick.disabled} aria-label={tp.pickToSplit} onCheckedChange={pick.onChange} />}
          </span>
        )}
        <span className="w-14 shrink-0 text-xs leading-5.5 text-stone-400">{label}</span>
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-start gap-x-3 sm:flex-nowrap">
            <div className="min-w-0 basis-full break-words text-sm leading-5.5 text-stone-800 sm:flex-1 sm:basis-0">{children}</div>
            {shownFlags.length > 0 && (
              <div className="ml-auto flex shrink-0 items-center gap-2">{shownFlags.map((f, i) => <Fragment key={i}>{f}</Fragment>)}</div>
            )}
          </div>
          {open && <div className="mt-1.5 space-y-1.5">{details}</div>}
          {pageToggle && <div className="mt-1">{pageToggle}</div>}
        </div>
        <Button
          variant="ghost" size="icon-xs" className="-my-[3px] -mr-1.5 text-stone-400"
          aria-expanded={open} aria-label={open ? tp.collapseRow : tp.expandRow} onClick={onToggle}
        >
          <ChevronRight className={`h-3.5 w-3.5 transition-transform ${open ? "rotate-90" : ""}`} />
        </Button>
      </div>
      {pageBody && <div className={`px-3.5 pb-2.5 ${splitMode ? "sm:pl-26.5" : "sm:pl-20"}`}>{pageBody}</div>}
    </div>
  );
}

/** Muted facts about a row on the left, its actions on the right. */
function DetailLine({ items, children }: { items: ReactNode[]; children?: ReactNode }) {
  const shown = items.filter(Boolean);
  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
      <p className="min-w-0 text-xs text-stone-500">
        {shown.map((x, i) => <Fragment key={i}>{i > 0 && " · "}{x}</Fragment>)}
      </p>
      {children && <div className="ml-auto flex items-center gap-1">{children}</div>}
    </div>
  );
}

function EditForm({ draft, saving, onChange, onSave, onCancel }: {
  draft: Draft; saving: boolean; onChange: (d: Draft) => void; onSave: () => void; onCancel: () => void;
}) {
  const t = useT();
  const { panel: tp, labels } = t.memory;
  return (
    <div className="space-y-2 px-3.5 py-2.5">
      <Textarea
        rows={2}
        value={draft.text}
        onChange={(e) => onChange({ ...draft, text: e.target.value })}
        onKeyDown={(e) => {
          if ((e.metaKey || e.ctrlKey) && e.key === "Enter" && draft.text.trim()) { e.preventDefault(); onSave(); }
          if (e.key === "Escape") onCancel();
        }}
      />
      <div className="flex flex-wrap items-center gap-2">
        <Select size="sm" triggerClassName="w-22" value={draft.kind} onValueChange={(v) => onChange({ ...draft, kind: v as FactKind })} options={FACT_KINDS.map((k) => ({ value: k, label: labels.factKind[k] }))} />
        <ExpiryDatePicker value={draft.until} label={tp.until} clearLabel={tp.clearUntil} onChange={(until) => onChange({ ...draft, until })} />
        <div className="ml-auto flex items-center gap-1.5">
          <Button variant="ghost" size="sm" onClick={onCancel}><X className="h-3.5 w-3.5" />{t.common.cancel}</Button>
          <Button variant="primary" size="sm" loading={saving} disabled={!draft.text.trim()} onClick={onSave}><Check className="h-3.5 w-3.5" />{t.common.save}</Button>
        </div>
      </div>
    </div>
  );
}

function FactText({ text }: { text: string }) {
  const pipe = parsePipeRecord(text);
  if (!pipe) return <>{renderInlineRich(text)}</>;
  return (
    <>
      <span className="mr-2 font-mono text-xs tabular-nums text-stone-400">{pipe.date}</span>
      {pipe.actor && !/^system$/i.test(pipe.actor) && (
        <span className="mr-2 rounded-md bg-stone-100 px-2 py-0.5 text-xs font-medium leading-4 text-stone-500">{pipe.actor}</span>
      )}
      {renderInlineRich(pipe.main)}
      {pipe.detail && <span className="block text-xs leading-relaxed text-stone-500">{renderInlineRich(pipe.detail)}</span>}
    </>
  );
}

export interface FactRowProps extends Pick<RowShellProps, "open" | "onToggle" | "splitMode" | "pick" | "pageToggle" | "pageBody"> {
  fact: MemoryFact; saving: boolean; disabled: boolean;
  /** The inline edit form replaces the row while set. */
  draft: Draft | null; onDraft: (d: Draft | null) => void; onSave: () => void;
  onArchiveOrRestore: () => void; onCopyId: (id: string) => void;
}

/** One memory line: kind, text and the flags that need attention; everything else shows when expanded. */
export function FactRow({ fact: f, saving, disabled, draft, onDraft, onSave, onArchiveOrRestore, onCopyId, ...shell }: FactRowProps) {
  const t = useT();
  const { panel: tp, labels } = t.memory;
  if (draft) return <EditForm draft={draft} saving={saving} onChange={onDraft} onSave={onSave} onCancel={() => onDraft(null)} />;

  const ruling = f.conflict && !f.archived;
  const id = f.id;
  return (
    <RowShell
      {...shell}
      label={shortKind(labels.shortKind, f)} muted={f.archived} highlight={ruling}
      flags={[
        f.expired && !f.archived && <Badge tone="danger">{tp.expired}</Badge>,
        f.by === "inbound" && <span className={`${FLAG_CLS} text-amber-700`}>{tp.fromOthers}</span>,
        f.until && !f.expired && <span className={`${FLAG_CLS} tabular-nums text-stone-400`}>{tp.untilShort(shortDate(f.until))}</span>,
      ]}
      details={(
        <>
          <DetailLine
            items={[
              f.by && tp.metaBy(labels.factOrigin[f.by]),
              f.seen && tp.metaSeen(f.seen),
              f.until && tp.metaUntil(f.until),
              f.src.length > 0 && (
                <Tooltip content={f.src.join("\n")}>
                  <span className="cursor-default underline decoration-dotted underline-offset-2">{tp.evidence(f.src.length)}</span>
                </Tooltip>
              ),
              f.page && f.archived && tp.fromPage(f.page),
            ]}
          >
            {id && (
              <Tooltip content={tp.copyId}>
                <Button variant="ghost" size="icon-xs" className="text-stone-400" aria-label={tp.copyId} onClick={() => onCopyId(id)}><Copy className="h-3.5 w-3.5" /></Button>
              </Tooltip>
            )}
            {f.editable && !f.archived && (
              <Button variant="ghost" size="xs" disabled={disabled} onClick={() => onDraft({ text: f.text, kind: f.kind ?? "fact", until: f.until ?? "" })}>
                <Pencil className="h-3.5 w-3.5" />{t.common.edit}
              </Button>
            )}
            {f.editable && (
              <Button variant="ghost" size="xs" loading={saving} disabled={disabled} onClick={onArchiveOrRestore}>
                {!saving && (f.archived ? <RotateCcw className="h-3.5 w-3.5" /> : <Archive className="h-3.5 w-3.5" />)}{f.archived ? tp.restore : tp.archive}
              </Button>
            )}
          </DetailLine>
          {!f.editable && <p className="text-xs text-stone-500">{tp.rowReadOnlyTip}</p>}
        </>
      )}
    >
      <FactText text={rowText(f)} />
    </RowShell>
  );
}

/** One learned habit; expanded it shows the owner's own words behind it and undo / restore. */
export function HabitRow({ habit: h, saving, disabled, onEdit, ...shell }: Pick<RowShellProps, "open" | "onToggle" | "splitMode"> & {
  habit: LearnedHabit; saving: boolean; disabled: boolean; onEdit: (action: "undo" | "restore") => void;
}) {
  const { habits: th, labels } = useT().memory;
  const active = h.state === "active";
  return (
    <RowShell
      {...shell}
      label={labels.shortKind.habit} muted={!active}
      flags={[!active && <span className={`${FLAG_CLS} text-stone-500`}>{th.state[h.state as Exclude<HabitState, "active">]}</span>]}
      details={(
        <>
          <DetailLine items={[active && th.since(h.since.slice(0, 10)), h.rewrites > 0 && th.reworded, h.evidence.length > 0 && th.evidence(h.evidence.length)]}>
            {active && (
              <Button variant="ghost" size="xs" loading={saving} disabled={disabled} onClick={() => onEdit("undo")}>{!saving && <Undo2 className="h-3.5 w-3.5" />}{th.undo}</Button>
            )}
            {h.state === "undone" && (
              <Button variant="ghost" size="xs" loading={saving} disabled={disabled} onClick={() => onEdit("restore")}>{!saving && <RotateCcw className="h-3.5 w-3.5" />}{th.restore}</Button>
            )}
          </DetailLine>
          {h.evidence.length > 0 && (
            <ul className="space-y-1 border-l-2 border-stone-200 pl-2.5 text-xs text-stone-600">
              {h.evidence.map((e) => <li key={e.src_id}>{e.excerpt}</li>)}
            </ul>
          )}
        </>
      )}
    >
      {h.text}
    </RowShell>
  );
}
