import { useId, type ReactNode } from "react";
import { Info, TriangleAlert } from "lucide-react";
import { FieldError } from "../FormBits";
import { Input, Tooltip } from "../ui";

// Small form pieces shared by the Sources settings page and its dialogs.

export const CARD = "overflow-hidden rounded-xl border border-stone-200/90 bg-white";

export function scrollParent(el: HTMLElement): HTMLElement | null {
  for (let p = el.parentElement; p; p = p.parentElement) {
    const oy = getComputedStyle(p).overflowY;
    if ((oy === "auto" || oy === "scroll") && p.scrollHeight > p.clientHeight) return p;
  }
  return null;
}

export function revealInScroller(el: HTMLElement | null) {
  const scroller = el && scrollParent(el);
  if (!el || !scroller) return;
  const er = el.getBoundingClientRect(), sr = scroller.getBoundingClientRect();
  const top = sr.top + 12 + (scroller.querySelector<HTMLElement>("[data-settings-tabs]")?.offsetHeight ?? 0);
  if (er.top < top) scroller.scrollBy({ top: er.top - top, behavior: "smooth" });
  else if (er.bottom > sr.bottom - 140) scroller.scrollBy({ top: Math.min(er.top - top, er.bottom - sr.bottom + 140), behavior: "smooth" });
}

export const ErrorAlert = ({ children, right, className = "" }: { children: ReactNode; right?: ReactNode; className?: string }) => (
  <div role="alert" className={`flex flex-wrap items-center gap-2 rounded-lg bg-rose-50 px-3 py-1.5 text-xs text-rose-700 ring-1 ring-rose-200 ${className}`}>
    <TriangleAlert className="h-3.5 w-3.5 shrink-0" /><span className="min-w-0 flex-1">{children}</span>{right}
  </div>
);
export function LabelRow({ htmlFor, label, required, tooltip }: { htmlFor?: string; label: string; required?: boolean; tooltip?: string }) {
  return (
    <div className="mb-1 flex items-center gap-1 text-xs font-medium text-stone-600">
      <label htmlFor={htmlFor}>{label}{required && <span className="ml-0.5 text-rose-500" aria-hidden>*</span>}</label>
      {tooltip && <Tooltip content={tooltip}><span tabIndex={0} role="note" aria-label={tooltip} className="inline-flex rounded focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-stone-900/15"><Info className="h-3 w-3 text-stone-400" aria-hidden /></span></Tooltip>}
    </div>
  );
}

export function TextField({ label, value, onChange, error, errorText, placeholder, readOnly, tooltip, required, mono, autoFocus }: {
  label: string; value: string; onChange?: (v: string) => void; error?: boolean; errorText?: string | null;
  placeholder?: string; readOnly?: boolean; tooltip?: string; required?: boolean; mono?: boolean; autoFocus?: boolean;
}) {
  const id = useId();
  return (
    <div className="min-w-0">
      <LabelRow htmlFor={id} label={label} required={required} tooltip={tooltip} />
      <Input id={id} size="sm" autoFocus={autoFocus} value={value} readOnly={readOnly} error={error} placeholder={placeholder} onChange={(e) => onChange?.(e.target.value)} aria-invalid={error || undefined} className={`${mono ? "font-mono" : ""} ${readOnly ? "bg-stone-50 text-stone-500 focus:ring-0" : ""}`} />
      <FieldError message={errorText} className="mt-1" />
    </div>
  );
}
