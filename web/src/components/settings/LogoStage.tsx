import { Pencil } from "lucide-react";
import { useRef, useState, type PointerEvent } from "react";
import { useT } from "../../i18n";
import { botSize, centred, lineFromHand, placeBot, roomAt, type LogoSign } from "../../logo/logoLine";
import type { LogoStyle } from "../../logo/logoStyle";
import { cn } from "../../utils/cn";
import { ZenoLogo, type ZenoLogoHandle } from "../ZenoLogo";

const STAGE = 240;
export type Shown = "own" | "busy" | LogoSign;
const SHOWN: readonly Shown[] = ["own", "busy", "waiting", "done", "failed", "asleep"];

type Gesture =
  | { kind: "draw"; raw: Array<{ x: number; y: number; press: number }>; length: number; at: number }
  | { kind: "bot"; from: { x: number; y: number }; moved: boolean };

/** Where a pointer is in the logo's 100 × 100 square. */
function placeOf(e: PointerEvent<HTMLElement>) {
  const box = e.currentTarget.getBoundingClientRect(), inside = (v: number) => Math.min(95, Math.max(5, v));
  return { x: inside(((e.clientX - box.left) / box.width) * 100), y: inside(((e.clientY - box.top) / box.height) * 100) };
}

/** The drawing board: shows Zeno, takes a new line and lets its body be dragged. Below it what it looks like at other times. */
export function LogoStage({ look, onChange, shown, onShown }: {
  look: LogoStyle; onChange: (next: LogoStyle) => void; shown: Shown; onShown: (next: Shown) => void;
}) {
  const t = useT().settings.general.logo;
  const logo = useRef<ZenoLogoHandle>(null);
  const gesture = useRef<Gesture | null>(null);
  const [moved, setMoved] = useState<LogoStyle | null>(null);
  const [hovered, setHovered] = useState(false);

  const onDown = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    const p = placeOf(e), { bot } = look;
    const onBot = shown === "own" && Math.hypot(p.x - bot.x, p.y - bot.y) < bot.r;
    gesture.current = onBot ? { kind: "bot", from: p, moved: false } : { kind: "draw", raw: [{ ...p, press: 1 }], length: 0, at: e.timeStamp };
    onShown("own");
  };
  const onMove = (e: PointerEvent<HTMLDivElement>) => {
    const g = gesture.current;
    if (!g) return;
    const p = placeOf(e);
    if (g.kind === "bot") {
      if (!g.moved && Math.hypot(p.x - g.from.x, p.y - g.from.y) < 2) return;
      g.moved = true;
      const edge = (v: number) => Math.min(80, Math.max(20, v));
      const x = edge(look.bot.x + p.x - g.from.x), y = edge(look.bot.y + p.y - g.from.y);
      setMoved({ ...look, bot: { x, y, r: botSize(roomAt(look.line, x, y)) } });
      return;
    }
    const last = g.raw[g.raw.length - 1]!, way = Math.hypot(p.x - last.x, p.y - last.y);
    if (way < 0.8) return;
    // Slow strokes are thick, quick ones thin.
    const press = last.press + (Math.min(1.4, Math.max(0.55, 1.4 - (way / Math.max(1, e.timeStamp - g.at)) * 3)) - last.press) * 0.18;
    g.raw.push({ ...p, press });
    g.length += way;
    g.at = e.timeStamp;
    if (g.length > 5) logo.current?.draw({ line: lineFromHand(g.raw), tip: [p.x, p.y] });
  };
  const onUp = () => {
    const g = gesture.current;
    gesture.current = null;
    logo.current?.draw(null);
    if (g?.kind === "bot") {
      if (g.moved && moved) onChange(moved);
      else logo.current?.poke();
      setMoved(null);
    } else if (g && g.length > 16) {
      const line = centred(lineFromHand(g.raw));
      onChange({ ...look, line, bot: placeBot(line) });
    } else logo.current?.poke();
  };

  return (
    <div className="flex shrink-0 flex-col items-center gap-2">
      <div
        role="img" aria-label={t.stage} onPointerDown={onDown} onPointerMove={onMove} onPointerUp={onUp} onPointerCancel={onUp}
        onPointerEnter={() => setHovered(true)} onPointerLeave={() => setHovered(false)}
        className="cursor-crosshair touch-none"
      >
        <ZenoLogo
          ref={logo} size={STAGE} look={moved ?? look} busy={shown === "busy"} signFirst expressive hovered={hovered && shown === "own"}
          sign={shown === "own" || shown === "busy" ? null : shown}
        />
      </div>
      <p className="inline-flex items-center gap-1.5 text-xs text-stone-500"><Pencil className="h-3 w-3" aria-hidden="true" />{t.drawHint}</p>
      <div role="radiogroup" aria-label={t.signsLabel} className="flex flex-wrap justify-center gap-0.5" style={{ maxWidth: STAGE }}>
        {SHOWN.map((value) => (
          <button
            key={value} type="button" role="radio" aria-checked={shown === value} onClick={() => onShown(value)}
            className={cn("rounded-md px-1.5 py-1 text-xs transition-colors", shown === value ? "bg-pill font-medium text-stone-900" : "text-stone-500 hover:text-stone-900")}
          >
            {t.signs[value]}
          </button>
        ))}
      </div>
    </div>
  );
}
