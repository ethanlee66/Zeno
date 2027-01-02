import { Pencil } from "lucide-react";
import { useCallback, useState } from "react";
import { useT } from "../../i18n";
import type { LogoStyle } from "../../logo/logoStyle";
import { useAppearance } from "../../utils/appearance";
import { LogoChoices } from "./LogoChoices";
import { LogoStage, type Shown } from "./LogoStage";
import { SettingSection } from "./SettingRow";

/** Settings → Appearance: the owner draws the line next to Zeno and picks its look, material, colours and personality. */
export function LogoStudio() {
  const t = useT().settings.general.logo;
  const { logo, setLogo } = useAppearance();
  const [shown, setShown] = useState<Shown>("own");
  /** A colour that is still being dragged: only the drawing board shows it. */
  const [trial, setTrial] = useState<LogoStyle | null>(null);
  const pick = useCallback((next: LogoStyle) => { setTrial(null); setLogo(next); }, [setLogo]);
  const choose = useCallback((next: LogoStyle) => { if (next.line !== logo.line) setShown("own"); pick(next); }, [logo.line, pick]);

  return (
    <SettingSection icon={<Pencil className="h-4 w-4" />} title={t.title}>
      <div className="flex flex-wrap justify-center gap-x-8 gap-y-6 rounded-xl border border-border-default bg-white p-5">
        <LogoStage look={trial ?? logo} onChange={pick} shown={shown} onShown={setShown} />
        <LogoChoices logo={logo} onChange={choose} onTry={setTrial} />
      </div>
    </SettingSection>
  );
}
