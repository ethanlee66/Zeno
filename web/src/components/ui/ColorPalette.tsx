import { useState, type KeyboardEvent, type PointerEvent } from "react";
import { useT } from "../../i18n";
import { hexToRgb, hsvToRgb, readHex, rgbToHex, rgbToHsv, type Hsv, type Rgb } from "../../utils/color";
import { Input } from "./Input";

export interface ColorPaletteProps {
  /** `#rrggbb`, read once: the palette then follows the hand. */
  start: string;
  /** While a finger is still down. */
  onPreview: (hex: string) => void;
  onPick: (hex: string) => void;
}

type Field = "hex" | 0 | 1 | 2;
const CHANNELS = [0, 1, 2] as const;
const HUES = "linear-gradient(90deg, #f00, #ff0, #0f0, #0ff, #00f, #f0f, #f00)";
const KNOB = "pointer-events-none absolute size-4 -translate-x-1/2 -translate-y-1/2 rounded-full border-2 border-white shadow-md";
const within = (v: number, max: number) => Math.min(max, Math.max(0, v));

/** Any colour: a field for saturation and brightness, a strip for the hue, and the numbers. */
export function ColorPalette({ start, onPreview, onPick }: ColorPaletteProps) {
  const t = useT().common.color;
  const [hsv, setHsv] = useState<Hsv>(() => rgbToHsv(hexToRgb(start)));
  const [typed, setTyped] = useState<{ field: Field; text: string } | null>(null);
  const [hue, saturation, brightness] = hsv;
  const rgb = hsvToRgb(hsv).map(Math.round) as Rgb, hex = rgbToHex(rgb);

  const show = (next: Hsv, tell: (hex: string) => void) => { setHsv(next); tell(rgbToHex(hsvToRgb(next))); };
  /** Turns a pointer or the arrow keys on one of the two areas into a colour. */
  const area = (at: (x: number, y: number) => Hsv, moved: (dx: number, dy: number) => Hsv) => {
    const place = (e: PointerEvent<HTMLElement>): Hsv => {
      const box = e.currentTarget.getBoundingClientRect();
      return at(within((e.clientX - box.left) / box.width, 1), within((e.clientY - box.top) / box.height, 1));
    };
    return {
      role: "slider", tabIndex: 0,
      onPointerDown: (e: PointerEvent<HTMLElement>) => {
        if (e.button) return;
        e.currentTarget.setPointerCapture(e.pointerId);
        show(place(e), onPreview);
      },
      onPointerMove: (e: PointerEvent<HTMLElement>) => { if (e.currentTarget.hasPointerCapture(e.pointerId)) show(place(e), onPreview); },
      onPointerUp: (e: PointerEvent<HTMLElement>) => { if (e.currentTarget.hasPointerCapture(e.pointerId)) show(place(e), onPick); },
      onPointerCancel: () => onPick(hex),
      onKeyDown: (e: KeyboardEvent<HTMLElement>) => {
        const way = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, 1], ArrowDown: [0, -1] }[e.key];
        if (!way) return;
        e.preventDefault();
        const step = e.shiftKey ? 10 : 1;
        show(moved(way[0]! * step, way[1]! * step), onPick);
      },
    };
  };
  const field = area(
    (x, y) => [hue, x, 1 - y],
    (dx, dy) => [hue, within(saturation + dx / 100, 1), within(brightness + dy / 100, 1)],
  );
  const strip = area(
    (x) => [x * 359.9, saturation, brightness],
    (dx, dy) => [within(hue + (dx + dy) * 2, 359.9), saturation, brightness],
  );

  const type = (at: Field, text: string) => {
    setTyped({ field: at, text });
    let next: string | null = null;
    if (at === "hex") next = readHex(text);
    else if (/^\d{1,3}$/.test(text) && Number(text) <= 255) next = rgbToHex(rgb.map((v, i) => (i === at ? Number(text) : v)) as Rgb);
    if (next) show(rgbToHsv(hexToRgb(next)), onPick);
  };
  const shown = (at: Field) => {
    if (typed?.field === at) return typed.text;
    return at === "hex" ? hex : String(rgb[at]);
  };

  return (
    <div className="w-56 space-y-3">
      <div
        {...field} aria-label={t.shade} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(saturation * 100)} aria-valuetext={hex}
        className="relative h-32 cursor-crosshair touch-none rounded-lg focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand"
        style={{ background: `linear-gradient(to top, #000, transparent), linear-gradient(to right, #fff, hsl(${hue} 100% 50%))` }}
      >
        <span className={KNOB} style={{ left: `${saturation * 100}%`, top: `${(1 - brightness) * 100}%`, background: hex }} />
      </div>
      <div
        {...strip} aria-label={t.hue} aria-valuemin={0} aria-valuemax={360} aria-valuenow={Math.round(hue)}
        className="relative h-3 cursor-pointer touch-none rounded-full focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand"
        style={{ background: HUES }}
      >
        <span className={`${KNOB} top-1/2`} style={{ left: `${hue / 3.6}%`, background: `hsl(${hue} 100% 50%)` }} />
      </div>
      <div className="flex gap-1.5" onBlur={() => setTyped(null)}>
        <label className="w-20 space-y-1 text-center text-xs text-stone-500">
          <Input size="sm" value={shown("hex")} maxLength={7} spellCheck={false} aria-label={t.customHex} onChange={(e) => type("hex", e.target.value)} className="h-7 px-1.5 text-center font-mono text-xs" />
          <span aria-hidden="true">HEX</span>
        </label>
        {CHANNELS.map((i) => (
          <label key={i} className="min-w-0 flex-1 space-y-1 text-center text-xs text-stone-500">
            <Input size="sm" inputMode="numeric" value={shown(i)} maxLength={3} aria-label={t.channels[i]} onChange={(e) => type(i, e.target.value)} className="h-7 px-0.5 text-center font-mono text-xs" />
            <span aria-hidden="true">{"RGB"[i]}</span>
          </label>
        ))}
      </div>
    </div>
  );
}
