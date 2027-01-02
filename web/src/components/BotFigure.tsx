import { useState, type CSSProperties } from "react";
import { BOT_BOX, BOT_FIGURES, BOT_SIGNS, botEyes } from "../logo/botDrawing";
import { inksOf, type BotLook } from "../logo/botLook";
import type { LogoSign } from "../logo/logoLine";
import { cn } from "../utils/cn";

/** From this size on a bot writes itself when it appears. */
const WRITES_FROM = 48;

function Eyes({ places, filled, happy = false }: { places: string[]; filled: boolean; happy?: boolean }) {
  const color = filled ? "var(--surface-card)" : "currentColor";
  return places.map((place) => (
    <g key={place} transform={place}>
      {happy ? <path d="M-5.4 3Q0-6 5.4 3" stroke={color} strokeWidth="5" strokeLinecap="round" /> : <rect x="-4.4" y="-9.5" width="8.8" height="19" rx="4.4" fill={color} />}
    </g>
  ));
}

function Sign({ sign, lead, width, className }: { sign: keyof typeof BOT_SIGNS; lead: boolean; width: number; className?: string }) {
  const { line, x, y, r } = BOT_SIGNS[sign];
  return (
    <g className={className}>
      <path d={line} pathLength={1} className="zeno-bot-writes" strokeWidth={width * 1.25} />
      <circle cx={x} cy={y} r={r} fill={lead ? "currentColor" : "none"} strokeWidth={width} />
      <Eyes places={botEyes(x, y + 1, 0.52)} filled={lead} happy={sign === "done"} />
    </g>
  );
}

/**
 * A bot of a crew: one line that is its body. At work it writes the line again and again; `waiting` and `failed` stand
 * in its place, `done` only for a moment when it is news. At rest nothing moves.
 */
export function BotFigure({ look, size, busy = false, sign = null, pokeSignal = 0, className }: {
  look: BotLook; size: number; busy?: boolean; sign?: LogoSign | null; pokeSignal?: number; className?: string;
}) {
  const [shown, setShown] = useState({ sign, news: false });
  if (shown.sign !== sign) setShown({ sign, news: true });
  const { line, body, eyes } = BOT_FIGURES[look.shape], lead = Boolean(look.lead), width = size < WRITES_FROM ? 5.4 : 4;
  const { day, night } = inksOf(look.color), stays = sign === "waiting" || sign === "failed" ? sign : null, done = shown.news && sign === "done";
  return (
    <svg
      width={size} height={size} viewBox={BOT_BOX} fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"
      className={cn("zeno-bot shrink-0 select-none", className)} style={{ "--bot-day": day, "--bot-night": night } as CSSProperties}
    >
      {stays ? <Sign sign={stays} lead={lead} width={width} /> : (
        <g className={done ? "zeno-bot-returns" : undefined} strokeWidth={width}>
          {lead && <path d={body} fill="currentColor" stroke="none" opacity={busy ? 0.18 : 1} />}
          {busy && <path d={line} opacity={0.25} />}
          <path key={`${look.shape}-${pokeSignal}`} d={line} pathLength={1} className={busy ? "zeno-bot-works" : size >= WRITES_FROM || pokeSignal ? "zeno-bot-writes" : undefined} />
          <g stroke="none"><Eyes places={botEyes(0, eyes)} filled={lead && !busy} /></g>
        </g>
      )}
      {done && <Sign sign="done" lead={lead} width={width} className="zeno-bot-leaves" />}
    </svg>
  );
}
