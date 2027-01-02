/** The line next to the bot: 72 points with a width each, in the logo's 100 × 100 square. No DOM. */

export const LINE_POINTS = 72;
export type Point = [x: number, y: number];
export interface Line {
  points: Point[]; widths: number[];
  /** From which to which share of its way the line passes in front of the bot. Only ready-made lines do. */
  front?: readonly [from: number, to: number];
}

const mix = (a: number, b: number, t: number) => a + (b - a) * t;

/** Puts `count` points at even distances along the way `points` describe. */
export function resample(points: Point[], count = LINE_POINTS): Point[] {
  const at = [0];
  for (let i = 1; i < points.length; i++) at.push(at[i - 1]! + Math.hypot(points[i]![0] - points[i - 1]![0], points[i]![1] - points[i - 1]![1]));
  const total = at[at.length - 1]!;
  let j = 0;
  return Array.from({ length: count }, (_, i): Point => {
    const target = (total * i) / (count - 1);
    while (j < at.length - 2 && at[j + 1]! < target) j++;
    const a = points[j]!, b = points[Math.min(j + 1, points.length - 1)]!, span = (at[j + 1] ?? 0) - at[j]!;
    const t = span > 0 ? Math.min(1, Math.max(0, (target - at[j]!) / span)) : 0;
    return [mix(a[0], b[0], t), mix(a[1], b[1], t)];
  });
}

/** Points along an SVG path of absolute `M`, `L` and `C` commands. */
export function pointsOfPath(d: string): Point[] {
  const out: Point[] = [];
  for (const [, cmd, args] of d.matchAll(/([MLC])([^MLC]*)/g)) {
    const n = args!.trim().split(/[\s,]+/).map(Number);
    const step = cmd === "C" ? 6 : 2;
    for (let i = 0; i + step <= n.length; i += step) {
      if (cmd !== "C") { out.push([n[i]!, n[i + 1]!]); continue; }
      const [x0, y0] = out[out.length - 1]!;
      const [x1, y1, x2, y2, x3, y3] = n.slice(i, i + 6) as [number, number, number, number, number, number];
      for (let k = 1; k <= 40; k++) {
        const t = k / 40, u = 1 - t;
        out.push([u * u * u * x0 + 3 * u * u * t * x1 + 3 * u * t * t * x2 + t * t * t * x3, u * u * u * y0 + 3 * u * u * t * y1 + 3 * u * t * t * y2 + t * t * t * y3]);
      }
    }
  }
  return resample(out);
}

const widthsOf = (width: number, tapered: boolean, count = LINE_POINTS): number[] =>
  Array.from({ length: count }, (_, i) => (tapered ? width * (0.18 + 0.95 * Math.sin(Math.PI * ((i / (count - 1)) * 0.94 + 0.03)) ** 0.6) : width));

/** `width`: the same all along, or what it is at each share of the way. */
export const lineOf = (d: string, width: number | ((share: number) => number), tapered = false): Line => ({
  points: pointsOfPath(d), widths: typeof width === "number" ? widthsOf(width, tapered) : Array.from({ length: LINE_POINTS }, (_, i) => width(i / (LINE_POINTS - 1))),
});

/** What the line stands for when it is not the owner's own line. */
export type LogoSign = "waiting" | "done" | "failed" | "asleep";
export interface Eyes { yaw: number; pitch: number; roll: number; happy?: number; closed?: number; worry?: number }
/** The line as a sign, and where the bot stands with it. */
export interface SignPose { line: Line; bot: { x: number; y: number; r: number }; eyes: Eyes; squash?: number }

export const SIGNS: Record<LogoSign, SignPose> = {
  waiting: { line: lineOf("M34 27C32 5 68 4 68 25C68 38 50 36 50 50", 8.4, true), bot: { x: 50, y: 76, r: 17.5 }, eyes: { yaw: 0, pitch: -0.12, roll: 0 } },
  done: { line: lineOf("M13 58L37 85L88 25", 8.4, true), bot: { x: 42, y: 36, r: 21.5 }, eyes: { yaw: 0.14, pitch: -0.1, roll: -0.16, happy: 1 } },
  failed: { line: lineOf("M50 9L50 46", 8.4, true), bot: { x: 50, y: 75, r: 17.5 }, eyes: { yaw: 0, pitch: 0.02, roll: 0, worry: 1 } },
  asleep: { line: lineOf("M66 15L85 15L66 37L85 37", 5.2), bot: { x: 42, y: 63, r: 25 }, eyes: { yaw: 0.1, pitch: 0.22, roll: -0.06, closed: 1 }, squash: 0.8 },
};

export const fixed = (v: number) => (Math.round(v * 100) / 100).toString();

/** The part of a line that passes in front of the bot; `less`: without this share of the line at both ends. */
export function frontOf(front: NonNullable<Line["front"]>, x: Float64Array, y: Float64Array, widths: Float64Array, less = 0): [Float64Array, Float64Array, Float64Array] {
  const last = x.length - 1, from = Math.round((front[0] + less) * last), to = Math.round((front[1] - less) * last) + 1;
  return [x.subarray(from, to), y.subarray(from, to), widths.subarray(from, to)];
}

/** The filled outline of a line. Ends and bends get a round joint, the rest is one strip. */
export function outlineOf(x: ArrayLike<number>, y: ArrayLike<number>, w: ArrayLike<number>, step = 1): string {
  const n = x.length, at: number[] = [];
  for (let i = 0; i < n; i += step) at.push(i);
  if (at[at.length - 1] !== n - 1) at.push(n - 1);
  const turn = (a: number, b: number, c: number) => {
    const d = Math.atan2(y[c]! - y[b]!, x[c]! - x[b]!) - Math.atan2(y[b]! - y[a]!, x[b]! - x[a]!);
    return Math.abs(Math.atan2(Math.sin(d), Math.cos(d)));
  };
  /** The two sides of the line at `i`, where it runs from `a` to `b`. */
  const sides = (i: number, a: number, b: number): [string, string] => {
    const dx = x[b]! - x[a]!, dy = y[b]! - y[a]!, k = w[i]! / 2 / (Math.hypot(dx, dy) || 1);
    return [`${fixed(x[i]! + dy * k)} ${fixed(y[i]! - dx * k)}`, `${fixed(x[i]! - dy * k)} ${fixed(y[i]! + dx * k)}`];
  };
  let d = "", edge: [string, string] | null = null;
  at.forEach((i, k) => {
    const before = at[k - 1] ?? i, after = at[k + 1] ?? i, r = w[i]! / 2;
    if (r < 0.12) { edge = null; return; }
    const last = k === at.length - 1 || w[after]! / 2 < 0.12, bend = Boolean(edge) && !last && turn(before, i, after) > 0.2;
    // On both sides of a bend the strip keeps its own direction: it then meets the joint without a step.
    const end = sides(i, before, bend ? i : after);
    if (edge) d += `M${edge[0]}L${end[0]}L${end[1]}L${edge[1]}Z`;
    if (!edge || last || bend) {
      const c = r * 0.5523, X = x[i]!, Y = y[i]!;
      const [a, b, t, m] = [fixed(X - r), fixed(X + r), fixed(Y - r), fixed(Y + r)];
      d += `M${a} ${fixed(Y)}C${a} ${fixed(Y - c)} ${fixed(X - c)} ${t} ${fixed(X)} ${t}C${fixed(X + c)} ${t} ${b} ${fixed(Y - c)} ${b} ${fixed(Y)}C${b} ${fixed(Y + c)} ${fixed(X + c)} ${m} ${fixed(X)} ${m}C${fixed(X - c)} ${m} ${a} ${fixed(Y + c)} ${a} ${fixed(Y)}Z`;
    }
    edge = bend ? sides(i, i, after) : end;
  });
  return d || "M0 0";
}

/** Turns what a hand drew (`speed`-dependent `press` per point) into a line: even, a little smoothed, centred and of a useful size. */
export function lineFromHand(raw: Array<{ x: number; y: number; press: number }>): Line {
  const press: Point[] = raw.map((p, i) => [i, p.press]);
  let points = resample(raw.map((p): Point => [p.x, p.y]));
  let widths = resample(press).map((p) => p[1]);
  for (let round = 0; round < 4; round++) {
    points = points.map((p, i) => (i && i < LINE_POINTS - 1 ? [(points[i - 1]![0] + 2 * p[0] + points[i + 1]![0]) / 4, (points[i - 1]![1] + 2 * p[1] + points[i + 1]![1]) / 4] : p));
    widths = widths.map((v, i) => (widths[Math.max(0, i - 1)]! + 2 * v + widths[Math.min(LINE_POINTS - 1, i + 1)]!) / 4);
  }
  return { points, widths: widths.map((v, i) => 7.6 * v * (0.35 + 0.65 * Math.sin(Math.PI * ((i / (LINE_POINTS - 1)) * 0.9 + 0.05)) ** 0.5)) };
}

export function centred(line: Line, smallest = 56, largest = 76): Line {
  const xs = line.points.map((p) => p[0]), ys = line.points.map((p) => p[1]);
  const [x0, x1, y0, y1] = [Math.min(...xs), Math.max(...xs), Math.min(...ys), Math.max(...ys)];
  const size = Math.max(x1 - x0, y1 - y0, 1), k = Math.min(largest, Math.max(smallest, size)) / size;
  return { ...line, points: line.points.map((p) => [50 + (p[0] - (x0 + x1) / 2) * k, 50 + (p[1] - (y0 + y1) / 2) * k]) };
}

/** How large the bot can be at a place without touching the line or the edge. */
export function roomAt(line: Line, x: number, y: number): number {
  let near = Math.min(x, y, 100 - x, 100 - y) - 7;
  line.points.forEach((p, i) => { near = Math.min(near, Math.hypot(p[0] - x, p[1] - y) - line.widths[i]! / 2 - 3.6); });
  return near;
}

export const BOT_SIZE = { min: 17, max: 27.5 };
export const botSize = (room: number) => Math.min(BOT_SIZE.max, Math.max(BOT_SIZE.min, room));

/** Where the bot stands best next to a new line: much room, not far from the middle. */
export function placeBot(line: Line): { x: number; y: number; r: number } {
  let best = { score: -Infinity, x: 50, y: 50, r: BOT_SIZE.min };
  for (let x = 22; x <= 78; x += 2) for (let y = 22; y <= 78; y += 2) {
    const room = Math.min(roomAt(line, x, y), BOT_SIZE.max), score = room - Math.hypot(x - 51, y - 49) * 0.12;
    if (score > best.score) best = { score, x, y, r: botSize(room) };
  }
  return { x: best.x, y: best.y, r: best.r };
}
