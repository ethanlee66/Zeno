import { useEffect, useState } from "react";
import { Check } from "lucide-react";
import { useT } from "../../i18n";
import { cn } from "../../utils/cn";
import { Input } from "./Input";
import { Popover, PopoverContent, PopoverTrigger } from "./Popover";
import { Tooltip } from "./Tooltip";

const HEX_RE = /^#[0-9a-fA-F]{6}$/;

export const COLOR_SWATCHES = [
  "#2563eb", "#4f46e5", "#7c3aed", "#9333ea", "#db2777", "#dc2626", "#ea580c",
  "#d97706", "#65a30d", "#059669", "#0d9488", "#0891b2", "#475569", "#78716c",
];

export interface ColorPickerProps {
  value: string; onChange: (hex: string) => void; used?: string[]; swatches?: string[];
  ariaLabel: string; invalid?: boolean; variant?: "soft" | "solid"; className?: string;
}

export function ColorPicker({ value, onChange, used = [], swatches = COLOR_SWATCHES, ariaLabel, invalid = false, variant = "soft", className }: ColorPickerProps) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const [hex, setHex] = useState(value);
  useEffect(() => setHex(value), [value]);

  const current = value.toLowerCase();
  const usedSet = new Set(used.map((c) => c.toLowerCase()));
  const hexValid = HEX_RE.test(hex);
  const safeColor = HEX_RE.test(value) ? value : "#a8a29e";

  const commitHex = (raw: string) => {
    const next = raw.startsWith("#") ? raw : `#${raw}`;
    setHex(next);
    if (HEX_RE.test(next)) onChange(next.toLowerCase());
  };

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <Tooltip content={ariaLabel} disabled={open}>
      <PopoverTrigger asChild>
        <button
          type="button" aria-label={ariaLabel}
          className={cn(
            "h-7 w-7 shrink-0 rounded-lg transition hover:scale-105 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-stone-400",
            variant === "soft" ? "inline-flex items-center justify-center" : "shadow-[inset_0_0_0_1px_rgba(0,0,0,0.12)]",
            invalid && "outline-2 outline-rose-400",
            className,
          )}
          style={variant === "soft"
            ? { backgroundColor: `color-mix(in srgb, ${safeColor} 12%, white)`, boxShadow: `inset 0 0 0 1px color-mix(in srgb, ${safeColor} 26%, transparent)` }
            : { backgroundColor: safeColor }}
        >
          {variant === "soft" && <span className="h-3 w-3 rounded-full shadow-[inset_0_0_0_1px_rgba(0,0,0,0.12)]" style={{ backgroundColor: safeColor }} />}
        </button>
      </PopoverTrigger>
      </Tooltip>
      <PopoverContent align="start" className="w-[212px]">
        <div className="grid grid-cols-7 gap-1.5" role="listbox" aria-label={t.common.color.presets}>
          {swatches.map((c) => {
            const selected = c.toLowerCase() === current, taken = usedSet.has(c.toLowerCase());
            return (
              <Tooltip key={c} content={taken && !selected ? t.common.color.takenByOther(c) : c}>
              <button
                type="button" role="option" aria-selected={selected} aria-label={taken && !selected ? t.common.color.takenByOther(c) : c}
                onClick={() => { onChange(c); setOpen(false); }}
                className="relative flex h-6 w-6 items-center justify-center rounded-md shadow-[inset_0_0_0_1px_rgba(0,0,0,0.12)] transition hover:scale-110"
                style={{ backgroundColor: c }}
              >
                {selected && <Check className="h-3.5 w-3.5 text-white" strokeWidth={3} />}
                {!selected && taken && <span className="absolute -right-0.5 -bottom-0.5 h-2 w-2 rounded-full border border-white bg-stone-400" />}
              </button>
              </Tooltip>
            );
          })}
        </div>
        <div className="mt-3 flex items-center gap-2 border-t border-stone-100 pt-3">
          <span className="h-6 w-6 shrink-0 rounded-md shadow-[inset_0_0_0_1px_rgba(0,0,0,0.12)]" style={{ backgroundColor: hexValid ? hex : "transparent" }} />
          <Input size="sm" value={hex} maxLength={7} spellCheck={false} aria-label={t.common.color.customHex} error={!hexValid} onChange={(e) => commitHex(e.target.value.trim())} className="h-7 font-mono text-xs" />
        </div>
      </PopoverContent>
    </Popover>
  );
}
