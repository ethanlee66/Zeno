import { createContext, useContext } from "react";
import { decodeLogo, LOGO_PRESETS, TILE_COLORS, type LogoStyle } from "../../../logo/logoStyle";
import type { CrewRow } from "./crewRows";

const DEFAULTS: Record<string, LogoStyle> = { backend: LOGO_PRESETS.surf, frontend: LOGO_PRESETS.heart, tester: LOGO_PRESETS.sprout };
const OTHERS = [LOGO_PRESETS.swing, LOGO_PRESETS.surf, LOGO_PRESETS.heart, LOGO_PRESETS.sprout, LOGO_PRESETS.mecha];
const LEADS = [TILE_COLORS.ink, "#b8741a", "#0e7490", "#7c4a2d", "#7b3f6b"].map((tile): LogoStyle => ({ ...LOGO_PRESETS.crescent, tile }));

/** A logo is drawn anew for every new object, so the same text always gives the same one. */
const decoded = new Map<string, LogoStyle | null>();
function lookOf(text: string): LogoStyle | null {
  if (!text) return null;
  let look = decoded.get(text);
  if (look === undefined) decoded.set(text, look = decodeLogo(text));
  return look;
}

/** The same one of `list` for the same id. */
const pick = <T,>(list: readonly T[], id: string): T => list[[...id].reduce((n, c) => (n * 31 + c.charCodeAt(0)) >>> 0, 0) % list.length]!;

/** A member's logo; until it gets one, a preset that goes with its id. */
export function memberLook(id: string, logo = ""): LogoStyle {
  return lookOf(logo) ?? DEFAULTS[id] ?? pick(OTHERS, id);
}
/** The lead's logo; until it gets one, Zeno's shape in a colour that goes with the crew's id, never Zeno's own. */
export const leadLook = (id: string, logo = ""): LogoStyle => lookOf(logo) ?? pick(LEADS, id);

/** One the others do not have yet, to start a new one from. */
export const freshMemberLook = (others: LogoStyle[]): LogoStyle => OTHERS.find((o) => !others.some((x) => x.line === o.line)) ?? OTHERS[others.length % OTHERS.length]!;
export const freshLeadLook = (crews: Pick<CrewRow, "id" | "logo">[]): LogoStyle => LEADS.find((o) => !crews.some((c) => leadLook(c.id, c.logo).tile === o.tile)) ?? LEADS[crews.length % LEADS.length]!;

/** Who answers in the thread below, when that is not Zeno itself. `via`: who wrote the messages the owner did not; `own`: those that were the owner's after all. */
export interface Bot { look?: LogoStyle; via?: string; own?: string[] }
const BotContext = createContext<Bot>({});
export const BotProvider = BotContext.Provider;
export const useBot = (): Bot => useContext(BotContext);
