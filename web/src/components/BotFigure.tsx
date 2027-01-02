import { useId, useMemo, useState } from "react";
import { botBody, botMarkup } from "../logo/botDrawing";
import type { BotLook } from "../logo/botLook";
import type { LogoSign } from "../logo/logoLine";
import { detailFor } from "../logo/softParts";
import { useIsNight } from "../utils/appearance";
import { cn } from "../utils/cn";

/** Around the tile, which ends at 0 and 100. */
const RING = "M50-5C79-5 90-5 97 2C105 10 105 21 105 50C105 79 105 90 97 97C90 105 79 105 50 105C21 105 10 105 2 97C-5 90-5 79-5 50C-5 21-5 10 2 2C10-5 21-5 50-5Z";

type Mark = Exclude<LogoSign, "asleep">;
const MARKS: Record<Mark, { fill: string; line: string }> = {
  waiting: { fill: "fill-amber-600", line: "M-3.2-3C-3.2-7.4 3.6-7.4 3.6-3.1C3.6-.6 0-.7 0 1.9M0 5.6V5.7" },
  failed: { fill: "fill-rose-600", line: "M0-5.8V1.3M0 5.5V5.6" },
  done: { fill: "fill-emerald-600", line: "M-4.6.3L-1.5 3.6L4.8-3.6" },
};
/** The mark in the corner has to be read on the smallest tile too. */
const markScale = (size: number) => Math.max(13, size * 0.24) / 20 * (100 / size);

/**
 * A bot of a crew, in the picture style of Zeno. At work an arc runs around its tile; `waiting` and `failed` stand in the
 * corner, `done` only for a moment when it is news. At rest nothing moves.
 */
export function BotFigure({ look, size, busy = false, sign = null, pokeSignal = 0, className }: {
  look: BotLook; size: number; busy?: boolean; sign?: LogoSign | null; pokeSignal?: number; className?: string;
}) {
  const [shown, setShown] = useState({ sign, news: false });
  if (shown.sign !== sign) setShown({ sign, news: true });
  const id = `zb${useId().replace(/[^\w-]/g, "")}`, detail = detailFor(size), night = useIsNight();
  const html = useMemo(() => ({ __html: botMarkup(look, id, detail, night, botBody(look, detail, night)?.url ?? null) }), [look, id, detail, night]);
  const mark: Mark | null = sign === "waiting" || sign === "failed" || (sign === "done" && shown.news) ? sign : null;
  return (
    <svg width={size} height={size} viewBox="0 0 100 100" fill="none" aria-hidden="true" className={cn("shrink-0 overflow-visible select-none", className)}>
      <g key={pokeSignal} className={pokeSignal ? "zeno-bot-hops" : undefined} dangerouslySetInnerHTML={html} />
      {busy && !mark && <path d={RING} pathLength={1} className="zeno-bot-works stroke-brand" strokeWidth={Math.max(5, 170 / size)} strokeLinecap="round" />}
      {mark && (
        <g key={mark} transform={`translate(90 90) scale(${markScale(size)})`} className={mark === "done" ? "zeno-bot-leaves" : undefined}>
          <circle r="10" className={MARKS[mark].fill} stroke="var(--surface-card)" strokeWidth="2.6" paintOrder="stroke" />
          <path d={MARKS[mark].line} stroke="#fff" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round" />
        </g>
      )}
    </svg>
  );
}
