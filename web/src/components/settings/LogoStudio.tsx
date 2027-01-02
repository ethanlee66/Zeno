import { Pencil } from "lucide-react";
import { useState } from "react";
import { useT } from "../../i18n";
import { MATERIAL_KEYS, PERSONALITY_KEYS, type LogoMaterial, type LogoPersonality } from "../../logo/logoStyle";
import { useAppearance } from "../../utils/appearance";
import { SegmentedControl } from "../ui";
import { LogoEditor, type Shown } from "./LogoEditor";
import { SettingRow, SettingSection } from "./SettingRow";

const SHOWN: Shown[] = ["own", "busy", "waiting", "done", "failed", "asleep"];

/** Settings → Appearance: the owner draws the line next to Zeno and picks its colours, material and personality. */
export function LogoStudio() {
  const t = useT().settings.general.logo;
  const { logo, setLogo } = useAppearance();
  const [shown, setShown] = useState<Shown>("own");

  return (
    <SettingSection icon={<Pencil className="h-4 w-4" />} title={t.title}>
      <div className="divide-y divide-border-subtle rounded-xl border border-border-default bg-white px-4 py-3.5">
        <div className="pb-4"><LogoEditor logo={logo} onChange={setLogo} shown={shown} onTouched={() => setShown("own")} /></div>
        <SettingRow label={t.materialLabel}>
          <SegmentedControl<LogoMaterial>
            value={logo.material}
            onChange={(material) => setLogo({ ...logo, material })}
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
