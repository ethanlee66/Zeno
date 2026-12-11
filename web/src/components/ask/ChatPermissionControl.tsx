import { useState } from "react";
import { Check, Settings2, Shield, ShieldAlert, ShieldCheck } from "lucide-react";
import { useT } from "../../i18n";
import type { ChatPermissionMode } from "../../types";
import { Badge, Popover, PopoverContent, PopoverTrigger, Tooltip } from "../ui";

export interface ChatPermissionControlProps {
  provider: string; mode: ChatPermissionMode; disabled?: boolean; saving?: boolean;
  onSelectMode: (next: ChatPermissionMode) => void; onOpenSettings: () => void; onOpen?: () => void;
}

const MODE_OPTIONS: Array<{ id: ChatPermissionMode; tone: "neutral" | "warn" }> = [{ id: "review", tone: "neutral" }, { id: "full_access", tone: "warn" }];

export function ChatPermissionControl({ provider, mode, disabled, saving, onSelectMode, onOpenSettings, onOpen }: ChatPermissionControlProps) {
  const [open, setOpen] = useState(false);
  const t = useT().ask.chatPermission, te = useT().ask.engine;
  const isFull = mode === "full_access", isClaude = provider === "claude";
  const triggerLabel = isFull ? te.permFull : isClaude ? te.permReview : te.permReadonly;
  const tooltipText = isFull ? t.tipFull : isClaude ? t.tipReview : t.tipReadonly;
  const TriggerIcon = isFull ? ShieldAlert : isClaude ? ShieldCheck : Shield;

  return (
    <Popover open={open} onOpenChange={(next) => { setOpen(next); if (next) onOpen?.(); }}>
      <Tooltip content={tooltipText} disabled={open}>
        <PopoverTrigger asChild>
          <button
            type="button" disabled={disabled || saving} aria-label={t.aria(triggerLabel)}
            className={`inline-flex h-[30px] shrink-0 items-center gap-1.5 rounded-[8px] px-2 text-xs transition disabled:cursor-default disabled:opacity-50 ${
              isFull ? "border border-amber-200/80 bg-amber-50 text-amber-800 hover:bg-amber-100/80" : open ? "bg-black/[0.055] text-[#18181b]" : "text-[#27272a] hover:bg-black/[0.055]"
            }`}
          >
            <TriggerIcon className={`h-3.5 w-3.5 shrink-0 ${isFull ? "text-amber-600" : "text-zinc-500"}`} />
            <span className="whitespace-nowrap font-normal tracking-[-0.01em]">{triggerLabel}</span>
          </button>
        </PopoverTrigger>
      </Tooltip>
      <PopoverContent align="end" side="top" sideOffset={8} className="w-[304px] max-w-[calc(100vw-24px)] space-y-2.5 p-3">
        <div className="space-y-0.5">
          <div className="text-sm font-semibold text-stone-900">{t.title}</div>
          <p className="text-xs leading-relaxed text-stone-500">{t.hint}</p>
        </div>
        <div className="space-y-2">
          {MODE_OPTIONS.map((opt) => {
            const selected = mode === opt.id, isFullOpt = opt.id === "full_access", copy = t.modes[opt.id];
            return (
              <button
                key={opt.id} type="button" disabled={saving} aria-pressed={selected}
                onClick={() => { setOpen(false); if (!selected) onSelectMode(opt.id); }}
                className={`block w-full rounded-lg border p-2.5 text-left transition disabled:cursor-default disabled:opacity-60 ${
                  selected ? (isFullOpt ? "border-amber-500/80 bg-amber-50/50 ring-1 ring-amber-500/60" : "border-stone-900 bg-stone-900/[0.03] ring-1 ring-stone-900") : "border-stone-200 hover:border-stone-300 hover:bg-stone-50/70"
                }`}
              >
                <div className="flex items-center justify-between gap-2 text-sm font-semibold text-stone-900">
                  <span className="flex items-center gap-1.5"><span>{copy.label}</span><Badge tone={opt.tone}>{copy.badge}</Badge></span>
                  {selected && <Check className={`h-3.5 w-3.5 shrink-0 ${isFullOpt ? "text-amber-700" : "text-stone-900"}`} />}
                </div>
                <p className="mt-1 text-xs leading-relaxed text-stone-500">{copy.description}</p>
              </button>
            );
          })}
        </div>
        <div className="flex items-center justify-between border-t border-stone-100 pt-2">
          <span className="text-xs text-stone-400">{t.independent}</span>
          <button type="button" onClick={() => { setOpen(false); onOpenSettings(); }} className="inline-flex items-center gap-1 text-xs font-medium text-stone-600 transition hover:text-stone-900">
            <Settings2 className="h-3 w-3" />{t.brainSettings}
          </button>
        </div>
      </PopoverContent>
    </Popover>
  );
}
