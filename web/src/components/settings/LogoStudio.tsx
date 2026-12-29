import { Check, Pencil } from "lucide-react";
import { useRef, useState, type PointerEvent } from "react";
import { useT, type Messages } from "../../i18n";
import { botSize, centred, lineFromHand, placeBot, roomAt, type LogoSign } from "../../logo/logoLine";
import {
  INK_COLORS, LOGO_PRESETS, MATERIAL_KEYS, PERSONALITY_KEYS, PRESET_KEYS, SKIN_COLORS, TILE_COLORS,
  type LogoMaterial, type LogoPersonality, type LogoStyle,
} from "../../logo/logoStyle";
import { useAppearance } from "../../utils/appearance";
import { cn } from "../../utils/cn";
import { Button, ColorPalette, Popover, PopoverContent, PopoverTrigger, SegmentedControl, Tooltip } from "../ui";
import { ZenoLogo, type ZenoLogoHandle } from "../ZenoLogo";
import { SettingRow, SettingSection } from "./SettingRow";

const STAGE = 208;
type Shown = "own" | "busy" | LogoSign;
const SHOWN: Shown[] = ["own", "busy", "waiting", "done", "failed", "asleep"];

type Gesture =
  | { kind: "draw"; raw: Array<{ x: number; y: number; press: number }>; length: number; at: number }
  | { kind: "bot"; from: { x: number; y: number }; moved: boolean };

/** Where a pointer is in the logo's 100 × 100 square. */
function placeOf(e: PointerEvent<HTMLElement>) {
  const box = e.currentTarget.getBoundingClientRect(), inside = (v: number) => Math.min(95, Math.max(5, v));
  return { x: inside(((e.clientX - box.left) / box.width) * 100), y: inside(((e.clientY - box.top) / box.height) * 100) };
}

function Stage({
  look, onChange, shown, onTouched, visorOpen, onToggleVisor, onSuitUpResetVisor,
}: {
  look: LogoStyle; onChange: (next: LogoStyle) => void; shown: Shown; onTouched: () => void;
  visorOpen: boolean; onToggleVisor: (next: boolean) => void; onSuitUpResetVisor: () => void;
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
    onTouched();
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
      else if (look.material === "mecha" && visorOpen) onToggleVisor(false);
      else logo.current?.poke();
      setMoved(null);
    } else if (g && g.length > 16) {
      const line = centred(lineFromHand(g.raw));
      onChange({ ...look, line, bot: placeBot(line) });
    } else {
      if (visorOpen) onToggleVisor(false);
      logo.current?.poke();
    }
  };

  return (
    <div className="flex shrink-0 flex-col items-center gap-2">
      <div
        role="img" aria-label={t.stage} onPointerDown={onDown} onPointerMove={onMove} onPointerUp={onUp} onPointerCancel={onUp}
        onPointerEnter={() => setHovered(true)} onPointerLeave={() => setHovered(false)}
        className="cursor-crosshair touch-none"
      >
        <ZenoLogo
          ref={logo} size={STAGE} look={moved ?? look} busy={shown === "busy"} expressive hovered={hovered && shown === "own"}
          visorOpen={visorOpen && shown === "own"}
          sign={shown === "own" || shown === "busy" ? null : shown} trackCursor={shown === "own"}
        />
      </div>
      <p className="inline-flex items-center gap-1.5 text-xs text-stone-500"><Pencil className="h-3 w-3" aria-hidden="true" />{t.drawHint}</p>
      {look.material === "mecha" && (
        <div className="flex items-center gap-1.5">
          {!window.matchMedia?.("(prefers-reduced-motion: reduce)").matches && (
            <Button
              variant="primary" size="xs"
              onClick={() => { onTouched(); onSuitUpResetVisor(); logo.current?.suitUp(); }}
            >
              {t.mechaSuitUp}
            </Button>
          )}
          <Button
            variant="secondary" size="xs" aria-pressed={visorOpen}
            onClick={() => { onTouched(); onToggleVisor(!visorOpen); }}
          >
            {visorOpen ? t.mechaCloseVisor : t.mechaOpenVisor}
          </Button>
        </div>
      )}
    </div>
  );
}

type ColorName = keyof Messages["settings"]["general"]["logo"]["colors"];
/** The parts of a logo that have a colour, with the colours offered at once. */
const PARTS = [{ part: "tile", colors: TILE_COLORS }, { part: "ink", colors: INK_COLORS }, { part: "skin", colors: SKIN_COLORS }] as const;
const SWATCH = "flex size-6 items-center justify-center rounded-full border border-stone-900/15 transition-transform hover:scale-110";
const PICKED = "outline-2 outline-offset-2 outline-brand";
const RAINBOW = "conic-gradient(#f43f5e, #f59e0b, #84cc16, #06b6d4, #6366f1, #d946ef, #f43f5e)";

/** A few colours at once, and the palette for any other. */
function Swatches({ label, colors, value, onPreview, onPick }: {
  label: string; colors: Partial<Record<ColorName, string>>; value: string; onPreview: (color: string) => void; onPick: (color: string) => void;
}) {
  const t = useT().settings.general.logo;
  const offered = Object.entries(colors) as Array<[ColorName, string]>, own = !offered.some(([, color]) => color === value);
  return (
    <div className="flex items-center gap-3">
      <span className="w-14 shrink-0 text-xs text-stone-500">{label}</span>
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
            <button type="button" aria-label={`${label}: ${t.ownColor}`} aria-pressed={own} style={{ background: RAINBOW }} className={cn(SWATCH, own && PICKED)}>
              {own && <span className="size-4 rounded-full border-2 border-white" style={{ background: value }} aria-hidden="true" />}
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

/** Settings → Appearance: the owner draws the line next to Zeno and picks its colours, material and personality. */
export function LogoStudio() {
  const t = useT().settings.general.logo;
  const { logo, setLogo } = useAppearance();
  const [shown, setShown] = useState<Shown>("own");
  const [visorOpen, setVisorOpen] = useState(false);
  /** A colour that is still being dragged: only the drawing board shows it. */
  const [trial, setTrial] = useState<LogoStyle | null>(null);
  const pick = (next: LogoStyle) => { setTrial(null); setLogo(next); };

  return (
    <SettingSection icon={<Pencil className="h-4 w-4" />} title={t.title}>
      <div className="divide-y divide-border-subtle rounded-xl border border-border-default bg-white px-4 py-3.5">
        <div className="flex flex-wrap items-start justify-center gap-x-8 gap-y-5 pb-4">
          <Stage
            look={trial ?? logo} onChange={pick} shown={shown} onTouched={() => setShown("own")}
            visorOpen={visorOpen} onToggleVisor={setVisorOpen} onSuitUpResetVisor={() => setVisorOpen(false)}
          />
          <div className="min-w-64 flex-1 space-y-4">
            <div role="radiogroup" aria-label={t.presetsLabel} className="grid grid-cols-3 gap-1 sm:grid-cols-6">
              {PRESET_KEYS.map((key) => {
                const active = logo.line === LOGO_PRESETS[key].line;
                return (
                  <button
                    key={key} type="button" role="radio" aria-checked={active}
                    onClick={() => { setShown("own"); setVisorOpen(false); setLogo({ ...LOGO_PRESETS[key], personality: logo.personality }); }}
                    className="group flex flex-col items-center gap-1.5 rounded-lg py-1.5 text-xs text-stone-500 transition-colors hover:bg-pill hover:text-stone-900"
                  >
                    <ZenoLogo size={52} look={LOGO_PRESETS[key]} animated={false} />
                    <span className={cn("inline-flex items-center gap-0.5", active && "font-medium text-stone-900")}>{active && <Check className="h-3 w-3" aria-hidden="true" />}{t.presets[key]}</span>
                  </button>
                );
              })}
            </div>
            <div className="space-y-2.5">
              {PARTS.map(({ part, colors }) => (
                <Swatches
                  key={part} label={t[part]} colors={colors} value={logo[part]}
                  onPreview={(color) => setTrial({ ...logo, [part]: color })} onPick={(color) => pick({ ...logo, [part]: color })}
                />
              ))}
            </div>
          </div>
        </div>
        <SettingRow label={t.materialLabel}>
          <SegmentedControl<LogoMaterial>
            value={logo.material}
            onChange={(material) => { setVisorOpen(false); setLogo({ ...logo, material }); }}
            options={MATERIAL_KEYS.map((value) => ({ value, label: t.materials[value] }))}
          />
        </SettingRow>
        <SettingRow label={t.personalityLabel}>
          <SegmentedControl<LogoPersonality>
            value={logo.personality}
            onChange={(personality) => setLogo({ ...logo, personality })}
            options={PERSONALITY_KEYS.map((value) => ({ value, label: t.personalities[value] }))}
          />
        </SettingRow>
        <SettingRow label={t.signsLabel}>
          <SegmentedControl<Shown> value={shown} onChange={setShown} options={SHOWN.map((value) => ({ value, label: t.signs[value] }))} />
        </SettingRow>
      </div>
    </SettingSection>
  );
}
