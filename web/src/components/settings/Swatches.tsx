import { Pipette } from "lucide-react";
import { useT, type Messages } from "../../i18n";
import { contrast } from "../../logo/themeColors";
import { cn } from "../../utils/cn";
import { ColorPalette, Popover, PopoverContent, PopoverTrigger, Tooltip } from "../ui";

type ColorName = keyof Messages["settings"]["general"]["logo"]["colors"];
/** What is chosen among things that are drawn: the same ring around a look, a material and a colour. */
export const PICKED = "outline-[1.5px] outline-offset-2 outline-stone-900";
const SWATCH = "flex size-6 items-center justify-center rounded-full border border-stone-900/15 transition-transform hover:scale-110";

/** A few colours at once, and the palette for any other. */
export function Swatches({ label, colors, value, onPreview, onPick }: {
  label: string; colors: Partial<Record<ColorName, string>>; value: string; onPreview: (color: string) => void; onPick: (color: string) => void;
}) {
  const t = useT().settings.general.logo;
  const offered = Object.entries(colors) as Array<[ColorName, string]>, own = !offered.some(([, color]) => color === value);
  return (
    <div className="flex gap-2">
      <div role="radiogroup" aria-label={label} className="flex gap-2">
        {offered.map(([name, color]) => (
          <Tooltip key={name} content={t.colors[name]}>
            <button
              type="button" role="radio" aria-checked={value === color} aria-label={t.colors[name]} onClick={() => onPick(color)}
              style={{ background: color }} className={cn(SWATCH, value === color && PICKED)}
            />
          </Tooltip>
        ))}
      </div>
      <Popover>
        <Tooltip content={own ? `${t.ownColor} · ${value}` : t.ownColor}>
          <PopoverTrigger asChild>
            <button
              type="button" aria-label={`${label}: ${t.ownColor}`} aria-pressed={own}
              style={own ? { background: value, color: contrast(value, "#ffffff") > 2.6 ? "#ffffff" : "#17171a" } : undefined}
              className={cn(SWATCH, own ? PICKED : "text-stone-500 hover:text-stone-900")}
            >
              <Pipette className="size-3" aria-hidden="true" />
            </button>
          </PopoverTrigger>
        </Tooltip>
        <PopoverContent align="start">
          <ColorPalette start={value} onPreview={onPreview} onPick={onPick} />
        </PopoverContent>
      </Popover>
    </div>
  );
}
