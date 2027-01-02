import { memo, useMemo } from "react";
import { useT } from "../../i18n";
import {
  INK_COLORS, LOGO_PRESETS, MATERIAL_KEYS, PERSONALITY_KEYS, PRESET_KEYS, SKIN_COLORS, TILE_COLORS, presetOf, type LogoPersonality, type LogoStyle,
} from "../../logo/logoStyle";
import { readOwnLogo } from "../../utils/appearance";
import { Choice, CLOSE_UP, LookRow, LookRows } from "../look/LookRow";
import { Swatches } from "../look/Swatches";
import { SegmentedControl } from "../ui";
import { ZenoLogo } from "../ZenoLogo";

/** The parts of a logo that have a colour, with the colours offered at once. */
const PARTS = [{ part: "tile", colors: TILE_COLORS }, { part: "ink", colors: INK_COLORS }, { part: "skin", colors: SKIN_COLORS }] as const;

/** Everything about a logo that is picked and not drawn. Its many pictures stay as they are while a colour is being dragged. */
export const LogoChoices = memo(function LogoChoices({ logo, onChange, onTry }: {
  logo: LogoStyle; onChange: (next: LogoStyle) => void;
  /** A colour that is still being dragged. */
  onTry: (next: LogoStyle) => void;
}) {
  const t = useT().settings.general.logo;
  const preset = presetOf(logo), own = useMemo(() => readOwnLogo(), [logo]);
  return (
    <LookRows className="min-w-96 flex-1">
      <LookRow label={t.presetsLabel} height="h-13">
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
      </LookRow>
      <LookRow label={t.materialLabel} height="h-12">
        <div role="radiogroup" aria-label={t.materialLabel} className="flex flex-wrap gap-x-6 gap-y-3">
          {MATERIAL_KEYS.map((material) => (
            <Choice key={material} name={t.materials[material]} active={logo.material === material} shape="rounded-full" onPick={() => onChange({ ...logo, material })}>
              <span className="flex size-12 items-center justify-center overflow-hidden rounded-full"><ZenoLogo size={60} look={{ ...logo, ...CLOSE_UP, material }} animated={false} /></span>
            </Choice>
          ))}
        </div>
      </LookRow>
      <LookRow label={t.colorsLabel} height="h-6">
        <div className="flex flex-wrap gap-x-6 gap-y-3">
          {PARTS.map(({ part, colors }) => (
            <div key={part} className="flex flex-col items-center gap-2 text-xs text-stone-500">
              <Swatches label={t[part]} colors={colors} value={logo[part]} onPreview={(color) => onTry({ ...logo, [part]: color })} onPick={(color) => onChange({ ...logo, [part]: color })} />
              <span>{t[part]}</span>
            </div>
          ))}
        </div>
      </LookRow>
      <LookRow label={t.personalityLabel} height="h-7">
        <SegmentedControl<LogoPersonality>
          className="justify-self-start" value={logo.personality} onChange={(personality) => onChange({ ...logo, personality })}
          options={PERSONALITY_KEYS.map((value) => ({ value, label: t.personalities[value] }))}
        />
      </LookRow>
    </LookRows>
  );
});
