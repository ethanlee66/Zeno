import { useMemo, useRef, useState } from "react";
import { useT } from "../../i18n";
import type { LogoSign } from "../../logo/logoLine";
import type { LogoStyle } from "../../logo/logoStyle";
import { cn } from "../../utils/cn";
import { DrawHint } from "../look/DrawHint";
import { useDrawing } from "../look/useDrawing";
import { ZenoLogo, type ZenoLogoHandle } from "../ZenoLogo";

const STAGE = 240;
export type Shown = "own" | "busy" | LogoSign;
const SHOWN: readonly Shown[] = ["own", "busy", "waiting", "done", "failed", "asleep"];

/** The drawing board: shows Zeno, takes a new line and lets its body be dragged. Below it what it looks like at other times. */
export function LogoStage({ look, onChange, shown, onShown }: {
  look: LogoStyle; onChange: (next: LogoStyle) => void; shown: Shown; onShown: (next: Shown) => void;
}) {
  const t = useT().settings.general.logo;
  const logo = useRef<ZenoLogoHandle>(null);
  const [hovered, setHovered] = useState(false);
  const { moved, board } = useDrawing({
    drawn: look, draggable: shown === "own", onStart: () => onShown("own"),
    onStroke: (next) => logo.current?.draw(next), onDrawn: (next) => onChange({ ...look, ...next }), onPoke: () => logo.current?.poke(),
  });
  const drawn = useMemo(() => (moved ? { ...look, ...moved } : look), [look, moved]);

  return (
    <div className="flex shrink-0 flex-col items-center gap-2">
      <div
        role="img" aria-label={t.stage} {...board}
        onPointerEnter={() => setHovered(true)} onPointerLeave={() => setHovered(false)}
      >
        <ZenoLogo
          ref={logo} size={STAGE} look={drawn} busy={shown === "busy"} signFirst expressive hovered={hovered && shown === "own"}
          sign={shown === "own" || shown === "busy" ? null : shown}
        />
      </div>
      <DrawHint />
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
