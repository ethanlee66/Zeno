import { useMemo, useState, type ReactNode } from "react";
import { useT } from "../../../i18n";
import { drawnOf } from "../../../logo/botDrawing";
import { BOT_COLORS, BOT_MATERIALS, BOT_SHAPES, BOT_WHITE, type BotLook } from "../../../logo/botLook";
import type { Line } from "../../../logo/logoLine";
import { INK_COLORS, LOGO_PRESETS, SKIN_COLORS, writeDrawn, type Drawn } from "../../../logo/logoStyle";
import { BotFigure } from "../../BotFigure";
import { DrawHint } from "../../look/DrawHint";
import { Choice, CLOSE_UP, LookRow, LookRows } from "../../look/LookRow";
import { Swatches } from "../../look/Swatches";
import { useDrawing } from "../../look/useDrawing";

const STAGE = 208, TILE = "rounded-[28%]";
/** The ready-made lines a lead can have. That of the standard logo is the one it has without a choice. */
const LINES = ["crescent", "sprout", "surf", "planet", "note"] as const;
const drawnAs = (key: (typeof LINES)[number]): Drawn | undefined => (key === "crescent" ? undefined : { line: LOGO_PRESETS[key].line, bot: LOGO_PRESETS[key].bot });
const textOf = (drawn?: Drawn) => (drawn ? writeDrawn(drawn) : "");
const READY = new Map(LINES.map((key) => [textOf(drawnAs(key)), key]));

/** The width of a dialog with a `LookPicker`: each of its rows stays in one line. */
export const LOOK_DIALOG = "max-w-[904px]";

/** Out of the way while a hand draws. */
const AWAY = { x: 50, y: 50, r: 0 };

function Stage({ look, onLook }: { look: BotLook; onLook: (next: BotLook) => void }) {
  const t = useT().settings.general.logo;
  const [stroke, setStroke] = useState<Line | null>(null);
  const [pokes, setPokes] = useState(0);
  const poke = () => setPokes((n) => n + 1);
  const { moved, board } = useDrawing({
    drawn: drawnOf(look), onStroke: (next) => setStroke(next && next.line), onPoke: poke,
    onDrawn: (drawn) => { onLook({ ...look, drawn }); poke(); },
  });
  const shown = useMemo(() => {
    const drawn = stroke ? { line: stroke, bot: AWAY } : moved;
    return drawn ? { ...look, drawn } : look;
  }, [look, moved, stroke]);
  if (!look.lead) return <BotFigure size={STAGE} look={look} />;
  return (
    <>
      <div role="img" aria-label={t.stage} {...board}><BotFigure size={STAGE} look={shown} pokeSignal={pokes} /></div>
      <DrawHint />
    </>
  );
}

/** How a bot looks, chosen as Zeno's own look is in the settings. Only a lead has a line, and colours of its own for line and body. `children` stand below the drawing board. */
export function LookPicker({ look, onLook, children }: { look: BotLook; onLook: (next: BotLook) => void; children?: ReactNode }) {
  const tt = useT(), t = tt.crews, tl = tt.settings.general.logo;
  /** A colour that is still being dragged: only the drawing board shows it. */
  const [trial, setTrial] = useState<BotLook | null>(null);
  const ready = READY.get(textOf(look.drawn));
  /** The line drawn last stays within reach while ready-made ones are tried. */
  const [own, setOwn] = useState(look.drawn);
  const pick = (next: BotLook) => { setTrial(null); if (!READY.has(textOf(next.drawn))) setOwn(next.drawn); onLook(next); };
  const kept = own && !READY.has(textOf(own)) ? own : null;
  const color = (part: "color" | "ink" | "skin", label: string, colors: Parameters<typeof Swatches>[0]["colors"], value: string) => (
    <div className="flex flex-col items-center gap-2 text-xs text-stone-500">
      <Swatches label={label} colors={colors} value={value} onPreview={(next) => setTrial({ ...look, [part]: next })} onPick={(next) => pick({ ...look, [part]: next })} />
      <span>{label}</span>
    </div>
  );
  return (
    <div className="flex flex-wrap justify-center gap-x-8 gap-y-6">
      <div className="flex w-56 shrink-0 flex-col items-center gap-2">
        <Stage look={trial ?? look} onLook={pick} />
        {children}
      </div>
      <LookRows className="min-w-80 flex-1">
        <LookRow label={t.shape} height="h-11">
          <div role="radiogroup" aria-label={t.shape} className="flex flex-wrap gap-x-4 gap-y-3">
            {BOT_SHAPES.map((shape) => (
              <Choice key={shape} name={t.shapes[shape]} active={look.shape === shape} shape={TILE} onPick={() => pick({ ...look, shape })}><BotFigure size={44} look={{ ...look, shape }} /></Choice>
            ))}
          </div>
        </LookRow>
        {look.lead && (
          <LookRow label={t.line} height="h-11">
            <div role="radiogroup" aria-label={t.line} className="flex flex-wrap gap-x-4 gap-y-3">
              {LINES.map((key) => (
                <Choice key={key} name={tl.presets[key]} active={key === ready} shape={TILE} onPick={() => pick({ ...look, drawn: drawnAs(key) })}><BotFigure size={44} look={{ ...look, drawn: drawnAs(key) }} /></Choice>
              ))}
              {kept && <Choice name={tl.ownLook} active={!ready} shape={TILE} onPick={() => pick({ ...look, drawn: kept })}><BotFigure size={44} look={{ ...look, drawn: kept }} /></Choice>}
            </div>
          </LookRow>
        )}
        <LookRow label={tl.materialLabel} height="h-11">
          <div role="radiogroup" aria-label={tl.materialLabel} className="flex flex-wrap gap-x-4 gap-y-3">
            {BOT_MATERIALS.map((material) => (
              <Choice key={material} name={tl.materials[material]} active={look.material === material} shape="rounded-full" onPick={() => pick({ ...look, material })}>
                <span className="flex size-11 items-center justify-center overflow-hidden rounded-full"><BotFigure size={55} look={{ ...look, shape: "plain", drawn: CLOSE_UP, material }} /></span>
              </Choice>
            ))}
          </div>
        </LookRow>
        <LookRow label={tl.colorsLabel} height="h-6">
          <div className="flex flex-wrap gap-x-6 gap-y-3">
            {color("color", look.lead ? t.tile : tl.skin, BOT_COLORS, look.color)}
            {look.lead && color("ink", tl.ink, INK_COLORS, look.ink ?? BOT_WHITE.ink)}
            {look.lead && color("skin", tl.skin, SKIN_COLORS, look.skin ?? BOT_WHITE.skin)}
          </div>
        </LookRow>
      </LookRows>
    </div>
  );
}
