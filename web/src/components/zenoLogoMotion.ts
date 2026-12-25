import type { ZenoReactionKind } from "../configBus";

/**
 * How the logo moves, without the DOM. `step` returns the pose and how long the caller may wait before the next one,
 * so a logo at rest costs no frames: each frame repaints a masked, blurred SVG and makes the window redraw.
 */

interface Spring { val: number; vel: number; target: number; k: number; d: number; lo?: number; hi?: number; }
type SpringKey = "yaw" | "pitch" | "roll" | "leanX" | "leanY" | "sx" | "sy" | "hop" | "eyeL" | "eyeR" | "happy" | "glow" | "crescentExtra" | "sway";
type ReactionKind = "none" | ZenoReactionKind;

export interface LogoPose {
  yaw: number; pitch: number; roll: number; leanX: number; bobY: number; sx: number; sy: number;
  eyeL: number; eyeR: number; happy: number; crescentDeg: number; glow: number;
}
export interface LogoInput {
  busy: boolean; hovered: boolean;
  /** The window has focus. Without it the logo does not blink or look around. */
  focused: boolean;
  /** Where the pointer is from the logo's centre, each axis -1..1. Asked for only while the pointer is being followed. */
  pointer: () => { nx: number; ny: number } | null;
}
/** `wait`: 0 = next frame, otherwise milliseconds until something is due, Infinity = nothing until an event. */
export interface LogoStep { pose: LogoPose; wait: number; }

export const clamp = (v: number, lo: number, hi: number) => (v < lo ? lo : v > hi ? hi : v);
const mk = (val: number, k: number, d: number, lo?: number, hi?: number): Spring => ({ val, vel: 0, target: val, k, d, lo, hi });
const stepSpring = (s: Spring, dt: number) => {
  s.vel += ((s.target - s.val) * s.k - s.vel * s.d) * dt;
  s.val += s.vel * dt;
  if (Math.abs(s.target - s.val) < 0.003 && Math.abs(s.vel) < 0.03) { s.val = s.target; s.vel = 0; }
};
const valueOf = (s: Spring) => (s.lo !== undefined && s.hi !== undefined ? clamp(s.val, s.lo, s.hi) : s.val);

const REST = { yaw: 0.44, pitch: -0.24, roll: -0.34 };
const REST_GLOW = 0.42;
export const REST_POSE: LogoPose = { ...REST, leanX: 0, bobY: 0, sx: 1, sy: 1, eyeL: 1, eyeR: 1, happy: 0, crescentDeg: 0, glow: REST_GLOW };
const GLANCES = [{ y: 0.58, p: -0.02, r: -0.24 }, { y: 0.14, p: 0.24, r: -0.1 }, { y: -0.24, p: -0.18, r: 0.16 }, { y: 0.46, p: -0.26, r: -0.34 }];
const POKE_ORDER: ZenoReactionKind[] = ["happy_orbit", "wink", "curious"];
const FOLLOW_SECONDS = 8;
/** Work can go on for hours, so the turning logo draws at about 30 fps, and 12 while another app is in use. */
const BUSY_WAIT_MS = 28, BUSY_WAIT_BACKGROUND_MS = 74;

export function createLogoMotion(startMs: number, random: () => number = Math.random) {
  const sp: Record<SpringKey, Spring> = {
    yaw: mk(REST.yaw, 150, 18), pitch: mk(REST.pitch, 150, 18), roll: mk(REST.roll, 110, 16),
    leanX: mk(0, 130, 16), leanY: mk(0, 130, 16), sx: mk(1, 170, 14), sy: mk(1, 170, 14),
    hop: mk(0, 150, 12), eyeL: mk(1, 420, 26, 0.06, 1.15), eyeR: mk(1, 420, 26, 0.06, 1.15),
    happy: mk(0, 180, 18, 0, 1), glow: mk(REST_GLOW, 45, 10, 0.2, 0.85), crescentExtra: mk(0, 52, 11),
    // How much of the floating shows: it fades out at rest so the logo can stop.
    sway: mk(0, 30, 11, 0, 1),
  };
  const springs = Object.values(sp);

  let lastMs = startMs, elapsed = 0, orbit = 0;
  let nextBlinkAt = 2.8 + random() * 2.5, blinking = false, blinkTimer = 0, doubleBlink = false, hoverWinkTimer = 0;
  let nextGlanceAt = 5.0 + random() * 3.5, glanceEndAt = 0, glance = GLANCES[0]!;
  let reaction: ReactionKind = "none", reactionAge = 0, reactionCycle = 0, wasHovered = false;
  let followUntil = -1;

  return {
    poke(forced?: ZenoReactionKind) {
      reaction = forced ?? POKE_ORDER[reactionCycle++ % POKE_ORDER.length]!; reactionAge = 0;
      if (reaction === "wink") { sp.sx.vel += 2.2; sp.sy.vel -= 2.0; sp.hop.vel -= 24; }
      else if (reaction === "happy_orbit") { sp.sx.vel += 2.8; sp.sy.vel -= 2.4; sp.hop.vel -= 34; sp.crescentExtra.target += 360; }
      else if (reaction === "curious") sp.hop.vel -= 16;
    },
    pointerMoved(nowMs: number) { followUntil = (nowMs - startMs) / 1000 + FOLLOW_SECONDS; },
    pointerLeft() { followUntil = -1; },

    step(nowMs: number, { busy, hovered, focused, pointer }: LogoInput): LogoStep {
      // Timers follow the clock, movement does not jump after a pause.
      const dt = clamp((nowMs - lastMs) / 1000, 0.001, 0.05);
      lastMs = nowMs; elapsed = (nowMs - startMs) / 1000;

      if (hovered && !wasHovered && reaction === "none") { sp.sx.vel += 1.4; sp.sy.vel -= 1.2; sp.hop.vel -= 15; hoverWinkTimer = 0.24; }
      wasHovered = hovered;
      if (hoverWinkTimer > 0) hoverWinkTimer = Math.max(0, hoverWinkTimer - dt);

      let tYaw = REST.yaw, tPitch = REST.pitch, tRoll = REST.roll, tLeanX = 0, tLeanY = 0, tEyeL = 1, tEyeR = 1, tHappy = 0, tScale = hovered ? 1.04 : 1.0;
      const at = elapsed < followUntil && reaction === "none" ? pointer() : null;
      if (at) {
        const { nx, ny } = at;
        tYaw = clamp(nx * 0.68, -0.66, 0.68); tPitch = clamp(ny * 0.46, -0.44, 0.46);
        tRoll = clamp(-nx * 0.14 + nx * ny * 0.14, -0.24, 0.24); tLeanX = nx * 2.8; tLeanY = ny * 2.6;
      }

      if (busy && reaction === "none") {
        orbit = (orbit + dt * 135) % 360;
        if (!at) { tYaw = REST.yaw * 0.5 + Math.sin(elapsed * 2.1) * 0.36; tPitch = -0.1 + Math.cos(elapsed * 1.7) * 0.16; tRoll = -0.18 - Math.sin(elapsed * 2.1) * 0.14; }
      } else if (!at && reaction === "none") {
        if (focused && elapsed >= nextGlanceAt) { glance = GLANCES[Math.floor(random() * GLANCES.length)]!; glanceEndAt = elapsed + 1.3 + random() * 1.1; nextGlanceAt = glanceEndAt + 4.2 + random() * 4.5; }
        if (elapsed < glanceEndAt) ({ y: tYaw, p: tPitch, r: tRoll } = glance);
      }

      if (reaction === "none") {
        if (hoverWinkTimer > 0) tEyeR = 0.08;
        else if (!blinking && focused && elapsed >= nextBlinkAt) { blinking = true; blinkTimer = 0; doubleBlink = random() < 0.24; }
        else if (blinking) {
          blinkTimer += dt;
          if (blinkTimer < 0.105 || (doubleBlink && blinkTimer >= 0.21 && blinkTimer < 0.31)) tEyeL = tEyeR = 0.08;
          else if (!(doubleBlink && blinkTimer < 0.21)) { blinking = false; nextBlinkAt = elapsed + 2.9 + random() * 3.4; }
        }
      } else {
        reactionAge += dt;
        if (reaction === "wink") {
          tYaw = 0.24; tPitch = -0.1; tRoll = -0.18; tScale = 1.05;
          if (reactionAge < 0.34) { tEyeL = 1.04; tEyeR = 0.08; }
          if (reactionAge > 0.56) reaction = "none";
        } else if (reaction === "happy_orbit") {
          tYaw = 0.18; tPitch = -0.12; tRoll = -0.2; tScale = 1.06; tHappy = reactionAge < 0.92 ? 1 : 0;
          if (reactionAge > 1.15) reaction = "none";
        } else if (reactionAge < 0.42) { tYaw = -0.45; tPitch = -0.1; tRoll = 0.2; }
        else if (reactionAge < 0.92) { tYaw = 0.56; tPitch = -0.18; tRoll = -0.32; if (reactionAge > 0.55 && reactionAge < 0.67) tEyeL = tEyeR = 0.08; }
        else reaction = "none";
      }

      sp.yaw.target = tYaw; sp.pitch.target = tPitch; sp.roll.target = tRoll; sp.leanX.target = tLeanX; sp.leanY.target = tLeanY;
      sp.sx.target = tScale; sp.sy.target = tScale; sp.eyeL.target = tEyeL; sp.eyeR.target = tEyeR; sp.happy.target = tHappy;
      sp.glow.target = busy ? 0.58 : hovered || reaction !== "none" ? 0.62 : REST_GLOW;
      sp.sway.target = busy || reaction !== "none" ? 1 : 0;
      for (const s of springs) stepSpring(s, dt);

      const v = (key: SpringKey) => valueOf(sp[key]);
      const yaw = v("yaw"), pitch = v("pitch"), sway = v("sway");
      const pose: LogoPose = {
        yaw, pitch, roll: v("roll"), leanX: v("leanX"),
        bobY: Math.sin(elapsed * 1.65) * 1.1 * sway + v("leanY") + v("hop") * 0.14,
        sx: v("sx"), sy: v("sy"), eyeL: v("eyeL"), eyeR: v("eyeR"), happy: v("happy"), glow: v("glow"),
        crescentDeg: orbit + v("crescentExtra") + Math.sin(elapsed * 0.72) * 4.5 * sway + clamp((yaw - REST.yaw) * -10 + (pitch - REST.pitch) * 8, -14, 14),
      };

      if (reaction !== "none" || blinking || hoverWinkTimer > 0) return { pose, wait: 0 };
      if (busy) return { pose, wait: focused ? BUSY_WAIT_MS : BUSY_WAIT_BACKGROUND_MS };
      if (springs.some((s) => s.vel !== 0 || s.val !== s.target)) return { pose, wait: 0 };
      // At rest: sleep until the next blink or glance, or until a glance or following the pointer ends.
      const due: number[] = [];
      if (focused) due.push(nextBlinkAt);
      if (focused && !at) due.push(nextGlanceAt);
      if (elapsed < glanceEndAt) due.push(glanceEndAt);
      if (at) due.push(followUntil);
      return { pose, wait: Math.max(0, (Math.min(...due) - elapsed) * 1000) };
    },
  };
}
