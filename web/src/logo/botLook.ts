import { mix } from "./themeColors.ts";
import type { SoftMaterial, SoftShape } from "./softBody.ts";

/** A bot of a crew has the same soft body as Zeno, in a shape, a colour and a material of its own. What it looks like is kept as one short text, see `encodeBot`. */
export const BOT_SHAPES = ["bear", "plain", "cat", "sprout", "curl", "bunny", "drop"] as const satisfies readonly SoftShape[];
export type BotShape = (typeof BOT_SHAPES)[number];
export const BOT_MATERIALS = ["smooth", "fur", "metal", "slime"] as const satisfies readonly SoftMaterial[];
export type BotMaterial = (typeof BOT_MATERIALS)[number];
/** The colours offered at once; any other comes from the palette. */
export const BOT_COLORS = { amber: "#f29a0c", cobalt: "#2f74f5", rose: "#ee5488", emerald: "#0fa371", violet: "#7c5cf0", teal: "#0aa2b8" } as const;

export interface BotLook {
  shape: BotShape;
  /** `#rrggbb`. */
  color: string;
  material: BotMaterial;
  /** A lead is white on a tile of its colour and has a line like Zeno; a member has its colour itself, on a pale tile. */
  lead?: boolean;
}

/** `b1-<shape>-<rrggbb>`, and the material behind it unless that is the usual one. */
export const encodeBot = ({ shape, color, material }: BotLook): string => `b1-${shape}-${color.slice(1).toLowerCase()}${material === "smooth" ? "" : `-${material}`}`;

/** null: not a bot's look, or one of a later version. */
export function decodeBot(text: string): BotLook | null {
  const [, shapeText, color, materialText = "smooth"] = /^b1-([a-z]+)-([0-9a-f]{6})(?:-([a-z]+))?$/.exec(text) ?? [];
  const shape = BOT_SHAPES.find((s) => s === shapeText), material = BOT_MATERIALS.find((m) => m === materialText);
  return shape && material ? { shape, color: `#${color}`, material } : null;
}

const NIGHT = "#1b1c20";
/** The tile a member stands on, from its top left to its bottom right: pale by day, deep by night. */
export const memberTile = (color: string, night: boolean): [string, string, string] =>
  (night ? [0.6, 0.68, 0.76] : [0.88, 0.82, 0.75]).map((m) => mix(color, night ? NIGHT : "#ffffff", m)) as [string, string, string];
