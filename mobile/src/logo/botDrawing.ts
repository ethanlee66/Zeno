import { eyePlace } from "./logoEyes.ts";
import type { LogoSign } from "./logoLine.ts";
import { DEFAULT_LOGO } from "./logoStyle.ts";
import { restingPose } from "./zenoLogoMotion.ts";
import type { BotShape } from "./botLook.ts";

/** The line of every bot, in the square `BOT_BOX` around the middle of its body. */
export const BOT_BOX = "-36 -41 72 77";

interface Figure {
  /** How the line is written, from the end of the tail. */
  line: string;
  /** The body alone, where the line has more to it. */
  body: string;
  /** How far below the middle the eyes sit. */
  eyes: number;
}
const TAIL = "M-34 30C-23 32-13 29-3 27", ROUND = "C-19 26-26 15-26 2C-26-13-15-23 0-23C15-23 26-13 26 2C26 16 15 27-3 27";
const figure = (rest: string, eyes: number, body = `M-3 27${rest}`): Figure => ({ line: TAIL + rest, body: `${body}Z`, eyes });

const CURLED = "C-19 26-26 15-26 2C-26-12-15-22-2-23C-8-30-3-39 6-38C14-37 14-27 7-27C3-27 3-32 7-32";
export const BOT_FIGURES: Record<BotShape, Figure> = {
  plain: figure(ROUND, 3),
  bear: figure("C-21 26-28 12-25-4C-31-10-32-22-23-25C-16-27-11-22-10-19Q0-23 10-19C11-22 16-27 23-25C32-22 31-10 25-4C29 14 18 27-3 27", 4),
  cat: figure("C-22 26-27 12-24-3L-25-29Q-24-34-20-31L-8-21Q0-23 8-21L20-31Q24-34 25-29L24-3C28 12 18 27-3 27", 4),
  sprout: figure("C-19 27-25 16-25 5C-25-9-14-19 0-19C14-19 25-9 25 5C25 18 14 27-3 27M0-19C0-26-1-29-3-31C-9-40-20-39-22-35C-18-28-9-27-3-31C0-39 12-41 18-36C14-29 4-27-3-31", 6, "M-3 27C-19 27-25 16-25 5C-25-9-14-19 0-19C14-19 25-9 25 5C25 18 14 27-3 27"),
  curl: figure(`${CURLED}M-2-23C15-23 26-12 26 2C26 16 15 27-3 27`, 4, "M-3 27C-19 26-26 15-26 2C-26-12-15-22-2-23C15-23 26-12 26 2C26 16 15 27-3 27"),
  bunny: figure("C-20 27-24 17-23 6C-22-2-18-8-14-12C-20-22-20-38-12-38C-5-38-4-24-4-16Q0-17 4-16C4-24 7-38 14-37C21-36 19-21 14-12C19-8 23-1 23 7C23 19 14 27-3 27", 8),
  drop: figure("C-19 26-26 17-26 5C-26-9-8-18-1-36Q0-38 1-36C8-18 26-9 26 5C26 17 15 27-3 27", 5),
};

/** What the line is written as when it has something to say, and the small body that stands next to it. */
export const BOT_SIGNS: Record<Exclude<LogoSign, "asleep">, { line: string; x: number; y: number; r: number }> = {
  waiting: { line: "M-15-20C-17-41 17-42 17-22C17-11 0-12 0-1", x: 0, y: 20, r: 14 },
  failed: { line: "M0-37L0-4", x: 0, y: 20, r: 14 },
  done: { line: "M-32 5L-11 30L33-26", x: -5, y: -14, r: 16 },
};

const { yaw, pitch, roll } = restingPose(DEFAULT_LOGO);
const fixed = (v: number) => Math.round(v * 100) / 100;
/** Zeno's own two slanted eyes, on a body of `grow` times the usual size at `x` `y`. */
export const botEyes = (x: number, y: number, grow = 0.92): string[] => ([-1, 1] as const).map((side) => {
  const e = eyePlace(side, { yaw, pitch, roll }), k = grow / 0.92;
  return `translate(${fixed(x + e.x * k)} ${fixed(y + e.y * k)}) rotate(${fixed(e.tilt)}) scale(${fixed(e.wide * grow)} ${fixed(grow)})`;
});
