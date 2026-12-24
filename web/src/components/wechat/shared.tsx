import { useState } from "react";
import { ArrowUpRight, X } from "lucide-react";
import { buildRegistry, DOM_CLS, domStyle, type DomainRegistry } from "../../domains";
import { tr, useT } from "../../i18n";
import type { DomainConfig, DomainId, DomainInfo } from "../../types";
import { formatShortTime } from "../../utils/common";
import { isRegexPattern, patternError } from "../../utils/rules";
import { Tooltip, type useConfirm } from "../ui";
import { patternKey } from "./routing";

export type ConfirmFn = ReturnType<typeof useConfirm>["confirm"];
export interface WechatFieldError { code: string; message: string; field?: string; }

export const registryOf = (domains: DomainConfig[]): DomainRegistry => buildRegistry({
  domains: domains.map((d) => ({ ...d, collectors: [] }) as unknown as DomainInfo),
  default: domains.find((d) => d.is_default)?.id ?? domains[0]?.id ?? "",
  collector_labels: {},
});
export const formatLast = formatShortTime;
export const chatTypeLabel = (t: string) => (t === "group" ? tr().wechat.chatType.group : t === "p2p" ? tr().wechat.chatType.p2p : t || "—");

export function PatternChip({ value, onRemove, onClick, tooltip, small }: {
  value: string; onRemove?: () => void; onClick?: () => void; tooltip?: string; small?: boolean;
}) {
  const t = useT();
  const re = isRegexPattern(value), invalid = re && patternError(value) !== null;
  const cls = invalid
    ? "bg-rose-50 text-rose-700 shadow-[inset_0_0_0_1px_var(--color-rose-300)]"
    : re
      ? "bg-violet-50 font-mono text-violet-700 shadow-[inset_0_0_0_1px_var(--color-violet-200)]"
      : "bg-white text-stone-700 shadow-[inset_0_0_0_1px_var(--color-stone-200)]";
  const body = (
    <>
      {re && <span className="font-semibold text-violet-400">re</span>}
      <span className="truncate">{re ? value.trim().slice(3) : value}</span>
      {onClick && <ArrowUpRight className="h-3 w-3 shrink-0 opacity-60" />}
      {onRemove && <button type="button" onClick={onRemove} aria-label={t.wechat.removeAria(value)} className="shrink-0 text-stone-400 transition hover:text-rose-600"><X className="h-3 w-3" /></button>}
    </>
  );
  const sharedCls = `inline-flex max-w-full items-center gap-1 rounded-md px-1.5 py-0.5 ${small ? "text-2xs" : "text-xs"} ${cls}`;
  return (
    <Tooltip content={tooltip ?? (re ? t.wechat.regexTip : t.wechat.substringTip)}>
      {onClick ? (
        <button type="button" onClick={onClick} className={`${sharedCls} cursor-pointer transition hover:brightness-95 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-stone-900/20`}>
          {body}
        </button>
      ) : (
        <span className={sharedCls}>{body}</span>
      )}
    </Tooltip>
  );
}

export function PatternAdder({ existing, placeholder, onAdd, className = "", ariaLabel }: {
  existing: string[]; placeholder: string; onAdd: (v: string) => void; className?: string; ariaLabel?: string;
}) {
  const t = useT();
  const [val, setVal] = useState(""), [err, setErr] = useState("");
  function submit() {
    const v = val.trim();
    if (!v) return;
    const e = patternError(v);
    if (e) { setErr(e); return; }
    if (existing.some((x) => patternKey(x) === patternKey(v))) { setErr(t.wechat.exists); return; }
    onAdd(v); setVal(""); setErr("");
  }
  return (
    <span className={`inline-flex flex-col ${className}`}>
      <input
        value={val} aria-label={ariaLabel ?? placeholder} placeholder={placeholder}
        onChange={(e) => { setVal(e.target.value); setErr(""); }}
        onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); submit(); } else if (e.key === "Escape") { setVal(""); setErr(""); } }}
        onBlur={() => val.trim() && submit()}
        className={`w-28 rounded-md border border-dashed bg-transparent px-2 py-0.5 text-xs transition focus:w-44 focus:border-solid focus:bg-white focus:outline-none ${err ? "border-rose-300" : "border-stone-300 focus:border-stone-500"}`}
      />
      {err && <span className="mt-0.5 text-xs text-rose-600">{err}</span>}
    </span>
  );
}

export function DomainChip({ registry, domain, dashed }: { registry: DomainRegistry; domain: DomainId | null; dashed?: boolean }) {
  const m = domain ? registry.byId[domain] : undefined;
  return (
    <span className={`inline-flex items-center gap-1 rounded-md px-2 py-0.5 text-xs font-medium leading-4 ${m ? DOM_CLS.chip : "bg-stone-100 text-stone-500"} ${dashed ? "outline-1 outline-offset-1 outline-amber-400 outline-dashed" : ""}`} style={m ? domStyle(m.color) : undefined}>
      {m && <span className={`h-1.5 w-1.5 rounded-full ${DOM_CLS.dot}`} />}{m ? m.short_label || m.label : domain || "—"}
    </span>
  );
}
