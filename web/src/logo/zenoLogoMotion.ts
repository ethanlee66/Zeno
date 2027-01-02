import type { ZenoReactionKind } from "../configBus";
import { FACES, faceOfSign, type LogoFace } from "./logoFaces.ts";
import { LINE_POINTS, SIGNS, type Eyes, type Line, type LogoSign, type Point } from "./logoLine.ts";
import type { LogoMaterial, LogoPersonality, LogoStyle } from "./logoStyle.ts";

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
  /** Specular glint sweep (0 = idle, 0..1 = active sweep). */
  glint: number;
  /** Mecha suit-up layers: 0 = locked, 1 = open/retracted. */
  armorShell: number; armorFace: number; armorFlash: number; visorPower: number;
  /** The face it has on, how far its eyes are open, how far the sunglasses came down, and for how many seconds it has it. */
  face: LogoFace | null; faceOpen: number; faceDrop: number; faceAge: number;
  lineX: Float64Array; lineY: Float64Array; lineW: Float64Array;
}
export interface LogoInput {
  /** At work: the bot writes its line again and again. A sign goes first. */
  busy?: boolean;
  /** The signs `waiting` and `failed` are shown for a moment, then the owner's own line comes back. */
  brief?: boolean;
  /** Nothing moves by itself at rest: no blinking, no looking around. */
  quiet?: boolean;
  /** News is also shown as a face, for a moment: `instead` of its sign, or `after` it. Without this there are only signs. */
  faces?: "instead" | "after";
  /** Too small for a face on the usual body: the bot grows while it has one, and the line makes room. */
  small?: boolean;
  /** Falls asleep when nobody has touched the window for a while. */
  sleepy?: boolean;
  /** Runs occasional personality idle quirks (only for primary brand/studio logos so per-message icons stay idle). */
  expressive?: boolean;
  /** Mecha faceplate held open to reveal Zeno inside the helmet. */
  visorOpen?: boolean;
  hovered: boolean;
  /** The window has focus. Without it the logo does not blink or look around. */
  focused: boolean;
  /** Where the pointer is from the logo's centre, each axis -1..1. Asked for only while the pointer is being followed. */
  pointer: () => { nx: number; ny: number } | null;
}
/** `wait`: 0 = next frame, otherwise milliseconds until something is due, Infinity = nothing until an event. */
export interface LogoStep { pose: LogoPose; wait: number }

export type MotionStyle = Pick<LogoStyle, "line" | "bot"> & Partial<Pick<LogoStyle, "material" | "personality">>;

export const clamp = (v: number, lo: number, hi: number) => (v < lo ? lo : v > hi ? hi : v);

interface Spring { val: number; vel: number; target: number; k: number; d: number }
const spring = (val: number, k: number, d: number): Spring => ({ val, vel: 0, target: val, k, d });
function stepSpring(s: Spring, dt: number) {
  s.vel += ((s.target - s.val) * s.k - s.vel * s.d) * dt;
  s.val += s.vel * dt;
  if (Math.abs(s.target - s.val) < 0.003 && Math.abs(s.vel) < 0.03) { s.val = s.target; s.vel = 0; }
}
const atRest = (s: Spring) => s.vel === 0 && s.val === s.target;

const MATERIAL_PHYS: Record<LogoMaterial, { sqK: number; sqD: number; jiggle: number }> = {
  fur: { sqK: 1, sqD: 1, jiggle: 1 },
  smooth: { sqK: 1.05, sqD: 1.05, jiggle: 0.92 },
  metal: { sqK: 1.38, sqD: 1.25, jiggle: 0.42 },
  slime: { sqK: 0.78, sqD: 0.56, jiggle: 1.55 },
  mecha: { sqK: 1.52, sqD: 1.3, jiggle: 0.4 },
};

interface PersonalityProfile {
  rest: Eyes & { lid: number };
  glances: readonly Eyes[];
  springs: { eyeK: number; eyeD: number; posK: number; posD: number; sqK: number; sqD: number; lidK: number; lidD: number; spinK: number; spinD: number };
  blinkEvery: readonly [number, number]; blinkDur: number; doubleBlinkChance: number;
  glanceEvery: readonly [number, number]; glanceHold: readonly [number, number];
  followGain: { yaw: number; pitch: number; dx: number; dy: number };
  writeSec: number;
}

const PROFILES: Record<LogoPersonality, PersonalityProfile> = {
  classic: {
    rest: { yaw: 0.44, pitch: -0.24, roll: -0.34, lid: 1 },
    glances: [{ yaw: 0.58, pitch: -0.02, roll: -0.24 }, { yaw: 0.14, pitch: 0.24, roll: -0.1 }, { yaw: -0.24, pitch: -0.18, roll: 0.16 }, { yaw: 0.46, pitch: -0.26, roll: -0.34 }],
    springs: { eyeK: 150, eyeD: 18, posK: 200, posD: 16.5, sqK: 170, sqD: 14, lidK: 420, lidD: 26, spinK: 52, spinD: 11 },
    blinkEvery: [2.9, 3.4], blinkDur: 0.105, doubleBlinkChance: 0.24,
    glanceEvery: [4.2, 4.5], glanceHold: [1.3, 1.1],
    followGain: { yaw: 0.68, pitch: 0.46, dx: 2.8, dy: 2.6 },
    writeSec: 1.7,
  },
  lively: {
    rest: { yaw: 0.34, pitch: -0.26, roll: -0.24, lid: 1.02 },
    glances: [{ yaw: 0.66, pitch: -0.14, roll: -0.3 }, { yaw: -0.52, pitch: -0.22, roll: 0.28 }, { yaw: 0.24, pitch: 0.24, roll: -0.14 }, { yaw: -0.34, pitch: 0.1, roll: 0.22 }],
    springs: { eyeK: 235, eyeD: 15, posK: 265, posD: 12.5, sqK: 215, sqD: 10.2, lidK: 520, lidD: 24, spinK: 68, spinD: 10 },
    blinkEvery: [2.4, 2.8], blinkDur: 0.09, doubleBlinkChance: 0.44,
    glanceEvery: [3.4, 3.6], glanceHold: [0.95, 0.7],
    followGain: { yaw: 0.76, pitch: 0.52, dx: 5.2, dy: 4.5 },
    writeSec: 1.35,
  },
  quiet: {
    rest: { yaw: 0.18, pitch: -0.08, roll: -0.1, lid: 0.92 },
    glances: [{ yaw: 0.32, pitch: -0.04, roll: -0.12 }, { yaw: 0.04, pitch: 0.14, roll: -0.05 }, { yaw: -0.14, pitch: -0.06, roll: 0.08 }],
    springs: { eyeK: 76, eyeD: 18, posK: 96, posD: 20, sqK: 105, sqD: 19, lidK: 210, lidD: 24, spinK: 30, spinD: 11 },
    blinkEvery: [4.6, 3.8], blinkDur: 0.175, doubleBlinkChance: 0.08,
    glanceEvery: [6.2, 4.8], glanceHold: [2.1, 1.3],
    followGain: { yaw: 0.45, pitch: 0.32, dx: 1.1, dy: 1 },
    writeSec: 2.3,
  },
  tsundere: {
    rest: { yaw: -0.32, pitch: -0.18, roll: 0.2, lid: 0.9 },
    glances: [{ yaw: -0.56, pitch: -0.22, roll: 0.26 }, { yaw: 0.42, pitch: -0.06, roll: -0.14 }, { yaw: -0.42, pitch: 0.08, roll: 0.22 }],
    springs: { eyeK: 215, eyeD: 19, posK: 230, posD: 16, sqK: 205, sqD: 13.5, lidK: 480, lidD: 26, spinK: 62, spinD: 11.5 },
    blinkEvery: [3.2, 3.2], blinkDur: 0.1, doubleBlinkChance: 0.16,
    glanceEvery: [3.6, 3.4], glanceHold: [1.1, 0.9],
    followGain: { yaw: 0.6, pitch: 0.4, dx: 1.6, dy: 1.4 },
    writeSec: 1.55,
  },
};

const REST_GLOW = 0.42;
const POKE_ORDER: ZenoReactionKind[] = ["happy_orbit", "wink", "curious"];
const FOLLOW_SECONDS = 8;
/** Work can go on for hours, so the logo then draws at about 30 fps, and 12 while another app is in use. */
const BUSY_WAIT_MS = 28, BUSY_WAIT_BACKGROUND_MS = 74;
/** `FACE_SETTLES`: by then every part of a face stands still. */
const FACE_SECONDS = 2.8, SIGN_BEFORE_FACE_SECONDS = 1.4, FACE_SETTLES = 1.7;
const SMALL_FACE = { r: 35.75, line: 1.23, width: 0.7 };
const DONE_SECONDS = 2.2, BRIEF_SECONDS = 6, SLEEP_AFTER_SECONDS = 600;
const RETURN_SECONDS = 0.5, GLINT_SECONDS = 0.65, SUITUP_SECONDS = 1.25;

const pointAt = ({ points }: Line, share: number): Point => points[Math.round(clamp(share, 0, 1) * (points.length - 1))]!;

/** The pose a logo rests in, for pictures and for logos that never move. */
export function restingPose(style: MotionStyle, shownSign: LogoSign | null = null, visorOpen = false): LogoPose {
  const { line, bot } = style;
  const prof = PROFILES[style.personality ?? "classic"];
  const sign = shownSign && SIGNS[shownSign], shown = sign?.line ?? line, at = sign?.bot ?? bot, eyes: Eyes = sign?.eyes ?? prof.rest, squash = sign?.squash ?? 1;
  const lid = sign ? 1 : prof.rest.lid;
  return {
    yaw: eyes.yaw, pitch: eyes.pitch, roll: eyes.roll, eyeL: lid, eyeR: lid, happy: eyes.happy ?? 0, closed: eyes.closed ?? 0, worry: eyes.worry ?? 0,
    x: at.x, y: at.y + (1 - squash) * at.r, r: at.r, sx: 1 / Math.sqrt(squash), sy: squash, spin: 0, glow: REST_GLOW,
    glint: 0, armorShell: 0, armorFace: style.material === "mecha" && !shownSign && visorOpen ? 1 : 0, armorFlash: 0, visorPower: shownSign === "asleep" ? 0.18 : 1,
    face: null, faceOpen: 0, faceDrop: 0, faceAge: 0,
    lineX: Float64Array.from(shown.points, (p) => p[0]), lineY: Float64Array.from(shown.points, (p) => p[1]), lineW: Float64Array.from(shown.widths),
  };
}

export function createLogoMotion(startMs: number, style: MotionStyle, startSign: LogoSign | null = null, random: () => number = Math.random) {
  let own: MotionStyle = style;
  const matOf = (): LogoMaterial => own.material ?? "fur";
  const persOf = (): LogoPersonality => own.personality ?? "classic";
  const start = restingPose(own, startSign === "done" ? null : startSign);
  const sp = {
    yaw: spring(start.yaw, 150, 18), pitch: spring(start.pitch, 150, 18), roll: spring(start.roll, 110, 16),
    x: spring(start.x, 200, 17), y: spring(start.y, 200, 16), r: spring(start.r, 190, 19), sx: spring(start.sx, 170, 14), sy: spring(start.sy, 170, 14),
    eyeL: spring(start.eyeL, 420, 26), eyeR: spring(start.eyeR, 420, 26), happy: spring(start.happy, 220, 21), closed: spring(start.closed, 90, 18), worry: spring(start.worry, 160, 18),
    glow: spring(REST_GLOW, 45, 10), spin: spring(0, 52, 11),
    armorShell: spring(0, 260, 22), armorFace: spring(0, 310, 24), armorFlash: spring(0, 75, 14), visorPower: spring(start.visorPower, 160, 18),
    faceOpen: spring(0, 420, 24), faceDrop: spring(0, 230, 17),
  };
  const springs = Object.values(sp);
  const { lineX, lineY, lineW } = start;
  const speedX = new Float64Array(LINE_POINTS), speedY = new Float64Array(LINE_POINTS);

  function applyTuning() {
    const p = PROFILES[persOf()].springs, m = MATERIAL_PHYS[matOf()];
    sp.yaw.k = sp.pitch.k = p.eyeK; sp.yaw.d = sp.pitch.d = p.eyeD;
    sp.roll.k = p.eyeK * 0.78; sp.roll.d = p.eyeD * 0.9;
    sp.x.k = sp.y.k = p.posK; sp.x.d = sp.y.d = p.posD;
    sp.sx.k = sp.sy.k = p.sqK * m.sqK; sp.sx.d = sp.sy.d = p.sqD * m.sqD;
    sp.eyeL.k = sp.eyeR.k = p.lidK; sp.eyeL.d = sp.eyeR.d = p.lidD;
    sp.spin.k = p.spinK; sp.spin.d = p.spinD;
  }
  applyTuning();

  let drawing: { line: Line; tip: Point } | null = null;
  let lastMs = startMs, elapsed = 0;
  let nextBlinkAt = 2.8 + random() * 2.5, blinkingSince = -1, doubleBlink = false, winkUntil = -1;
  let nextGlanceAt = 5 + random() * 3.5, glanceEndAt = 0, glance: Eyes = PROFILES[persOf()].glances[0]!;
  let nextIdleQuirkAt = 12 + random() * 8, idleBreathSince = -Infinity;
  let reaction: ZenoReactionKind | null = null, reactionAt = 0, reactionCycle = 0, reactionHopped = false, wasHovered = false, hoverSince = -Infinity;
  let followUntil = -1, waveAt = -Infinity, touchedAt = 0, glintAt = -Infinity;
  let tsunPeekAt = -Infinity, tsunLastSide = 1;
  let suitUpAt = -Infinity, suitUpPhase = 0, wasVisorOpen = false;
  // A sign that is there from the start is no news: it stands still, or is not shown at all when it is a brief one.
  let sign = startSign, covered: LogoSign | null = null, signAt = -Infinity, shown: LogoSign | "busy" | null = startSign === "done" ? null : startSign;
  let morphAt = -Infinity, busySince = 0;
  let face: LogoFace | null = null, faceAt = 0, landed = false, finishedAt = -Infinity;

  const syncClock = (nowMs?: number) => {
    if (nowMs === undefined) return;
    lastMs = nowMs;
    elapsed = (nowMs - startMs) / 1000;
  };
  const impulse = (sxV: number, syV: number, yV = 0) => {
    const j = MATERIAL_PHYS[matOf()].jiggle;
    sp.sx.vel += sxV * j; sp.sy.vel += syV * j; sp.y.vel += yV;
  };
  const startSuitUp = (nowMs?: number) => {
    if (matOf() !== "mecha") return;
    syncClock(nowMs);
    suitUpAt = elapsed; suitUpPhase = 1; touchedAt = elapsed;
    sp.armorShell.val = 1; sp.armorFace.val = 1; sp.visorPower.val = 0.12;
    sp.spin.target += 360; sp.y.vel -= 24; waveAt = elapsed;
  };

  /** What to show now, and when that ends by itself. */
  function showing({ busy, brief, sleepy, faces }: LogoInput): { now: LogoSign | "busy" | null; until: number; mood?: LogoFace } {
    const news = finishedAt > signAt ? "done" as const : sign, newsAt = Math.max(finishedAt, signAt);
    const mood = news && faces && matOf() !== "mecha" ? faceOfSign(news, persOf()) : null;
    if (news && mood) {
      const from = newsAt + (faces === "after" ? SIGN_BEFORE_FACE_SECONDS : 0), until = from + FACE_SECONDS;
      if (elapsed < from) return { now: news, until: from };
      if (elapsed < until) return { now: null, until, mood };
      if (sign && sign !== "done" && !brief) return { now: sign, until: Infinity };
    } else if (sign) {
      if (sign !== "done" && !brief) return { now: sign, until: Infinity };
      const until = signAt + (sign === "done" ? DONE_SECONDS : BRIEF_SECONDS);
      if (elapsed < until) return { now: sign, until };
    }
    if (elapsed < finishedAt + DONE_SECONDS) return { now: "done", until: finishedAt + DONE_SECONDS };
    if (busy) { touchedAt = elapsed; return { now: "busy", until: Infinity }; }
    if (!sleepy) return { now: null, until: Infinity };
    const sleepAt = Math.max(touchedAt, finishedAt) + SLEEP_AFTER_SECONDS;
    return elapsed >= sleepAt ? { now: "asleep", until: Infinity } : { now: null, until: sleepAt };
  }
  const towards = ([x, y]: Point): Eyes => ({ yaw: clamp((x - sp.x.val) / 60, -0.62, 0.62), pitch: clamp((y - sp.y.val) / 75, -0.44, 0.44), roll: clamp((sp.x.val - x) / 260, -0.2, 0.2) });

  function stepLine(points: Point[], widthAt: (i: number) => number, dt: number, quick: boolean): boolean {
    let moving = false;
    const since = elapsed - morphAt;
    for (let i = 0; i < LINE_POINTS; i++) {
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
    suitUp: startSuitUp,
    poke(forced?: ZenoReactionKind, nowMs?: number) {
      syncClock(nowMs);
      touchedAt = elapsed; glintAt = elapsed; reactionHopped = false;
      const pers = persOf();
      if (!forced && matOf() === "mecha" && (pers === "classic" || reactionCycle % 3 === 0)) { reactionCycle++; startSuitUp(); return; }
      reaction = forced ?? POKE_ORDER[reactionCycle++ % POKE_ORDER.length]!; reactionAt = waveAt = elapsed;
      if (pers === "lively") {
        impulse(reaction === "happy_orbit" ? 3.2 : 2.5, reaction === "happy_orbit" ? -3 : -2.2, reaction === "happy_orbit" ? -82 : -50);
        if (reaction === "happy_orbit") sp.spin.target += 360;
      } else if (pers === "quiet") {
        impulse(1, -0.8, reaction === "happy_orbit" ? -20 : -12);
      } else if (pers === "tsundere") {
        tsunLastSide = -tsunLastSide;
        if (reaction === "happy_orbit") { impulse(-1.8, 2.2, -38); sp.x.vel += tsunLastSide * 38; }
        else if (reaction === "wink") impulse(1.5, -1.4, -28);
        else { impulse(2.6, -2.4, -56); sp.spin.target += 360; }
      } else {
        impulse(2.4, -2.2, reaction === "happy_orbit" ? -60 : -34);
        if (reaction === "happy_orbit") { sp.spin.target += 360; waveAt = -Infinity; }
      }
    },
    touched(nowMs: number) { touchedAt = (nowMs - startMs) / 1000; },
    pointerMoved(nowMs: number) { touchedAt = (nowMs - startMs) / 1000; followUntil = touchedAt + FOLLOW_SECONDS; },
    pointerLeft() { followUntil = -1; },
    setSign(next: LogoSign | null, nowMs: number) {
      if (next === sign) return;
      // A question only covered the failure for a while: what comes back from under it is no news.
      const known = sign === "waiting" && covered === next && next === "failed";
      if (next === "waiting") covered = sign;
      sign = next; touchedAt = (nowMs - startMs) / 1000; signAt = next && !known ? touchedAt : -Infinity;
      if (next === "done" && matOf() === "mecha") { syncClock(nowMs); sp.armorFlash.val = 0.72; glintAt = elapsed; }
    },
    /** Something was finished elsewhere: shown once, whatever sign stands. */
    finished(nowMs: number) { finishedAt = (nowMs - startMs) / 1000; },
    setStyle(next: MotionStyle, nowMs?: number) {
      if (own === next) return;
      syncClock(nowMs);
      const prevMat = matOf(), prevPers = persOf(), prevLine = own.line, prevBot = own.bot;
      own = next;
      if (prevLine !== next.line || prevBot !== next.bot) morphAt = elapsed;
      if (prevMat !== matOf() || prevPers !== persOf()) {
        applyTuning();
        if (prevPers !== persOf()) { reaction = null; reactionCycle = 0; }
        if (prevMat !== matOf()) {
          if (matOf() === "mecha") startSuitUp();
          else { glintAt = elapsed; impulse(1.5, -1.3, -16); }
        }
      }
    },
    draw(next: { line: Line; tip: Point } | null) { drawing = next; if (next) morphAt = -Infinity; },

    step(nowMs: number, input: LogoInput): LogoStep {
      const { quiet = false, expressive = false, visorOpen = false, small = false, hovered, focused, pointer } = input;
      const dt = clamp((nowMs - lastMs) / 1000, 0.001, 0.05);
      lastMs = nowMs; elapsed = (nowMs - startMs) / 1000;
      const pers = persOf(), mat = matOf(), prof = PROFILES[pers];
      const { now: current, until, mood: signMood } = showing(input);
      if (current !== shown) { shown = current; morphAt = elapsed; if (current === "busy") busySince = elapsed; }
      const as = current && current !== "busy" ? SIGNS[current] : null, idle = !current && !signMood && !drawing;
      const greets = Boolean(input.faces && mat !== "mecha" && idle && reaction === "happy_orbit");
      let mood: LogoFace | null = signMood ?? null;
      if (greets) mood = pers === "tsundere" ? "sly" : "stars";
      if (drawing) mood = null;

      if (hovered && !wasHovered && idle && !reaction) {
        hoverSince = elapsed; glintAt = elapsed;
        if (pers === "lively") { impulse(2.4, -2.2, -46); winkUntil = elapsed + 0.24; waveAt = elapsed; }
        else if (pers === "quiet") { impulse(0.7, -0.6, 10); waveAt = elapsed; }
        else if (pers === "tsundere") { impulse(-1.5, 1.9, -24); waveAt = elapsed; tsunLastSide = (pointer()?.nx ?? 0) >= 0 ? -1 : 1; }
        else { impulse(1.4, -1.2, -24); winkUntil = elapsed + 0.24; waveAt = elapsed; if (mat === "mecha") sp.armorFlash.val = 0.42; }
      }
      if (!hovered && wasHovered && pers === "tsundere" && idle) tsunPeekAt = elapsed;
      wasHovered = hovered;

      const suitAge = elapsed - suitUpAt, suitingUp = mat === "mecha" && suitAge >= 0 && suitAge < SUITUP_SECONDS && !visorOpen;
      if (mat === "mecha" && visorOpen !== wasVisorOpen && !suitingUp) {
        touchedAt = elapsed;
        if (!visorOpen) { sp.armorFace.vel -= 6.5; sp.armorFlash.val = 0.78; impulse(2.2, -2, 14); glintAt = elapsed; waveAt = elapsed; }
        else impulse(1.2, -1, -14);
      }
      wasVisorOpen = mat === "mecha" && visorOpen;

      let eyes: Eyes = as?.eyes ? { ...as.eyes } : { ...prof.rest };
      let eyeL = as ? 1 : prof.rest.lid, eyeR = eyeL;
      let scale = hovered ? (pers === "lively" ? 1.065 : pers === "quiet" ? 1.025 : 1.04) : 1;
      let { x, y, r } = as?.bot ?? own.bot, { points } = as?.line ?? own.line;
      const { widths } = as?.line ?? own.line;
      let widthAt = (i: number) => widths[i]!, playing = false, squashed = 1;
      let glowTarget = current === "busy" ? 0.58 : hovered || reaction ? 0.62 : REST_GLOW;

      let shellTarget = 0, faceTarget = mat === "mecha" && visorOpen ? 1 : 0, visorTarget = current === "asleep" ? 0.18 : 1;
      if (suitingUp) {
        playing = true;
        if (suitAge < 0.34) { shellTarget = 1; faceTarget = 1; visorTarget = 0.12; eyes = { yaw: 0, pitch: -0.05, roll: 0 }; glowTarget = 0.66; }
        else if (suitAge < 0.72) {
          shellTarget = 0; faceTarget = 1; visorTarget = 0.15; eyes = { yaw: 0, pitch: -0.06, roll: 0, happy: 0.7 }; glowTarget = 0.72;
          if (suitUpPhase === 1) { suitUpPhase = 2; impulse(1.5, -1.4, 8); }
        } else {
          shellTarget = 0; faceTarget = 0; visorTarget = suitAge < 0.86 ? 0.25 : 1; eyes = { yaw: 0, pitch: -0.08, roll: 0 };
          eyeL = eyeR = suitAge < 0.88 ? 0.22 : 1.04; glowTarget = 0.76;
          if (suitUpPhase === 2) { suitUpPhase = 3; sp.armorFace.vel -= 7.2; sp.armorFlash.val = 0.88; impulse(2.4, -2.2, 18); glintAt = elapsed; waveAt = elapsed; }
        }
      }

      const at = idle && elapsed < followUntil && !reaction && !suitingUp ? pointer() : null;
      if (at) {
        if (pers === "tsundere") {
          const shyClose = hovered || Math.hypot(at.nx, at.ny) < 0.34;
          if (shyClose) {
            const away = at.nx >= 0 ? -1 : 1, holdTime = elapsed - hoverSince;
            const secretPeek = hovered && (holdTime % 2.4) > 1.35 && (holdTime % 2.4) < 1.85;
            if (secretPeek) { eyes = { yaw: clamp(at.nx * 0.55, -0.58, 0.58), pitch: clamp(at.ny * 0.32, -0.35, 0.35), roll: away * 0.16, worry: -0.22 }; eyeL = eyeR = 0.86; glowTarget = 0.7; }
            else { eyes = { yaw: away * 0.62, pitch: -0.18, roll: away * 0.28, worry: -0.58 }; eyeL = eyeR = 0.76; x += away * 2.4; y -= 1; }
            if (hovered) playing = true;
          } else {
            eyes = { yaw: clamp(at.nx * 0.56, -0.58, 0.58), pitch: clamp(at.ny * 0.36, -0.38, 0.38), roll: clamp(-at.nx * 0.1, -0.18, 0.18) };
            x -= at.nx * 0.8; y -= at.ny * 0.5;
          }
        } else {
          const g = prof.followGain;
          eyes = { yaw: clamp(at.nx * g.yaw, -0.78, 0.78), pitch: clamp(at.ny * g.pitch, -0.54, 0.54), roll: clamp(-at.nx * (pers === "lively" ? 0.22 : 0.14) + at.nx * at.ny * 0.14, -0.3, 0.3) };
          x += at.nx * g.dx; y += at.ny * g.dy;
          if (pers === "quiet" && hovered) eyes.happy = 0.65;
        }
      } else if (idle && !reaction && !suitingUp) {
        if (pers === "tsundere" && elapsed - tsunPeekAt < 0.9) {
          const pa = elapsed - tsunPeekAt; playing = true;
          eyes = pa < 0.45 ? { yaw: -tsunLastSide * 0.46, pitch: -0.06, roll: -tsunLastSide * 0.1 } : { yaw: tsunLastSide * 0.54, pitch: -0.22, roll: tsunLastSide * 0.26, worry: -0.35 };
          if (pa < 0.45) glowTarget = 0.64;
        } else if (!quiet) {
          if (focused && elapsed >= nextGlanceAt) { glance = prof.glances[Math.floor(random() * prof.glances.length)]!; glanceEndAt = elapsed + prof.glanceHold[0] + random() * prof.glanceHold[1]; nextGlanceAt = glanceEndAt + prof.glanceEvery[0] + random() * prof.glanceEvery[1]; }
          if (elapsed < glanceEndAt) eyes = { ...glance };
          if (focused && expressive && pers !== "classic" && elapsed >= nextIdleQuirkAt) {
            if (pers === "lively") { impulse(1.5, -1.4, -30); waveAt = elapsed; nextIdleQuirkAt = elapsed + 14 + random() * 10; }
            else if (pers === "quiet") { idleBreathSince = elapsed; nextIdleQuirkAt = elapsed + 18 + random() * 12; }
            else { sp.yaw.vel += (random() < 0.5 ? 1 : -1) * 3.2; nextIdleQuirkAt = elapsed + 16 + random() * 12; }
          }
          if (expressive && pers === "quiet" && elapsed - idleBreathSince < 1.8) {
            const b = Math.sin(((elapsed - idleBreathSince) / 1.8) * Math.PI);
            y -= b * 1.4; scale += b * 0.018; playing = true;
          }
        }
      }

      if (current === "busy" && !drawing) {
        const round = (elapsed - busySince) % (prof.writeSec + RETURN_SECONDS);
        const t = clamp(round / prof.writeSec, 0, 1), written = t < 0.5 ? 2 * t * t : 1 - 2 * (1 - t) * (1 - t), returning = t >= 1;
        eyes = towards(pointAt(own.line, returning ? 0 : written));
        y += Math.sin(elapsed * (pers === "lively" ? 5.4 : pers === "quiet" ? 1.8 : 3)) * (pers === "lively" ? 1.6 : pers === "quiet" ? 0.55 : 0.8);
        widthAt = (i) => {
          const s = i / (LINE_POINTS - 1);
          return s > written ? widths[i]! * 0.22 : widths[i]! * (returning ? 1 : 1 + 0.35 * Math.exp(-(((written - s) / 0.1) ** 2)));
        };
      } else if (current === "waiting" && elapsed - signAt > 0.5 && elapsed - signAt < 3.4) {
        const a = elapsed - signAt - 0.5;
        if (pers === "quiet") y -= Math.sin(a * 2.2) * 1.8;
        else if (pers === "tsundere") { const cyc = a % 1.4; y -= cyc < 0.52 ? Math.abs(Math.sin((cyc * Math.PI) / 0.26)) * 5.2 : 0; eyes.worry = -0.35; }
        else y -= Math.abs(Math.sin(a * (pers === "lively" ? 6.8 : 5.4))) * (pers === "lively" ? 7.6 : 6);
        playing = true;
      } else if (current === "done" && elapsed - signAt < 1.2) {
        if (pers === "lively") { y -= Math.abs(Math.sin((elapsed - signAt) * 8.2)) * 5.2; playing = true; }
        else if (pers === "tsundere" && elapsed - signAt > 0.75) eyes = { yaw: -0.45, pitch: -0.2, roll: 0.22, happy: 0, worry: -0.28 };
      } else if (current === "failed" && elapsed - signAt < 1.1) {
        const a = elapsed - signAt;
        if (pers === "quiet") { eyes = { yaw: 0.05, pitch: 0.2, roll: -0.1, worry: 0.75 }; y += 1.6; }
        else { x += Math.sin(a * 34) * (pers === "lively" ? 3.2 : 2.6) * (1.1 - a); if (pers === "tsundere") eyes.worry = -0.85; playing = true; }
      }

      if (reaction) {
        const age = elapsed - reactionAt;
        if (!idle || (greets && age > FACE_SECONDS)) reaction = null;
        else if (greets) glowTarget = 0.64;
        else if (pers === "lively") {
          if (reaction === "happy_orbit") { eyes = { yaw: 0.16, pitch: -0.18, roll: -0.24, happy: age < 1 ? 1 : 0 }; scale = 1.09; if (!reactionHopped && age >= 0.38) { reactionHopped = true; impulse(1.8, -1.6, -34); } if (age > 1.25) reaction = null; }
          else if (reaction === "wink") { eyes = { yaw: 0.34, pitch: -0.16, roll: -0.28 }; scale = 1.08; if (age < 0.36) { eyeL = 1.1; eyeR = 0.08; } if (age > 0.65) reaction = null; }
          else { eyes = age < 0.3 ? { yaw: -0.62, pitch: -0.14, roll: 0.3 } : age < 0.64 ? { yaw: 0.64, pitch: -0.22, roll: -0.34 } : { yaw: 0.12, pitch: -0.16, roll: -0.1, happy: 0.8 }; scale = 1.07; if (age > 0.98) reaction = null; }
        } else if (pers === "quiet") {
          if (reaction === "happy_orbit") { eyes = { yaw: 0.12, pitch: -0.06, roll: -0.12, happy: age < 1.15 ? 1 : 0 }; scale = 1.03; glowTarget = 0.64; if (age > 1.45) reaction = null; }
          else if (reaction === "wink") { eyes = { yaw: 0.18, pitch: -0.04, roll: -0.16 }; scale = 1.025; if (age < 0.46) { eyeL = 0.92; eyeR = 0.08; } if (age > 0.85) reaction = null; }
          else { eyes = { yaw: -0.24, pitch: -0.04, roll: 0.22 }; if (age > 0.45 && age < 0.66) eyeL = eyeR = 0.08; if (age > 1.1) reaction = null; }
        } else if (pers === "tsundere") {
          if (reaction === "happy_orbit") { eyes = { yaw: tsunLastSide * 0.66, pitch: -0.22, roll: tsunLastSide * 0.3, worry: -0.78 }; eyeL = eyeR = 0.72; x += tsunLastSide * 3.4; scale = 1.04; if (age > 1.05) reaction = null; }
          else if (reaction === "wink") {
            if (age < 0.42) { eyes = { yaw: tsunLastSide * 0.62, pitch: -0.18, roll: tsunLastSide * 0.26, worry: -0.52 }; eyeL = eyeR = 0.74; }
            else if (age < 0.86) { eyes = { yaw: -tsunLastSide * 0.42, pitch: -0.05, roll: -tsunLastSide * 0.12, worry: -0.15 }; eyeL = eyeR = 0.96; glowTarget = 0.7; }
            else eyes = { yaw: tsunLastSide * 0.56, pitch: -0.2, roll: tsunLastSide * 0.26, worry: -0.42 };
            if (age > 1.25) reaction = null;
          } else {
            if (age < 0.2) eyes = { yaw: tsunLastSide * 0.52, pitch: -0.18, roll: tsunLastSide * 0.24, worry: -0.68 };
            else if (age < 0.95) { eyes = { yaw: 0.08, pitch: -0.1, roll: -0.16, happy: 1 }; scale = 1.07; glowTarget = 0.78; }
            else { eyes = { yaw: tsunLastSide * 0.64, pitch: -0.24, roll: tsunLastSide * 0.28, happy: 0, worry: -0.58 }; eyeL = eyeR = 0.78; x += tsunLastSide * 2.2; }
            if (age > 1.48) reaction = null;
          }
        } else {
          if (reaction === "wink") { eyes = { yaw: 0.24, pitch: -0.1, roll: -0.18 }; scale = 1.05; if (age < 0.34) { eyeL = 1.04; eyeR = 0.08; } if (age > 0.56) reaction = null; }
          else if (reaction === "happy_orbit") { eyes = { yaw: 0.18, pitch: -0.12, roll: -0.2, happy: age < 0.92 ? 1 : 0 }; scale = 1.06; if (age > 1.15) reaction = null; }
          else { eyes = age < 0.42 ? { yaw: -0.45, pitch: -0.1, roll: 0.2 } : { yaw: 0.56, pitch: -0.18, roll: -0.32 }; if (age > 0.55 && age < 0.67) eyeL = eyeR = 0.08; if (age > 0.92) reaction = null; }
        }
      } else if (elapsed < winkUntil) eyeR = 0.08;
      else if (blinkingSince >= 0) {
        const age = elapsed - blinkingSince, bd = prof.blinkDur;
        if (age < bd || (doubleBlink && age >= bd * 2 && age < bd * 3)) eyeL = eyeR = 0.08;
        else if (!doubleBlink || age >= bd * 3) { blinkingSince = -1; nextBlinkAt = elapsed + prof.blinkEvery[0] + random() * prof.blinkEvery[1]; }
      } else if (!quiet && focused && current !== "asleep" && current !== "done" && !suitingUp && !face && !mood && elapsed >= nextBlinkAt) {
        blinkingSince = elapsed; doubleBlink = random() < prof.doubleBlinkChance; eyeL = eyeR = 0.08;
      }

      // One face gives way to the next, and to the plain eyes, inside a blink. Sunglasses come down over open eyes instead.
      if (face !== mood && sp.faceOpen.val < 0.06 && sp.faceDrop.val < 0.06) {
        face = mood; faceAt = elapsed; landed = false;
        sp.faceOpen.val = sp.faceOpen.vel = sp.faceDrop.val = sp.faceDrop.vel = 0;
        if (face === "angry") impulse(2.4, -2.2);
      }
      const faceAge = face ? elapsed - faceAt : 0, wears = face !== null && face === mood;
      let faceOpen = 0;
      if (face) {
        const { look, squash: faceSquash = 1 } = FACES[face], glasses = face === "shades";
        if (wears) {
          eyes = { ...look }; scale = 1;
          faceOpen = faceAge > (glasses ? 0.3 : 0.1) ? 1 : 0;
          if (glasses && !landed && faceAge > 0.26) { landed = true; impulse(2.6, -2.4, 22); }
          if (face === "blank" && ((faceAge > 0.95 && faceAge < 1.07) || (faceAge > 1.2 && faceAge < 1.32))) faceOpen = 0.06;
          if (face === "angry" && faceAge < 0.9) x += Math.sin(faceAge * 34) * 2.6 * (0.9 - faceAge);
          if (face === "sad" && faceAge < 1.5) x += Math.sin(faceAge * 9) * 1.2 * (1.5 - faceAge);
          if (small) {
            x += 50 - own.bot.x; y = 50; r = SMALL_FACE.r;
            points = points.map(([px, py]): Point => [50 + (px - 50) * SMALL_FACE.line, 50 + (py - 50) * SMALL_FACE.line]);
            widthAt = (i) => widths[i]! * SMALL_FACE.width;
          }
          squashed = faceSquash;
          playing ||= faceAge < FACE_SETTLES;
        }
        const glassesCover = wears ? faceAge > 0.2 : sp.faceDrop.val > 0.6;
        if (!glasses || glassesCover) eyeL = eyeR = 0.06;
      }
      sp.faceOpen.target = faceOpen; sp.faceDrop.target = wears && face === "shades" ? 1 : 0;

      const waveDur = pers === "quiet" ? 1.6 : pers === "lively" ? 1 : 1.3;
      const wave = (elapsed - waveAt) / (waveDur * 0.8);
      if (idle && elapsed - waveAt < waveDur) {
        const amp = pers === "lively" ? 4.4 : pers === "quiet" ? 2.2 : 3.4;
        points = points.map(([px, py], i): Point => {
          const a = points[Math.max(0, i - 1)]!, b = points[Math.min(LINE_POINTS - 1, i + 1)]!, l = Math.hypot(b[0] - a[0], b[1] - a[1]) || 1;
          const lift = amp * Math.exp(-(((i / (LINE_POINTS - 1) - wave) / 0.12) ** 2));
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

      const squash = drawing ? 1 : as?.squash ?? squashed;
      sp.yaw.target = eyes.yaw; sp.pitch.target = eyes.pitch; sp.roll.target = eyes.roll; sp.eyeL.target = eyeL; sp.eyeR.target = eyeR;
      sp.happy.target = eyes.happy ?? 0; sp.closed.target = eyes.closed ?? 0; sp.worry.target = eyes.worry ?? 0;
      sp.x.target = x; sp.y.target = y + (1 - squash) * r; sp.r.target = r; sp.sx.target = scale / Math.sqrt(squash); sp.sy.target = scale * squash;
      sp.glow.target = glowTarget;
      sp.armorShell.target = shellTarget; sp.armorFace.target = faceTarget; sp.armorFlash.target = 0; sp.visorPower.target = visorTarget;
      for (let n = 0; n < 2; n++) for (const s of springs) stepSpring(s, dt / 2);
      if (atRest(sp.spin)) sp.spin.val = sp.spin.target = 0;
      const lineMoves = !drawing && stepLine(points, widthAt, dt, current === "busy");

      const glintActive = (mat === "metal" || mat === "mecha") && elapsed - glintAt >= 0 && elapsed - glintAt < GLINT_SECONDS;
      const pose: LogoPose = {
        yaw: sp.yaw.val, pitch: sp.pitch.val, roll: sp.roll.val, eyeL: clamp(sp.eyeL.val, 0.06, 1.15), eyeR: clamp(sp.eyeR.val, 0.06, 1.15),
        happy: clamp(sp.happy.val, 0, 1), closed: clamp(sp.closed.val, 0, 1), worry: sp.worry.val, x: sp.x.val, y: sp.y.val, r: sp.r.val, sx: sp.sx.val, sy: sp.sy.val,
        spin: sp.spin.val, glow: clamp(sp.glow.val, 0.2, 0.85), glint: glintActive ? (elapsed - glintAt) / GLINT_SECONDS : 0,
        armorShell: clamp(sp.armorShell.val, 0, 1.15), armorFace: clamp(sp.armorFace.val, 0, 1.15), armorFlash: Math.max(0, sp.armorFlash.val), visorPower: sp.visorPower.val,
        face, faceOpen: sp.faceOpen.val, faceDrop: sp.faceDrop.val, faceAge,
        lineX, lineY, lineW,
      };

      if ((reaction && !greets) || playing || glintActive || blinkingSince >= 0 || elapsed < winkUntil || drawing) return { pose, wait: 0 };
      if (current === "busy") return { pose, wait: focused ? BUSY_WAIT_MS : BUSY_WAIT_BACKGROUND_MS };
      if (lineMoves || !springs.every(atRest)) return { pose, wait: 0 };
      const due = [until];
      if (greets) due.push(reactionAt + FACE_SECONDS);
      // The plain eyes neither blink nor look around behind a face.
      if (focused && !quiet && current !== "asleep" && !face) {
        due.push(nextBlinkAt);
        if (idle && !at) { due.push(nextGlanceAt); if (expressive && pers !== "classic") due.push(nextIdleQuirkAt); }
      }
      if (elapsed < glanceEndAt && idle) due.push(glanceEndAt);
      if (at) due.push(followUntil);
      return { pose, wait: Math.max(0, (Math.min(...due) - elapsed) * 1000) };
    },
  };
}
export type LogoMotion = ReturnType<typeof createLogoMotion>;
