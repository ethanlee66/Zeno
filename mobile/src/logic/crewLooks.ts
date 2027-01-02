import { BOT_COLORS, BOT_SHAPES, decodeBot, type BotLook } from "../logo/botLook.ts";

const COLORS = Object.values(BOT_COLORS);

/** The same text always gives the same object, so what is drawn with it does not change for nothing. */
const kept = new Map<string, BotLook>();
/** What was chosen, or a shape and a colour that go with the id; the console picks the same (`crewLooks.ts`). */
function lookOf(id: string, text: string, lead: boolean): BotLook {
  const key = `${lead}|${id}|${text}`;
  let look = kept.get(key);
  if (!look) {
    const n = [...id].reduce((sum, c) => (sum * 31 + c.charCodeAt(0)) >>> 0, 7);
    look = { ...(decodeBot(text) ?? { shape: BOT_SHAPES[n % BOT_SHAPES.length]!, color: COLORS[Math.floor(n / BOT_SHAPES.length) % COLORS.length]! }), lead };
    kept.set(key, look);
  }
  return look;
}
export const memberLook = (id: string, logo = ""): BotLook => lookOf(id, logo, false);
export const leadLook = (id: string, logo = ""): BotLook => lookOf(id, logo, true);

/** At least as long as the path: the way along all its points. The phone's SVG has no `pathLength`, and a dash may be too long. */
export function lengthOf(path: string): number {
  const n = (path.match(/-?[\d.]+/g) ?? []).map(Number);
  let sum = 0;
  for (let i = 2; i + 1 < n.length; i += 2) sum += Math.hypot(n[i]! - n[i - 2]!, n[i + 1]! - n[i - 1]!);
  return sum;
}
