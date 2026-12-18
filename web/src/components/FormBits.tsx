import type { ReactNode } from "react";
import { AlertCircle, CheckCircle2, ChevronDown, ChevronRight, Info } from "lucide-react";
import { Tooltip } from "./ui";

export function FieldLabel({ children, required, hint, tooltip, className = "" }: {
  children: ReactNode; required?: boolean; hint?: ReactNode; tooltip?: ReactNode; className?: string;
}) {
  return (
    <div className={`flex items-center justify-between gap-2 ${className}`}>
      <span className="inline-flex items-center gap-1 text-xs font-medium text-stone-700">
        <span>{children}{required && <span className="ml-0.5 text-rose-500">*</span>}</span>
        {tooltip && (
          <Tooltip content={tooltip}>
            <span tabIndex={0} role="note" className="inline-flex rounded text-stone-400 transition hover:text-stone-600 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-stone-900/15">
              <Info className="h-3 w-3" aria-hidden />
            </span>
          </Tooltip>
        )}
      </span>
      {hint && <span className="text-xs text-stone-400">{hint}</span>}
    </div>
  );
}

export function FieldError({ message, className = "" }: { message?: string | null; className?: string }) {
  return message ? <p className={`text-xs text-rose-600 ${className}`}>{message}</p> : null;
}

export function LabeledField({ label, required, hint, tooltip, help, error, children, className = "" }: {
  label: ReactNode; required?: boolean; hint?: ReactNode; tooltip?: ReactNode; help?: ReactNode; error?: string | null; children: ReactNode; className?: string;
}) {
  return (
    <div className={`space-y-1 ${className}`}>
      <FieldLabel required={required} hint={hint} tooltip={tooltip}>{label}</FieldLabel>
      {children}
      {help && <p className="text-xs leading-relaxed text-stone-400">{help}</p>}
      <FieldError message={error} />
    </div>
  );
}

export function CollapsibleSection({ title, summary, open, onToggle, right, children, className = "" }: {
  title: ReactNode; summary?: ReactNode; open: boolean; onToggle: () => void; right?: ReactNode; children: ReactNode; className?: string;
}) {
  const Icon = open ? ChevronDown : ChevronRight;
  return (
    <div className={`overflow-hidden rounded-xl border border-stone-200/90 bg-white ${className}`}>
      <div className="flex items-center justify-between px-4 py-2.5">
        <button type="button" onClick={onToggle} className="flex min-w-0 flex-1 items-center gap-1.5 text-left text-xs font-medium text-stone-600 transition hover:text-stone-900">
          <Icon className="h-3.5 w-3.5 shrink-0 text-stone-400" />
          <span className="truncate">{title}</span>
          {!open && summary && <span className="min-w-0 truncate font-normal text-stone-400">{summary}</span>}
        </button>
        {right && <div className="ml-2 shrink-0">{right}</div>}
      </div>
      {open && <div className="border-t border-stone-100">{children}</div>}
    </div>
  );
}

export function QuickPickChips<T extends string>({ items, selected, onPick, className = "" }: {
  items: Array<{ value: T; label: string; title?: string }>; selected?: T | string; onPick: (value: T) => void; className?: string;
}) {
  return (
    <div className={`flex flex-wrap gap-1.5 ${className}`}>
      {items.map((it) => (
        <Tooltip key={it.value} content={it.title}>
        <button
          type="button" onClick={() => onPick(it.value)}
          className={`rounded-md border px-2 py-0.5 text-xs font-medium leading-4 transition ${
            selected === it.value ? "border-brand-border bg-brand-tint text-brand-ink" : "border-border-default bg-white text-stone-600 hover:border-border-strong hover:text-stone-900"
          }`}
        >
          {it.label}
        </button>
        </Tooltip>
      ))}
    </div>
  );
}

export function TestResultBanner({ ok, message, detail, className = "" }: {
  ok: boolean; message: ReactNode; detail?: ReactNode; className?: string;
}) {
  const Icon = ok ? CheckCircle2 : AlertCircle;
  return (
    <div className={`flex items-start gap-2 rounded-lg border px-3 py-2 text-xs leading-relaxed ${ok ? "border-emerald-200 bg-emerald-50/80 text-emerald-800" : "border-rose-200 bg-rose-50/80 text-rose-700"} ${className}`}>
      <Icon className={`mt-0.5 h-3.5 w-3.5 shrink-0 ${ok ? "text-emerald-600" : "text-rose-600"}`} />
      <div className="min-w-0 flex-1 space-y-0.5">
        <div className="font-medium break-words">{message}</div>
        {detail && <div className="text-xs opacity-85 break-words">{detail}</div>}
      </div>
    </div>
  );
}

export function SelectableCard({ selected, disabled, onClick, children, className = "" }: {
  selected: boolean; disabled?: boolean; onClick: () => void; children: ReactNode; className?: string;
}) {
  return (
    <button
      type="button" disabled={disabled} onClick={onClick}
      className={`w-full rounded-xl border p-3 text-left transition disabled:cursor-not-allowed disabled:opacity-50 ${
        selected ? "border-brand bg-brand-tint/45 ring-1 ring-brand/15" : "border-border-default bg-white hover:border-border-strong hover:bg-subtle"
      } ${className}`}
    >
      {children}
    </button>
  );
}

export function StatusDot({ ok, warn, error, className = "" }: { ok?: boolean; warn?: boolean; error?: boolean; className?: string }) {
  const cls = error ? "bg-rose-500" : ok ? "bg-emerald-500" : warn ? "bg-amber-500" : "bg-stone-300";
  return <span className={`inline-block h-1.5 w-1.5 shrink-0 rounded-full ${cls} ${className}`} />;
}
