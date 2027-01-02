import { useMemo, type ReactNode } from "react";
import { useT } from "../../i18n";
import { lineOf } from "../../logo/logoLine";
import {
  INK_COLORS, LOGO_PRESETS, MATERIAL_KEYS, PERSONALITY_KEYS, PRESET_KEYS, SKIN_COLORS, TILE_COLORS, presetOf, type LogoPersonality, type LogoStyle,
} from "../../logo/logoStyle";
import { readOwnLogo } from "../../utils/appearance";
import { cn } from "../../utils/cn";
import { SegmentedControl } from "../ui";
import { ZenoLogo } from "../ZenoLogo";
import { PICKED, Swatches } from "./Swatches";

/** The parts of a logo that have a colour, with the colours offered at once. */
const PARTS = [{ part: "tile", colors: TILE_COLORS }, { part: "ink", colors: INK_COLORS }, { part: "skin", colors: SKIN_COLORS }] as const;
/** Close to the face: the body alone shows a material, and the line is hidden behind it. */
const CLOSE_UP = { line: lineOf("M50 50L50 51", 1), bot: { x: 50, y: 50, r: 38.5 } };

function Row({ label, height, children }: { label: string; height: string; children: ReactNode }) {
  return (
    <>
      <span className={cn("flex items-center text-xs text-stone-500", height)}>{label}</span>
      {children}
    </>
  );
}

/** Something to choose by its picture. */
function Choice({ name, active, onPick, shape, children }: { name: string; active: boolean; onPick: () => void; shape: string; children: ReactNode }) {
  return (
    <button type="button" role="radio" aria-checked={active} onClick={onPick} className="group flex flex-col items-center gap-2 rounded-lg text-xs">
      <span className={cn("block transition-transform", shape, active ? PICKED : "group-hover:scale-105")}>{children}</span>
      <span className={cn("transition-colors", active ? "font-medium text-stone-900" : "text-stone-500 group-hover:text-stone-900")}>{name}</span>
    </button>
  );
}

/** Everything about a logo that is picked and not drawn. */
export function LogoChoices({ logo, onChange, onTry }: {
  logo: LogoStyle; onChange: (next: LogoStyle) => void;
  /** A colour that is still being dragged. */
  onTry: (next: LogoStyle) => void;
}) {
  const t = useT().settings.general.logo;
  const preset = presetOf(logo), own = useMemo(() => readOwnLogo(), [logo]);
  return (
    <div className="grid min-w-96 flex-1 grid-cols-[auto_minmax(0,1fr)] content-start gap-5">
      <Row label={t.presetsLabel} height="h-13">
        <div role="radiogroup" aria-label={t.presetsLabel} className="flex flex-wrap gap-x-5 gap-y-3">
          {PRESET_KEYS.map((key) => (
            <Choice key={key} name={t.presets[key]} active={key === preset} shape="rounded-[28%]" onPick={() => onChange({ ...LOGO_PRESETS[key], personality: logo.personality })}>
              <ZenoLogo size={52} look={LOGO_PRESETS[key]} animated={false} />
            </Choice>
          ))}
          {own && (
            <Choice name={t.ownLook} active={!preset} shape="rounded-[28%]" onPick={() => onChange(own)}>
              <ZenoLogo size={52} look={own} animated={false} />
            </Choice>
          )}
        </div>
      </Row>
      <Row label={t.materialLabel} height="h-12">
        <div role="radiogroup" aria-label={t.materialLabel} className="flex flex-wrap gap-x-6 gap-y-3">
          {MATERIAL_KEYS.map((material) => (
            <Choice key={material} name={t.materials[material]} active={logo.material === material} shape="rounded-full" onPick={() => onChange({ ...logo, material })}>
              <span className="flex size-12 items-center justify-center overflow-hidden rounded-full"><ZenoLogo size={60} look={{ ...logo, ...CLOSE_UP, material }} animated={false} /></span>
            </Choice>
          ))}
        </div>
      </Row>
      <Row label={t.colorsLabel} height="h-6">
        <div className="flex flex-wrap gap-x-6 gap-y-3">
          {PARTS.map(({ part, colors }) => (
            <div key={part} className="flex flex-col items-center gap-2 text-xs text-stone-500">
              <Swatches label={t[part]} colors={colors} value={logo[part]} onPreview={(color) => onTry({ ...logo, [part]: color })} onPick={(color) => onChange({ ...logo, [part]: color })} />
              <span>{t[part]}</span>
            </div>
          ))}
        </div>
      </Row>
      <Row label={t.personalityLabel} height="h-7">
        <SegmentedControl<LogoPersonality>
          className="justify-self-start" value={logo.personality} onChange={(personality) => onChange({ ...logo, personality })}
          options={PERSONALITY_KEYS.map((value) => ({ value, label: t.personalities[value] }))}
        />
      </Row>
    </div>
  );
}
