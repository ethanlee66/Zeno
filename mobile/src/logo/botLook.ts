import { contrast, mix } from "./themeColors.ts";

/** A bot of a crew is one line in its own colour. What it looks like is kept as one short text, see `encodeBot`. */
export const BOT_SHAPES = ["bear", "plain", "cat", "sprout", "curl", "bunny"] as const;
export type BotShape = (typeof BOT_SHAPES)[number];
/** The colours offered at once; any other comes from the palette. */
export const BOT_COLORS = { amber: "#c97a12", cobalt: "#2f6fd6", rose: "#d64f79", emerald: "#16825c", violet: "#6f4fd0", teal: "#0f7f94" } as const;

export interface BotLook {
  shape: BotShape;
  /** `#rrggbb`. */
  color: string;
  /** The body of a lead is filled, that of a member is not. */
  lead?: boolean;
}

export const encodeBot = ({ shape, color }: BotLook): string => `b1-${shape}-${color.slice(1).toLowerCase()}`;

/** null: not a bot's look, or one of a later version. */
export function decodeBot(text: string): BotLook | null {
  const [, shape, color] = /^b1-([a-z]+)-([0-9a-f]{6})$/.exec(text) ?? [];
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
