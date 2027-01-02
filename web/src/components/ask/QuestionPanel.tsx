import { useEffect, useId, useRef, useState } from "react";
import { Check, ChevronDown, ChevronLeft, ChevronRight, CircleHelp, FileText } from "lucide-react";
import { useT } from "../../i18n";
import { cn } from "../../utils/cn";
import { MarkdownBody } from "../MarkdownBody";
import { Button, Collapsible, Tooltip } from "../ui";
import { optionForDigit } from "./choice";
import { PLAN_ACTIONS, type QuestionDock } from "./useQuestionDock";

const EDITABLE = "input, textarea, select, [contenteditable=''], [contenteditable='true'], [role='textbox'], [role='slider'], [role='combobox']";

/** Keys 1–9 pick an option while no field has the focus and no other layer is open above the panel. */
function digitOf(e: KeyboardEvent, panel: HTMLElement | null): number | null {
  if (!panel || e.defaultPrevented || e.repeat || e.isComposing || e.metaKey || e.ctrlKey || e.altKey || e.shiftKey || !/^[1-9]$/.test(e.key)) return null;
  if (document.activeElement?.closest(EDITABLE)) return null;
  const layer = [...document.querySelectorAll("[role='dialog'], [role='alertdialog'], [role='menu'], [role='listbox']")].at(-1);
  return layer && !layer.contains(panel) ? null : Number(e.key);
}

interface OptionRow { id: string; mark: string; label: string; description?: string; }

function OptionButton({ row, multi, checked, disabled, loading, onPick }: {
  row: OptionRow; multi: boolean; checked: boolean; disabled: boolean; loading: boolean; onPick: () => void;
}) {
  return (
    <button
      type="button"
      {...(multi ? { role: "checkbox", "aria-checked": checked } : {})}
      disabled={disabled}
      aria-busy={loading || undefined}
      onClick={onPick}
      className={cn(
        "flex w-full items-start gap-2.5 rounded-lg border px-3 py-2 text-left transition-colors focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none disabled:cursor-default disabled:opacity-60",
        checked ? "border-brand-border bg-brand-tint/70" : "border-line bg-surface hover:bg-hover-2",
      )}
    >
      <span aria-hidden={multi || undefined} className={cn(
        "mt-px flex h-5 min-w-5 shrink-0 items-center justify-center rounded-md px-1 text-2xs font-semibold tabular-nums",
        checked ? "bg-brand text-on-brand" : "bg-inset text-ink-2",
      )}>
        {checked ? <Check className="h-3 w-3" aria-hidden="true" /> : row.mark}
      </span>
      <span className="min-w-0 flex-1">
        <span className="block break-words text-sm font-medium text-ink">{multi && checked ? `${row.mark}. ${row.label}` : row.label}</span>
        {row.description && <span className="mt-0.5 block text-xs leading-relaxed text-ink-3">{row.description}</span>}
      </span>
    </button>
  );
}

/** The question (or plan) that waits for the owner, docked on top of the message box; that box takes the owner's own words.
 *  In a flex column it gives way when the window is low, the text of the plan first, so that the message box stays in view. */
export function QuestionPanel({ dock, className }: { dock: QuestionDock; className?: string }) {
  const tt = useT().ask, t = tt.choice, tp = tt.plan;
  const panelRef = useRef<HTMLElement>(null);
  const bodyId = useId();
  const [planOpen, setPlanOpen] = useState(false);
  const { step, approval, collapsed } = dock;

  const onDigit = useRef<(digit: number) => boolean>(() => false);
  onDigit.current = (digit) => {
    if (!step || collapsed) return false;
    const id = step.kind === "choice" ? optionForDigit(step.spec, digit)?.id : PLAN_ACTIONS[digit - 1];
    if (!id || busy(id)) return false;
    dock.pick(id);
    return true;
  };
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const digit = digitOf(e, panelRef.current);
      if (digit !== null && onDigit.current(digit)) e.preventDefault();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);

  function busy(id: string): boolean {
    if (step?.kind === "choice") return dock.blocked && !step.spec.multi;
    return approval.busy !== null || (id === "approve" && !approval.plan?.plan_hash);
  }

  if (!step) return null;
  const isPlan = step.kind === "plan", multi = step.kind === "choice" && Boolean(step.spec.multi);
  const title = step.kind === "plan" ? tp.title(step.topic.title) : step.spec.question || t.fallbackQuestion;
  const rows: OptionRow[] = step.kind === "choice"
    ? step.spec.options.map((o) => ({ id: o.id, mark: o.id, label: o.label, description: o.description }))
    : PLAN_ACTIONS.map((id, i) => ({ id, mark: String(i + 1), label: tp[id], description: tp[`${id}Desc`] }));
  const planText = approval.plan?.plan?.trim();
  const problem = dock.hint ?? (isPlan ? (approval.changed ? tp.changed : approval.error) : null);
  const Icon = isPlan ? FileText : CircleHelp;
  const navBtn = "inline-flex size-6 items-center justify-center rounded-md text-ink-3 transition hover:bg-hover-2 hover:text-ink focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none disabled:opacity-40";

  return (
    <section ref={panelRef} aria-label={t.panelAria} className={cn("mb-2 flex min-h-0 flex-col overflow-hidden rounded-xl border border-line-strong bg-surface", className)}>
      <p role="status" className="sr-only">{title}</p>
      <div className="flex shrink-0 items-start gap-2 px-3.5 py-2.5">
        <Icon className="mt-0.5 h-4 w-4 shrink-0 text-accent-ink" aria-hidden="true" />
        <h3 className="min-w-0 flex-1 break-words text-sm font-semibold text-ink">{title}</h3>
        {dock.total > 1 && (
          <span className="flex shrink-0 items-center text-xs tabular-nums text-ink-3">
            <button type="button" aria-label={t.prev} disabled={dock.index <= 0} onClick={() => dock.move(-1)} className={navBtn}><ChevronLeft className="h-3.5 w-3.5" aria-hidden="true" /></button>
            {t.step(dock.index + 1, dock.total)}
            <button type="button" aria-label={t.next} disabled={dock.index >= dock.total - 1} onClick={() => dock.move(1)} className={navBtn}><ChevronRight className="h-3.5 w-3.5" aria-hidden="true" /></button>
          </span>
        )}
        <Tooltip content={collapsed ? t.expand : t.collapse}>
          <button type="button" aria-expanded={!collapsed} aria-controls={bodyId} aria-label={collapsed ? t.expand : t.collapse} onClick={() => dock.setCollapsed(!collapsed)} className={navBtn}>
            <ChevronDown className={cn("h-3.5 w-3.5 transition-transform", !collapsed && "rotate-180")} aria-hidden="true" />
          </button>
        </Tooltip>
      </div>
      <div id={bodyId} hidden={collapsed} className="-mt-0.5 flex min-h-0 flex-col space-y-2 overflow-y-auto px-3.5 pt-0.5 pb-3 *:shrink-0">
        {isPlan && (
          <div className={cn("flex flex-col rounded-lg border border-line bg-page", planOpen && "min-h-24 shrink!")}>
            <button
              type="button" aria-expanded={planOpen} disabled={!planText} onClick={() => setPlanOpen(!planOpen)}
              className="flex w-full shrink-0 items-center gap-2 rounded-lg px-3 py-1.5 text-left text-xs font-medium text-ink-2 transition hover:text-ink focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none disabled:text-ink-3"
            >
              <span className="min-w-0 flex-1">{approval.loading ? tp.loading : !planText ? tp.empty : planOpen ? tp.hide : tp.show}</span>
              {planText && <ChevronDown className={cn("h-3.5 w-3.5 transition-transform", planOpen && "rotate-180")} aria-hidden="true" />}
            </button>
            <Collapsible open={planOpen && Boolean(planText)} mountOnFirstOpen className="min-h-0" innerClassName="flex flex-col">
              <div tabIndex={0} role="region" aria-label={title} className="max-h-[40vh] min-h-0 overflow-y-auto border-t border-line px-3 py-2.5 focus-visible:outline-none">
                <MarkdownBody markdown={planText ?? ""} className="text-sm leading-relaxed text-ink" />
              </div>
            </Collapsible>
          </div>
        )}
        {isPlan && approval.plan?.design_warning && <p className="text-xs leading-relaxed text-amber-800">{tp.warning(approval.plan.design_warning)}</p>}
        <div role="group" aria-label={title} className={cn("space-y-1.5", multi && "max-h-[42vh] overflow-y-auto overscroll-contain p-0.5")}>
          {rows.map((row) => (
            <OptionButton
              key={row.id} row={row} multi={multi} checked={!isPlan && dock.picked.includes(row.id)} disabled={busy(row.id)}
              loading={isPlan && approval.busy === (row.id === "rethink" ? "revise" : row.id)} onPick={() => dock.pick(row.id)}
            />
          ))}
        </div>
        {problem && <p role="alert" className={cn("text-xs leading-relaxed", isPlan && approval.error && !dock.hint ? "text-red" : "text-amber-800")}>{problem}</p>}
        <div className="flex items-center justify-between gap-2">
          <span className="text-xs text-ink-3">{t.ownWords}</span>
          {multi && (
            <Button variant="primary" size="sm" disabled={!dock.picked.length || dock.blocked} onClick={dock.confirm}>
              {dock.more ? t.confirm(dock.picked.length) : t.start(dock.picked.length)}
            </Button>
          )}
        </div>
      </div>
    </section>
  );
}
