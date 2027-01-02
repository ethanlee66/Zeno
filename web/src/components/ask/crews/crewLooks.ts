import { createContext, useContext } from "react";
import { BOT_COLORS, BOT_SHAPES, decodeBot, type BotLook } from "../../../logo/botLook";
import type { CrewRow } from "./crewRows";

const COLORS = Object.values(BOT_COLORS);

/** The same text always gives the same object, so what is drawn with it does not change for nothing. */
const kept = new Map<string, BotLook>();
/** What was chosen, or a shape and a colour that go with the id. */
function lookOf(id: string, text: string, lead: boolean): BotLook {
  const key = `${lead}|${id}|${text}`;
  let look = kept.get(key);
  if (!look) {
    const n = [...id].reduce((sum, c) => (sum * 31 + c.charCodeAt(0)) >>> 0, 7);
    look = { ...(decodeBot(text) ?? { shape: BOT_SHAPES[n % BOT_SHAPES.length]!, color: COLORS[Math.floor(n / BOT_SHAPES.length) % COLORS.length]!, material: "smooth" }), lead };
    kept.set(key, look);
  }
  return look;
}
export const memberLook = (id: string, logo = ""): BotLook => lookOf(id, logo, false);
export const leadLook = (id: string, logo = ""): BotLook => lookOf(id, logo, true);

/** One to start a new bot from: the shape and the colour the others have least. The backend does the same for a bot made without a look (`crews/looks.rs`). */
export function freshLook(others: BotLook[], lead: boolean): BotLook {
  const least = <T,>(list: readonly T[], count: (one: T) => number) => list.reduce((best, one) => (count(one) < count(best) ? one : best));
  const shape = least(BOT_SHAPES, (s) => others.filter((o) => o.shape === s).length);
  /** Another with both the same counts for more than any number with only the colour. */
  const weight = (o: BotLook) => (o.shape === shape ? others.length + 1 : 1);
  const color = least(COLORS, (c) => others.filter((o) => o.color === c).reduce((sum, o) => sum + weight(o), 0));
  return { shape, color, material: "smooth", lead };
}
export const leadLooks = (crews: Pick<CrewRow, "id" | "logo">[]): BotLook[] => crews.map((c) => leadLook(c.id, c.logo));

/** Who answers in the thread below, when that is not Zeno itself. `via`: who wrote the messages the owner did not; `own`: those that were the owner's after all. */
export interface Bot { look?: BotLook; via?: string; own?: string[] }
const BotContext = createContext<Bot>({});
export const BotProvider = BotContext.Provider;
export const useBot = (): Bot => useContext(BotContext);
