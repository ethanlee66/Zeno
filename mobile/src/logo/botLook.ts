import { contrast, mix } from "./themeColors.ts";

/** A bot of a crew is one line in its own colour here; the console gives it a soft 3D body. What it looks like is kept as one short text. */
export const BOT_SHAPES = ["bear", "plain", "cat", "sprout", "curl", "bunny", "drop"] as const;
export type BotShape = (typeof BOT_SHAPES)[number];
/** The colours offered at once; any other comes from the palette. */
export const BOT_COLORS = { amber: "#f29a0c", cobalt: "#2f74f5", rose: "#ee5488", emerald: "#0fa371", violet: "#7c5cf0", teal: "#0aa2b8" } as const;

export interface BotLook {
  shape: BotShape;
  /** `#rrggbb`. */
  color: string;
  /** The body of a lead is filled, that of a member is not. */
  lead?: boolean;
}

/** `b1-<shape>-<rrggbb>`, and behind it what only the console draws: the material, other colours and a line of its own. null: not a bot's look, or one of a later version. */
export function decodeBot(text: string): BotLook | null {
  const [, shape, color] = /^b1-([a-z]+)-([0-9a-f]{6})(?:-[a-z0-9-]+)?$/.exec(text) ?? [];
  const known = BOT_SHAPES.find((s) => s === shape);
  return known ? { shape: known, color: `#${color}` } : null;
}

const NIGHT = "#1b1c20";
/** The colour as it is drawn by day and by night: a pale or a dark one moves until it can be seen. */
export function inksOf(color: string): { day: string; night: string } {
  let day = color, night = mix(color, "#ffffff", 0.38);
  while (contrast(day, "#ffffff") < 3) day = mix(day, "#000000", 0.06);
  while (contrast(night, NIGHT) < 4.5) night = mix(night, "#ffffff", 0.08);
  return { day, night };
}
