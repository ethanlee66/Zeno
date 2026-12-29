import { fixed } from "./logoLine.ts";

/** Fur as filled, curved hairs. The same hairs every time: a logo must not flicker when it is drawn again. */

function randomFrom(seed: number) {
  let a = seed;
  return () => {
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/** From (x, y) along `angle`, bent by `bend`, thin at its end. */
function hair(x: number, y: number, angle: number, length: number, width: number, bend: number): string {
  const nx = -Math.sin(angle) * width, ny = Math.cos(angle) * width;
  const mx = x + Math.cos(angle) * length * 0.55, my = y + Math.sin(angle) * length * 0.55;
  const tip = `${fixed(x + Math.cos(angle + bend) * length)} ${fixed(y + Math.sin(angle + bend) * length)}`;
  return `M${fixed(x - nx)} ${fixed(y - ny)}Q${fixed(mx - nx * 0.7)} ${fixed(my - ny * 0.7)} ${tip}Q${fixed(mx + nx * 0.7)} ${fixed(my + ny * 0.7)} ${fixed(x + nx)} ${fixed(y + ny)}Z`;
}

// Neighbours lean the same way: that makes tufts, without it the bot looks like a hedgehog.
const lean = (a: number) => 0.34 * Math.sin(a * 3 + 0.6) + 0.26 * Math.sin(a * 7 + 2) + 0.16 * Math.sin(a * 13 + 1);
const tuft = (a: number) => 1 + 0.16 * Math.sin(a * 5 + 1) + 0.12 * Math.sin(a * 11 + 0.4);

function rim(radius: number, count: number, length: number, width: number, seed: number): string {
  const random = randomFrom(seed);
  let d = "";
  for (let i = 0; i < count; i++) {
    const a = ((i + random()) / count) * Math.PI * 2, from = radius - 1.6 - random() * 2.4;
    const out = length * tuft(a) * (0.55 + random() * 0.6) + radius - from;
    d += hair(Math.cos(a) * from, Math.sin(a) * from, a + lean(a) * 0.8 + (random() - 0.5) * 0.5, out, width * (0.7 + random() * 0.6), lean(a + 0.3) * 1.3 + (random() - 0.5) * 0.5);
  }
  return d;
}

function coat(radius: number, count: number, length: number, width: number, seed: number): string {
  const random = randomFrom(seed);
  let d = "";
  for (let i = 0; i < count; i++) {
    const q = Math.sqrt(0.06 + 0.94 * random()) * radius * 0.98, a = random() * Math.PI * 2;
    const x = Math.cos(a) * q, y = Math.sin(a) * q, away = Math.atan2(y + 9, x - 2);
    d += hair(x, y, away + lean(away + q * 0.08) * 1.1 + (random() - 0.5) * 0.4, length * (0.6 + random() * 0.7) * (0.45 + (0.55 * q) / radius), width, lean(away) * 1.4 + (random() - 0.5) * 0.4);
  }
  return d;
}

export interface Fur { radius: number; under: string; edge: string; shade: string; light: string }

/** The bot's body is 27.5 wide at the middle; with fur it is smaller and the hairs make up for it. */
export const BODY = 27.5;
let fine: Fur | null = null, coarse: Fur | null = null;
/** `coarse`: for small logos, where single hairs would only blur. */
export function furOf(detail: "fine" | "coarse"): Fur {
  if (detail === "coarse") return (coarse ??= { radius: 24.6, under: "", edge: rim(24.6, 84, 5, 1.15, 3), shade: "", light: "" });
  const radius = 24;
  return (fine ??= {
    radius, under: rim(radius, 260, 6.2, 0.42, 11), edge: rim(radius, 420, 5.4, 0.42, 3),
    shade: coat(radius, 460, 6.5, 0.26, 7), light: coat(radius, 460, 6.5, 0.26, 9),
  });
}

const LINE_HAIRS = 8;
const lineHairs = (() => {
  const random = randomFrom(5);
  return Array.from({ length: 72 * LINE_HAIRS * 2 }, () => [random() - 0.5, random() - 0.5, 1.15 + random() * 0.75, 0.5 + random() * 0.8, (random() - 0.5) * 0.5] as const);
})();
/** Short fur on the line, like a pipe cleaner. */
export function lineFur(x: ArrayLike<number>, y: ArrayLike<number>, w: ArrayLike<number>): string {
  const n = x.length;
  let d = "", k = 0;
  for (let i = 0; i < n; i++) {
    const a = Math.max(0, i - 1), b = Math.min(n - 1, i + 1), along = Math.atan2(y[b]! - y[a]!, x[b]! - x[a]!);
    for (let j = 0; j < LINE_HAIRS * 2; j++) {
      const [dx, dy, turn, long, bend] = lineHairs[k++ % lineHairs.length]!;
      if (w[i]! < 1.6) continue;
      d += hair(x[i]! + dx * 1.2, y[i]! + dy * 1.2, along + (j % 2 ? turn : -turn), w[i]! / 2 + 1.9 * long, 0.24, bend);
    }
  }
  return d;
}
