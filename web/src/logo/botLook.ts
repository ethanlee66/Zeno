import { DRAWN_FORM, INK_COLORS, SKIN_COLORS, readDrawn, writeDrawn, type Drawn } from "./logoStyle.ts";
import type { SoftMaterial, SoftShape } from "./softBody.ts";
import { mix } from "./themeColors.ts";

/** A bot of a crew has the same soft body as Zeno, in a shape, a colour and a material of its own. What it looks like is kept as one short text, see `encodeBot`. */
export const BOT_SHAPES = ["bear", "plain", "cat", "sprout", "curl", "bunny", "drop"] as const satisfies readonly SoftShape[];
export type BotShape = (typeof BOT_SHAPES)[number];
export const BOT_MATERIALS = ["smooth", "fur", "metal", "slime"] as const satisfies readonly SoftMaterial[];
export type BotMaterial = (typeof BOT_MATERIALS)[number];
/** The colours offered at once; any other comes from the palette. */
export const BOT_COLORS = { amber: "#f29a0c", cobalt: "#2f74f5", rose: "#ee5488", emerald: "#0fa371", violet: "#7c5cf0", teal: "#0aa2b8" } as const;

export interface BotLook {
  shape: BotShape;
  /** `#rrggbb`. A lead stands on a tile of its colour and has a line like Zeno; a member has its colour itself, on a pale tile. */
  color: string;
  material: BotMaterial;
  lead?: boolean;
  /** Of a lead: the colours of its line and its body, `BOT_WHITE` unless chosen. */
  ink?: string; skin?: string;
  /** Of a lead: its own line; without it that of the standard logo. */
  drawn?: Drawn;
}
export const BOT_WHITE = { ink: INK_COLORS.white, skin: SKIN_COLORS.white } as const;

const hex = (color: string) => color.slice(1).toLowerCase();
/**
 * `b1-<shape>-<rrggbb>`, then as far as they are not the usual ones: the material, the colours of line and body together,
 * the line with the place of the body.
 */
export function encodeBot({ shape, color, material, ink = BOT_WHITE.ink, skin = BOT_WHITE.skin, drawn }: BotLook): string {
  const ownColors = hex(ink) !== hex(BOT_WHITE.ink) || hex(skin) !== hex(BOT_WHITE.skin);
  let text = `b1-${shape}-${hex(color)}`;
  if (drawn || ownColors || material !== "smooth") text += `-${material}`;
  if (drawn || ownColors) text += `-${hex(ink)}${hex(skin)}`;
  if (drawn) text += `-${writeDrawn(drawn)}`;
  return text;
}

const FORM = new RegExp(`^b1-([a-z]+)-([0-9a-f]{6})(?:-([a-z]+)(?:-([0-9a-f]{6})([0-9a-f]{6})(?:-${DRAWN_FORM})?)?)?$`);
/** null: not a bot's look, or one of a later version. */
export function decodeBot(text: string): BotLook | null {
  const [, shapeText, color, materialText = "smooth", ink, skin, drawnText] = FORM.exec(text) ?? [];
  const shape = BOT_SHAPES.find((s) => s === shapeText), material = BOT_MATERIALS.find((m) => m === materialText);
  const drawn = drawnText ? readDrawn(drawnText) : undefined;
  if (!shape || !material || drawn === null) return null;
  return { shape, color: `#${color}`, material, ...(ink && { ink: `#${ink}`, skin: `#${skin}` }), ...(drawn && { drawn }) };
}

const NIGHT = "#1b1c20";
/** The tile a member stands on, from its top left to its bottom right: pale by day, deep by night. */
export const memberTile = (color: string, night: boolean): [string, string, string] =>
  (night ? [0.6, 0.68, 0.76] : [0.88, 0.82, 0.75]).map((m) => mix(color, night ? NIGHT : "#ffffff", m)) as [string, string, string];
