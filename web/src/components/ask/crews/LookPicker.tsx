import { useState } from "react";
import { useT } from "../../../i18n";
import { BOT_COLORS, BOT_MATERIALS, BOT_SHAPES, type BotLook, type BotMaterial } from "../../../logo/botLook";
import { cn } from "../../../utils/cn";
import { BotFigure } from "../../BotFigure";
import { Swatches } from "../../settings/Swatches";
import { SegmentedControl, Tooltip } from "../../ui";
import { FOCUS } from "../ChildTopicRows";

/** How a bot looks: its shape, its material and its colour. */
export function LookPicker({ look, onLook, disabled = false }: { look: BotLook; onLook: (next: BotLook) => void; disabled?: boolean }) {
  const tt = useT(), t = tt.crews, { materials } = tt.settings.general.logo;
  /** A colour that is still being dragged. */
  const [trial, setTrial] = useState<string | null>(null);
  const shown = trial ? { ...look, color: trial } : look;
  return (
    <>
      <div className="flex justify-center py-5"><BotFigure size={108} look={shown} /></div>
      <div role="radiogroup" aria-label={t.shape} className="flex justify-between">
        {BOT_SHAPES.map((shape) => (
          <Tooltip key={shape} content={t.shapes[shape]}>
            <button
              type="button" role="radio" aria-checked={look.shape === shape} aria-label={t.shapes[shape]} disabled={disabled} onClick={() => onLook({ ...look, shape })}
              className={cn("rounded-xl p-1.5 transition-colors hover:bg-pill", look.shape === shape && "bg-pill", FOCUS)}
            >
              <BotFigure size={36} look={{ ...shown, shape }} />
            </button>
          </Tooltip>
        ))}
      </div>
      <div className="mt-4 flex justify-center">
        <SegmentedControl<BotMaterial> value={look.material} onChange={(material) => !disabled && onLook({ ...look, material })} options={BOT_MATERIALS.map((value) => ({ value, label: materials[value] }))} />
      </div>
      <div className="mt-4 flex justify-center">
        <Swatches label={t.color} colors={BOT_COLORS} value={look.color} onPreview={setTrial} onPick={(color) => { setTrial(null); onLook({ ...look, color }); }} />
      </div>
    </>
  );
}
