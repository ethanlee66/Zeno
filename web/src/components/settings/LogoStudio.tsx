import { Check, Pencil } from "lucide-react";
import { useRef, useState, type PointerEvent } from "react";
import { useT } from "../../i18n";
import { botSize, centred, lineFromHand, placeBot, roomAt, type LogoSign } from "../../logo/logoLine";
import {
  INK_KEYS, LOGO_INKS, LOGO_PRESETS, LOGO_SKINS, LOGO_TILES, PRESET_KEYS, SKIN_KEYS, TILE_KEYS, type LogoStyle,
} from "../../logo/logoStyle";
import { useAppearance } from "../../utils/appearance";
import { cn } from "../../utils/cn";
import { SegmentedControl, Switch, Tooltip } from "../ui";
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

function Stage({ look, onChange, shown, onTouched }: { look: LogoStyle; onChange: (next: LogoStyle) => void; shown: Shown; onTouched: () => void }) {
  const t = useT().settings.general.logo;
  const logo = useRef<ZenoLogoHandle>(null);
  const gesture = useRef<Gesture | null>(null);
  const [moved, setMoved] = useState<LogoStyle | null>(null);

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
        className="cursor-crosshair touch-none"
      >
        <ZenoLogo ref={logo} size={STAGE} look={moved ?? look} busy={shown === "busy"} sign={shown === "own" || shown === "busy" ? null : shown} trackCursor={shown === "own"} />
      </div>
      <p className="inline-flex items-center gap-1.5 text-xs text-stone-500"><Pencil className="h-3 w-3" aria-hidden="true" />{t.drawHint}</p>
    </div>
  );
}

function Swatches<T extends string>({ label, keys, colors, names, value, onChange }: {
  label: string; keys: T[]; colors: Record<T, string>; names: Record<T, string>; value: T; onChange: (v: T) => void;
}) {
  return (
    <div className="flex items-center gap-3">
      <span className="w-14 shrink-0 text-xs text-stone-500">{label}</span>
      <div role="radiogroup" aria-label={label} className="flex flex-wrap gap-2">
        {keys.map((key) => (
          <Tooltip key={key} content={names[key]}>
            <button
              type="button" role="radio" aria-checked={value === key} aria-label={names[key]} onClick={() => onChange(key)}
              style={{ background: colors[key] || "var(--logo-bg-mid)" }}
              className={cn(
                "flex size-6 items-center justify-center rounded-full border border-stone-900/15 transition-transform hover:scale-110",
                value === key && "outline-2 outline-offset-2 outline-brand",
              )}
            >
              {!colors[key] && <span className="size-2 rounded-full bg-on-brand" aria-hidden="true" />}
            </button>
          </Tooltip>
        ))}
      </div>
    </div>
  );
}

/** Settings → Appearance: the owner draws the line next to Zeno and picks its colours. */
export function LogoStudio() {
  const t = useT().settings.general.logo;
  const { logo, setLogo } = useAppearance();
  const [shown, setShown] = useState<Shown>("own");

  return (
    <SettingSection icon={<Pencil className="h-4 w-4" />} title={t.title} subtitle={t.subtitle}>
      <div className="divide-y divide-border-subtle rounded-xl border border-border-default bg-white px-4 py-3.5">
        <div className="flex flex-wrap items-start justify-center gap-x-8 gap-y-5 pb-4">
          <Stage look={logo} onChange={setLogo} shown={shown} onTouched={() => setShown("own")} />
          <div className="min-w-64 flex-1 space-y-4">
            <div role="radiogroup" aria-label={t.presetsLabel} className="grid grid-cols-5 gap-1">
              {PRESET_KEYS.map((key) => {
                const active = logo.line === LOGO_PRESETS[key].line;
                return (
                  <button
                    key={key} type="button" role="radio" aria-checked={active} onClick={() => { setShown("own"); setLogo(LOGO_PRESETS[key]); }}
                    className="group flex flex-col items-center gap-1.5 rounded-lg py-1.5 text-xs text-stone-500 transition-colors hover:bg-pill hover:text-stone-900"
                  >
                    <ZenoLogo size={52} look={LOGO_PRESETS[key]} animated={false} />
                    <span className={cn("inline-flex items-center gap-0.5", active && "font-medium text-stone-900")}>{active && <Check className="h-3 w-3" aria-hidden="true" />}{t.presets[key]}</span>
                  </button>
                );
              })}
            </div>
            <div className="space-y-2.5">
              <Swatches label={t.tile} keys={TILE_KEYS} colors={LOGO_TILES} names={t.colors} value={logo.tile} onChange={(tile) => setLogo({ ...logo, tile })} />
              <Swatches label={t.ink} keys={INK_KEYS} colors={LOGO_INKS} names={t.colors} value={logo.ink} onChange={(ink) => setLogo({ ...logo, ink })} />
              <Swatches label={t.skin} keys={SKIN_KEYS} colors={LOGO_SKINS} names={t.colors} value={logo.skin} onChange={(skin) => setLogo({ ...logo, skin })} />
            </div>
          </div>
        </div>
        <SettingRow label={t.furLabel}>
          <Switch checked={logo.furry} onCheckedChange={(furry) => setLogo({ ...logo, furry })} aria-label={t.furLabel} />
        </SettingRow>
        <SettingRow label={t.signsLabel} hint={t.signsHint}>
          <SegmentedControl<Shown> value={shown} onChange={setShown} options={SHOWN.map((value) => ({ value, label: t.signs[value] }))} />
        </SettingRow>
      </div>
    </SettingSection>
  );
}
