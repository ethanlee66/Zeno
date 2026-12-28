import type { ZenoReactionKind } from "../configBus";
import { LINE_POINTS, SIGNS, type Eyes, type Line, type LogoSign, type Point } from "./logoLine";
import type { LogoStyle } from "./logoStyle";

/**
 * How the logo moves, without the DOM. `step` returns the pose and how long the caller may wait before the next one,
 * so a logo at rest costs no frames: each frame repaints an SVG with gradients and makes the window redraw.
 */

export interface LogoPose {
  yaw: number; pitch: number; roll: number; eyeL: number; eyeR: number; happy: number; closed: number; worry: number;
  /** The bot's place, size and stretch. */
  x: number; y: number; r: number; sx: number; sy: number;
  /** Degrees the line is turned by. */
  spin: number; glow: number;
  lineX: Float64Array; lineY: Float64Array; lineW: Float64Array;
}
export interface LogoInput {
  /** At work: the bot writes its line again and again. A sign goes first. */
  busy?: boolean;
  /** The signs `waiting` and `failed` are shown for a moment, then the owner's own line comes back. */
  brief?: boolean;
  /** Nothing moves by itself at rest: no blinking, no looking around. */
  quiet?: boolean;
  /** Falls asleep when nobody has touched the window for a while. */
  sleepy?: boolean;
  hovered: boolean;
  /** The window has focus. Without it the logo does not blink or look around. */
  focused: boolean;
  /** Where the pointer is from the logo's centre, each axis -1..1. Asked for only while the pointer is being followed. */
  pointer: () => { nx: number; ny: number } | null;
}
/** `wait`: 0 = next frame, otherwise milliseconds until something is due, Infinity = nothing until an event. */
export interface LogoStep { pose: LogoPose; wait: number }

export const clamp = (v: number, lo: number, hi: number) => (v < lo ? lo : v > hi ? hi : v);

interface Spring { val: number; vel: number; target: number; k: number; d: number }
const spring = (val: number, k: number, d: number): Spring => ({ val, vel: 0, target: val, k, d });
function stepSpring(s: Spring, dt: number) {
  s.vel += ((s.target - s.val) * s.k - s.vel * s.d) * dt;
  s.val += s.vel * dt;
  if (Math.abs(s.target - s.val) < 0.003 && Math.abs(s.vel) < 0.03) { s.val = s.target; s.vel = 0; }
}
const atRest = (s: Spring) => s.vel === 0 && s.val === s.target;

const REST = { yaw: 0.44, pitch: -0.24, roll: -0.34 };
const REST_GLOW = 0.42;
const GLANCES = [{ yaw: 0.58, pitch: -0.02, roll: -0.24 }, { yaw: 0.14, pitch: 0.24, roll: -0.1 }, { yaw: -0.24, pitch: -0.18, roll: 0.16 }, { yaw: 0.46, pitch: -0.26, roll: -0.34 }];
const POKE_ORDER: ZenoReactionKind[] = ["happy_orbit", "wink", "curious"];
const REACTION_SECONDS: Record<ZenoReactionKind, number> = { happy_orbit: 1.15, wink: 0.56, curious: 0.92 };
const FOLLOW_SECONDS = 8;
/** Work can go on for hours, so the logo then draws at about 30 fps, and 12 while another app is in use. */
const BUSY_WAIT_MS = 28, BUSY_WAIT_BACKGROUND_MS = 74;
const DONE_SECONDS = 2.2, BRIEF_SECONDS = 6, SLEEP_AFTER_SECONDS = 600;
/** One time of writing the line, and the way back to its start. */
const WRITE_SECONDS = 1.7, RETURN_SECONDS = 0.5;
const WAVE_SECONDS = 1.3;

const pointAt = ({ points }: Line, share: number): Point => points[Math.round(clamp(share, 0, 1) * (points.length - 1))]!;

/** The pose a logo rests in, for pictures and for logos that never move. */
export function restingPose({ line, bot }: Pick<LogoStyle, "line" | "bot">, shownSign: LogoSign | null = null): LogoPose {
  const sign = shownSign && SIGNS[shownSign], shown = sign?.line ?? line, at = sign?.bot ?? bot, eyes: Eyes = sign?.eyes ?? REST, squash = sign?.squash ?? 1;
  return {
    yaw: eyes.yaw, pitch: eyes.pitch, roll: eyes.roll, eyeL: 1, eyeR: 1, happy: eyes.happy ?? 0, closed: eyes.closed ?? 0, worry: eyes.worry ?? 0,
    x: at.x, y: at.y + (1 - squash) * at.r, r: at.r, sx: 1 / Math.sqrt(squash), sy: squash, spin: 0, glow: REST_GLOW,
    lineX: Float64Array.from(shown.points, (p) => p[0]), lineY: Float64Array.from(shown.points, (p) => p[1]), lineW: Float64Array.from(shown.widths),
  };
}

export function createLogoMotion(startMs: number, style: Pick<LogoStyle, "line" | "bot">, startSign: LogoSign | null = null, random: () => number = Math.random) {
  const start = restingPose(style, startSign === "done" ? null : startSign);
  const sp = {
    yaw: spring(start.yaw, 150, 18), pitch: spring(start.pitch, 150, 18), roll: spring(start.roll, 110, 16),
    x: spring(start.x, 200, 17), y: spring(start.y, 200, 16), r: spring(start.r, 190, 19), sx: spring(start.sx, 170, 14), sy: spring(start.sy, 170, 14),
    eyeL: spring(1, 420, 26), eyeR: spring(1, 420, 26), happy: spring(start.happy, 220, 21), closed: spring(start.closed, 90, 18), worry: spring(start.worry, 160, 18),
    glow: spring(REST_GLOW, 45, 10), spin: spring(0, 52, 11),
  };
  const springs = Object.values(sp);
  const { lineX, lineY, lineW } = start;
  const speedX = new Float64Array(LINE_POINTS), speedY = new Float64Array(LINE_POINTS);

  let own = style, drawing: { line: Line; tip: Point } | null = null;
  let lastMs = startMs, elapsed = 0;
  let nextBlinkAt = 2.8 + random() * 2.5, blinkingSince = -1, doubleBlink = false, winkUntil = -1;
  let nextGlanceAt = 5 + random() * 3.5, glanceEndAt = 0, glance = GLANCES[0]!;
  let reaction: ZenoReactionKind | null = null, reactionAt = 0, reactionCycle = 0, wasHovered = false;
  let followUntil = -1, waveAt = -Infinity, touchedAt = 0;
  // A sign that is there from the start is no news: it stands still, or is not shown at all when it is a brief one.
  let sign = startSign, signAt = -Infinity, shown: LogoSign | "busy" | null = startSign === "done" ? null : startSign;
  let morphAt = -Infinity, busySince = 0;

  /** What to show now, and when that ends by itself. */
  function showing({ busy, brief, sleepy }: LogoInput): { now: LogoSign | "busy" | null; until: number } {
    if (sign) {
      if (sign !== "done" && !brief) return { now: sign, until: Infinity };
      const until = signAt + (sign === "done" ? DONE_SECONDS : BRIEF_SECONDS);
      if (elapsed < until) return { now: sign, until };
    }
    if (busy) { touchedAt = elapsed; return { now: "busy", until: Infinity }; }
    if (!sleepy) return { now: null, until: Infinity };
    const sleepAt = Math.max(touchedAt, Number.isFinite(signAt) ? signAt : 0) + SLEEP_AFTER_SECONDS;
    return elapsed >= sleepAt ? { now: "asleep", until: Infinity } : { now: null, until: sleepAt };
  }
  /** Eyes towards a place in the logo's square. */
  const towards = ([x, y]: Point): Eyes => ({ yaw: clamp((x - sp.x.val) / 60, -0.62, 0.62), pitch: clamp((y - sp.y.val) / 75, -0.44, 0.44), roll: clamp((sp.x.val - x) / 260, -0.2, 0.2) });

  /** Moves the line towards `points`; returns whether it still moves. */
  function stepLine(points: Point[], widthAt: (i: number) => number, dt: number, quick: boolean): boolean {
    let moving = false;
    const since = elapsed - morphAt;
    for (let i = 0; i < LINE_POINTS; i++) {
      // The start of the line leads and the rest follows, as when a rope is pulled.
      const k = 185 * clamp((since - i * 0.003) / 0.16, 0, 1), [tx, ty] = points[i]!, tw = widthAt(i);
      for (let n = 0; n < 2; n++) {
        speedX[i]! += ((tx - lineX[i]!) * k - speedX[i]! * 19) * dt * 0.5; lineX[i]! += speedX[i]! * dt * 0.5;
        speedY[i]! += ((ty - lineY[i]!) * k - speedY[i]! * 19) * dt * 0.5; lineY[i]! += speedY[i]! * dt * 0.5;
      }
      lineW[i]! += (tw - lineW[i]!) * (1 - Math.exp(-dt * (quick ? 22 : 11)));
      if (Math.abs(tx - lineX[i]!) + Math.abs(ty - lineY[i]!) < 0.02 && Math.abs(speedX[i]!) + Math.abs(speedY[i]!) < 0.2) { lineX[i] = tx; lineY[i] = ty; speedX[i] = speedY[i] = 0; } else moving = true;
      if (Math.abs(tw - lineW[i]!) < 0.02) lineW[i] = tw; else moving = true;
    }
    return moving;
  }

  return {
    poke(forced?: ZenoReactionKind) {
      reaction = forced ?? POKE_ORDER[reactionCycle++ % POKE_ORDER.length]!; reactionAt = waveAt = touchedAt = elapsed;
      sp.sx.vel += 2.4; sp.sy.vel -= 2.2;
      if (reaction === "happy_orbit") { sp.y.vel -= 60; sp.spin.target += 360; waveAt = -Infinity; } else sp.y.vel -= 34;
    },
    /** Someone is at the window. */
    touched(nowMs: number) { touchedAt = (nowMs - startMs) / 1000; },
    pointerMoved(nowMs: number) { touchedAt = (nowMs - startMs) / 1000; followUntil = touchedAt + FOLLOW_SECONDS; },
    pointerLeft() { followUntil = -1; },
    setSign(next: LogoSign | null, nowMs: number) {
      if (next === sign) return;
      sign = next; signAt = (nowMs - startMs) / 1000;
    },
    /** The line and the bot's place are now these; the logo changes over. */
    setStyle(next: Pick<LogoStyle, "line" | "bot">) {
      if (own !== next) { own = next; morphAt = elapsed; }
    },
    /** The line while a hand draws it; the bot makes room and watches the tip. null: the hand let go. */
    draw(next: { line: Line; tip: Point } | null) {
      drawing = next;
      if (next) morphAt = -Infinity;
    },

    step(nowMs: number, input: LogoInput): LogoStep {
      const { quiet = false, hovered, focused, pointer } = input;
      // Timers follow the clock, movement does not jump after a pause.
      const dt = clamp((nowMs - lastMs) / 1000, 0.001, 0.05);
      lastMs = nowMs; elapsed = (nowMs - startMs) / 1000;
      const { now: current, until } = showing(input);
      if (current !== shown) { shown = current; morphAt = elapsed; if (current === "busy") busySince = elapsed; }
      const as = current && current !== "busy" ? SIGNS[current] : null, idle = !current && !drawing;

      if (hovered && !wasHovered && idle && !reaction) { sp.sx.vel += 1.4; sp.sy.vel -= 1.2; sp.y.vel -= 24; winkUntil = elapsed + 0.24; waveAt = elapsed; }
      wasHovered = hovered;

      let eyes: Eyes = as?.eyes ?? REST, eyeL = 1, eyeR = 1, scale = hovered ? 1.04 : 1;
      let { x, y, r } = as?.bot ?? own.bot, { points } = as?.line ?? own.line;
      const { widths } = as?.line ?? own.line;
      let widthAt = (i: number) => widths[i]!, playing = false;

      const at = idle && elapsed < followUntil && !reaction ? pointer() : null;
      if (at) {
        eyes = { yaw: clamp(at.nx * 0.68, -0.66, 0.68), pitch: clamp(at.ny * 0.46, -0.44, 0.46), roll: clamp(-at.nx * 0.14 + at.nx * at.ny * 0.14, -0.24, 0.24) };
        x += at.nx * 2.8; y += at.ny * 2.6;
      } else if (idle && !reaction && !quiet) {
        if (focused && elapsed >= nextGlanceAt) { glance = GLANCES[Math.floor(random() * GLANCES.length)]!; glanceEndAt = elapsed + 1.3 + random() * 1.1; nextGlanceAt = glanceEndAt + 4.2 + random() * 4.5; }
        if (elapsed < glanceEndAt) eyes = glance;
      }

      if (current === "busy" && !drawing) {
        const round = (elapsed - busySince) % (WRITE_SECONDS + RETURN_SECONDS);
        const t = clamp(round / WRITE_SECONDS, 0, 1), written = t < 0.5 ? 2 * t * t : 1 - 2 * (1 - t) * (1 - t), returning = t >= 1;
        eyes = towards(pointAt(own.line, returning ? 0 : written));
        y += Math.sin(elapsed * 3) * 0.8;
        widthAt = (i) => {
          const s = i / (LINE_POINTS - 1);
          return s > written ? widths[i]! * 0.22 : widths[i]! * (returning ? 1 : 1 + 0.35 * Math.exp(-(((written - s) / 0.1) ** 2)));
        };
      } else if (current === "waiting" && elapsed - signAt > 0.5 && elapsed - signAt < 3.4) {
        y -= Math.abs(Math.sin((elapsed - signAt - 0.5) * 5.4)) * 6; playing = true;
      } else if (current === "failed" && elapsed - signAt < 1.1) {
        x += Math.sin((elapsed - signAt) * 34) * 2.6 * (1.1 - (elapsed - signAt)); playing = true;
      }

      if (reaction) {
        const age = elapsed - reactionAt;
        if (idle && reaction === "wink") { eyes = { yaw: 0.24, pitch: -0.1, roll: -0.18 }; scale = 1.05; if (age < 0.34) { eyeL = 1.04; eyeR = 0.08; } }
        else if (idle && reaction === "happy_orbit") { eyes = { yaw: 0.18, pitch: -0.12, roll: -0.2, happy: age < 0.92 ? 1 : 0 }; scale = 1.06; }
        else if (idle) { eyes = age < 0.42 ? { yaw: -0.45, pitch: -0.1, roll: 0.2 } : { yaw: 0.56, pitch: -0.18, roll: -0.32 }; if (age > 0.55 && age < 0.67) eyeL = eyeR = 0.08; }
        if (age > REACTION_SECONDS[reaction]) reaction = null;
      } else if (elapsed < winkUntil) eyeR = 0.08;
      else if (blinkingSince >= 0) {
        const age = elapsed - blinkingSince;
        if (age < 0.105 || (doubleBlink && age >= 0.21 && age < 0.31)) eyeL = eyeR = 0.08;
        else if (!doubleBlink || age >= 0.31) { blinkingSince = -1; nextBlinkAt = elapsed + 2.9 + random() * 3.4; }
      } else if (!quiet && focused && current !== "asleep" && current !== "done" && elapsed >= nextBlinkAt) { blinkingSince = elapsed; doubleBlink = random() < 0.24; eyeL = eyeR = 0.08; }

      const wave = (elapsed - waveAt) / 1.05;
      if (idle && elapsed - waveAt < WAVE_SECONDS) {
        points = points.map(([px, py], i): Point => {
          const a = points[Math.max(0, i - 1)]!, b = points[Math.min(LINE_POINTS - 1, i + 1)]!, l = Math.hypot(b[0] - a[0], b[1] - a[1]) || 1;
          const lift = 3.4 * Math.exp(-(((i / (LINE_POINTS - 1) - wave) / 0.12) ** 2));
          return [px - ((b[1] - a[1]) / l) * lift, py + ((b[0] - a[0]) / l) * lift];
        });
        playing = true;
      }

      if (drawing) {
        const { line, tip } = drawing;
        eyes = towards(tip); r = 13;
        [x, y] = ([[18, 18], [82, 18], [18, 82], [82, 82]] as Point[]).map((c) => [c, Math.min(...line.points.map((p) => Math.hypot(p[0] - c[0], p[1] - c[1])))] as const).sort((a, b) => b[1] - a[1])[0]![0];
        line.points.forEach((p, i) => { [lineX[i], lineY[i]] = p; lineW[i] = line.widths[i]!; speedX[i] = speedY[i] = 0; });
      }

      const squash = drawing ? 1 : as?.squash ?? 1;
      sp.yaw.target = eyes.yaw; sp.pitch.target = eyes.pitch; sp.roll.target = eyes.roll; sp.eyeL.target = eyeL; sp.eyeR.target = eyeR;
      sp.happy.target = eyes.happy ?? 0; sp.closed.target = eyes.closed ?? 0; sp.worry.target = eyes.worry ?? 0;
      sp.x.target = x; sp.y.target = y + (1 - squash) * r; sp.r.target = r; sp.sx.target = scale / Math.sqrt(squash); sp.sy.target = scale * squash;
      sp.glow.target = current === "busy" ? 0.58 : hovered || reaction ? 0.62 : REST_GLOW;
      for (let n = 0; n < 2; n++) for (const s of springs) stepSpring(s, dt / 2);
      if (atRest(sp.spin)) sp.spin.val = sp.spin.target = 0;
      const lineMoves = !drawing && stepLine(points, widthAt, dt, current === "busy");

      const pose: LogoPose = {
        yaw: sp.yaw.val, pitch: sp.pitch.val, roll: sp.roll.val, eyeL: clamp(sp.eyeL.val, 0.06, 1.15), eyeR: clamp(sp.eyeR.val, 0.06, 1.15),
        happy: clamp(sp.happy.val, 0, 1), closed: clamp(sp.closed.val, 0, 1), worry: sp.worry.val, x: sp.x.val, y: sp.y.val, r: sp.r.val, sx: sp.sx.val, sy: sp.sy.val,
        spin: sp.spin.val, glow: clamp(sp.glow.val, 0.2, 0.85), lineX, lineY, lineW,
      };

      if (reaction || playing || blinkingSince >= 0 || elapsed < winkUntil || drawing) return { pose, wait: 0 };
      if (current === "busy") return { pose, wait: focused ? BUSY_WAIT_MS : BUSY_WAIT_BACKGROUND_MS };
      if (lineMoves || !springs.every(atRest)) return { pose, wait: 0 };
      // At rest: sleep until the next blink or glance, or until a glance, a sign or following the pointer ends.
      const due = [until];
      if (focused && !quiet && current !== "asleep") { due.push(nextBlinkAt); if (idle && !at) due.push(nextGlanceAt); }
      if (elapsed < glanceEndAt && idle) due.push(glanceEndAt);
      if (at) due.push(followUntil);
      return { pose, wait: Math.max(0, (Math.min(...due) - elapsed) * 1000) };
    },
  };
}
export type LogoMotion = ReturnType<typeof createLogoMotion>;
