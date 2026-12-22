import { clamp01, lerp, ramp } from "../../utils/ease";
import {
  drawCrescent,
  drawOrb,
  pitchForEyeOffset,
  type FacePose,
  type Palette,
} from "./zenoFace";

/** Scroll progress at which the orb has swallowed the whole stage. */
export const HERO_COVERED_AT = 0.5;

const LANE_OFFSET = 44;
const ORBIT_SPEED = 0.17;
const SIGNAL_GAP_SEC = 4.4;
const PREWARM_SEC = 11;

type BodyState = "idle" | "falling" | "orbiting" | "held" | "burning";

interface Body {
  el: HTMLElement;
  noise: boolean;
  state: BodyState;
  w: number;
  x: number;
  y: number;
  vx: number;
  vy: number;
  rot: number;
  angle: number;
  lane: number;
  age: number;
}

interface Dust {
  x: number;
  y: number;
  vx: number;
  vy: number;
  age: number;
  life: number;
  size: number;
}

interface Layout {
  w: number;
  h: number;
  dpr: number;
  narrow: boolean;
  orbX: number;
  orbY: number;
  orbR: number;
  eyeOffset: number;
  copy: { x: number; y: number; rx: number; ry: number; bottom: number; gutter: number };
}

export interface GravitySceneOptions {
  stage: HTMLElement;
  canvas: HTMLCanvasElement;
  copyEl: HTMLElement;
  chips: Array<{ el: HTMLElement; noise: boolean }>;
  /** false renders one settled frame and never starts a loop. */
  animate: boolean;
}

export interface GravityScene {
  setProgress: (progress: number) => void;
  destroy: () => void;
}

function readPalette(): Palette {
  const css = getComputedStyle(document.documentElement);
  const v = (name: string) => css.getPropertyValue(name).trim();
  return {
    page: v("--bg-page"),
    orb: [0, 1, 2, 3, 4].map((i) => v(`--logo-orb-${i}`)),
    eye: [0, 1, 2].map((i) => v(`--logo-eye-${i}`)),
    crescent: [v("--logo-crescent-start"), v("--logo-crescent-mid"), v("--logo-crescent-end")],
    shadow: v("--logo-shadow"),
    lightRgb: v("--hero-light-rgb"),
  };
}

function measure(stage: HTMLElement, copyEl: HTMLElement): Layout {
  const w = stage.clientWidth;
  const h = stage.clientHeight;
  const narrow = w < 768;
  const copyBottom = copyEl.offsetTop + copyEl.offsetHeight;
  const orbR = narrow ? w * 0.56 : Math.max(300, Math.min(460, w * 0.3));
  const orbTop = Math.min(h - 130, Math.max(copyBottom + (narrow ? 104 : 96), h * 0.56));
  const visible = h - orbTop;
  return {
    w,
    h,
    dpr: Math.min(2, window.devicePixelRatio || 1),
    narrow,
    orbX: w / 2,
    orbY: orbTop + orbR,
    orbR,
    eyeOffset: 1 - Math.max(0.36, Math.min(0.74, (visible * 0.52) / orbR)),
    copy: {
      // Centred with a transform, which offsetLeft does not reflect.
      x: w / 2,
      y: copyEl.offsetTop + copyEl.offsetHeight / 2,
      rx: copyEl.offsetWidth / 2 + 110,
      ry: copyEl.offsetHeight / 2 + 60,
      bottom: copyBottom,
      gutter: (w - copyEl.offsetWidth) / 2,
    },
  };
}

/**
 * The logo as a place: messages fall towards the Zeno orb, routine ones burn up in its
 * atmosphere, the ones that matter are caught and ride around the rim. Scrolling flies the
 * camera into the orb until its surface becomes the page.
 */
export function createGravityScene(options: GravitySceneOptions): GravityScene {
  const { stage, canvas, copyEl, animate } = options;
  const ctx = canvas.getContext("2d");
  if (!ctx) return { setProgress: () => {}, destroy: () => {} };

  let palette = readPalette();
  let layout = measure(stage, copyEl);
  let progress = 0;
  let time = 0;
  let rafId = 0;
  let lastTs = 0;
  let visible = true;

  const bodies: Body[] = options.chips.map(({ el, noise }) => ({
    el,
    noise,
    state: "idle",
    w: el.offsetWidth,
    x: 0,
    y: 0,
    vx: 0,
    vy: 0,
    rot: 0,
    angle: 0,
    lane: 0,
    age: 0,
  }));
  const dust: Dust[] = [];
  const pulses: number[] = [];

  let nextSpawnAt = 0;
  let nextSignalAt = 0;
  let spawnCount = 0;

  const pointer = { x: 0, y: 0, vx: 0, vy: 0, movedAt: -10, ts: 0 };
  let held: Body | null = null;

  const pose: FacePose = { yaw: 0, pitch: 0, roll: 0, open: 1, happy: 0 };
  let blinkAt = 2.2;
  let happyUntil = -1;
  let spin = 0;
  let spinTarget = 0;

  const spawn = (body: Body) => {
    const { w, h, narrow, copy } = layout;
    spawnCount += 1;
    // Signals always enter from the left so they share one lane direction.
    const fromLeft = !body.noise || spawnCount % 3 === 0;
    // Signals keep to a narrow band, so they reach the lane evenly spaced.
    const spread = ((spawnCount * 0.618) % 1) * (body.noise ? 1 : 0.25);
    body.x = fromLeft ? -body.w * 0.6 : w + body.w * 0.6;
    // Wide headlines leave no gutter to fall through, so messages enter lower.
    const top = copy.gutter < 280 ? 0.4 : 0.16;
    body.y = narrow ? copy.bottom + 12 + spread * 40 : h * (top + spread * (0.56 - top));
    body.vx = (fromLeft ? 1 : -1) * (narrow ? 70 : 120 + spread * 70);
    body.vy = 0;
    body.rot = (spread - 0.5) * 0.5;
    body.age = 0;
    body.state = "falling";
    body.el.dataset.caught = "false";
  };

  const maybeSpawn = () => {
    if (time < nextSpawnAt) return;
    const wantSignal = time >= nextSignalAt;
    const body =
      bodies.find((b) => b.state === "idle" && b.noise !== wantSignal) ??
      bodies.find((b) => b.state === "idle" && b.noise);
    nextSpawnAt = time + (layout.narrow ? 2.1 : 1.15);
    if (!body) return;
    if (!body.noise) nextSignalAt = time + SIGNAL_GAP_SEC * (layout.narrow ? 1.3 : 1);
    // Recycle in turn, so the same message does not come straight back.
    bodies.push(...bodies.splice(bodies.indexOf(body), 1));
    spawn(body);
  };

  const burn = (body: Body) => {
    body.state = "burning";
    body.age = 0;
    pulses.push(time);
    const nx = (body.x - layout.orbX) / layout.orbR;
    const ny = (body.y - layout.orbY) / layout.orbR;
    for (let i = 0; i < 46; i++) {
      const along = (i / 45 - 0.5) * body.w;
      const jitter = Math.sin(i * 12.9898 + time * 7) * 0.5 + 0.5;
      const side = i % 2 === 0 ? 1 : -1;
      dust.push({
        x: body.x + along * Math.cos(body.rot),
        y: body.y + along * Math.sin(body.rot),
        vx: nx * (30 + jitter * 90) - ny * side * (40 + jitter * 150),
        vy: ny * (30 + jitter * 90) + nx * side * (40 + jitter * 150),
        age: 0,
        life: 0.7 + jitter * 1.1,
        size: 1.4 + jitter * 3.4,
      });
    }
  };

  const capture = (body: Body) => {
    body.state = "orbiting";
    body.angle = Math.atan2(body.y - layout.orbY, body.x - layout.orbX);
    body.lane = Math.hypot(body.x - layout.orbX, body.y - layout.orbY);
    body.el.dataset.caught = "true";
    pulses.push(time);
    happyUntil = time + 0.75;
  };

  const stepFalling = (body: Body, dt: number) => {
    const { orbX, orbY, orbR, copy, narrow } = layout;
    const dx = orbX - body.x;
    const dy = orbY - body.y;
    const dist = Math.hypot(dx, dy) || 1;
    const pull = narrow ? 80 : 120;
    let ax = (dx / dist) * pull;
    let ay = (dy / dist) * pull;

    // The headline is off limits: messages bend outwards and down, never over it or the topbar.
    if (!narrow) {
      const qx = (body.x - copy.x) / (copy.rx + body.w / 2);
      const qy = (body.y - copy.y) / copy.ry;
      const q = Math.hypot(qx, qy);
      if (q < 1.25) {
        const push = (1.25 - q) * 1800;
        ax += Math.sign(qx) * push;
        ay += push * 0.5;
      }
    }

    const drag = Math.exp(-0.42 * dt);
    body.vx = (body.vx + ax * dt) * drag;
    body.vy = (body.vy + ay * dt) * drag;
    body.x += body.vx * dt;
    body.y += body.vy * dt;
    body.rot += (Math.atan2(-dx, dy) * 0.55 - body.rot) * Math.min(1, dt * 0.9);

    if (dist < orbR + LANE_OFFSET + 8) {
      if (body.noise) burn(body);
      else capture(body);
    } else if (
      body.age > 18 ||
      Math.abs(body.x - orbX) > layout.w / 2 + 320 ||
      body.y < -320 ||
      body.y > layout.h + 90
    ) {
      body.state = "idle";
    }
  };

  /** Lets the leader pull away and holds the follower when two messages share a spot. */
  const laneSpeed = (body: Body) => {
    let factor = layout.narrow ? 1.25 : 1;
    for (const other of bodies) {
      if (other === body || other.state !== "orbiting") continue;
      const gap = other.angle - body.angle;
      const needed = ((body.w + other.w) / 2 + 28) / body.lane;
      if (gap >= 0 && gap < needed) factor *= 0.1;
      else if (gap < 0 && -gap < needed) factor *= 1.8;
    }
    return ORBIT_SPEED * factor;
  };

  const stepBody = (body: Body, dt: number) => {
    body.age += dt;
    if (body.state === "falling") {
      stepFalling(body, dt);
    } else if (body.state === "orbiting") {
      body.angle += laneSpeed(body) * dt;
      body.lane = lerp(body.lane, layout.orbR + LANE_OFFSET, Math.min(1, dt * 5));
      body.x = layout.orbX + Math.cos(body.angle) * body.lane;
      body.y = layout.orbY + Math.sin(body.angle) * body.lane;
      const tangent = body.angle + Math.PI / 2;
      body.rot = lerp(body.rot, tangent, Math.min(1, dt * 6));
      if (body.angle > -Math.PI / 2 && body.y > layout.h + body.w * 0.6) body.state = "idle";
    } else if (body.state === "burning") {
      body.x += body.vx * dt * 0.4;
      body.y += body.vy * dt * 0.4;
      if (body.age > 0.36) body.state = "idle";
    } else if (body.state === "held") {
      const ease = Math.min(1, dt * 16);
      body.x += (pointer.x - body.x) * ease;
      body.y += (pointer.y - body.y) * ease;
      body.rot += (0 - body.rot) * ease;
    }
  };

  const stepFace = (dt: number, zoom: number) => {
    const { orbX, orbY, orbR, eyeOffset } = layout;
    const eyeY = orbY - eyeOffset * orbR;
    let tx = Math.sin(time * 0.5) * 220 + orbX;
    let ty = eyeY - 160;
    let nearest = Number.POSITIVE_INFINITY;

    if (held || time - pointer.movedAt < 2.6) {
      tx = pointer.x;
      ty = pointer.y;
    } else {
      for (const b of bodies) {
        if (b.state !== "falling") continue;
        const d = Math.hypot(b.x - orbX, b.y - orbY);
        if (d < nearest) {
          nearest = d;
          tx = b.x;
          ty = b.y;
        }
      }
    }

    const look = (1 - zoom) ** 2;
    const yaw = Math.max(-0.5, Math.min(0.5, ((tx - orbX) / (layout.w * 0.5)) * 0.6)) * look;
    const lift = Math.max(-0.16, Math.min(0.2, ((ty - eyeY) / layout.h) * 0.4)) * look;
    const basePitch = pitchForEyeOffset(lerp(eyeOffset, 0.06, zoom));
    const ease = 1 - Math.exp(-7 * dt);
    pose.yaw += (yaw - pose.yaw) * ease;
    pose.pitch += (basePitch + lift - pose.pitch) * ease;
    pose.roll += (yaw * -0.22 - pose.roll) * ease;

    if (time > blinkAt + 0.13) blinkAt = time + 2.4 + ((time * 7.3) % 3);
    const open = time > blinkAt ? 0.06 : 1;
    pose.open += (open - pose.open) * (1 - Math.exp(-34 * dt));

    const happy = time < happyUntil || zoom > 0.42 ? 1 : 0;
    pose.happy += (happy - pose.happy) * (1 - Math.exp(-13 * dt));
    spin += (spinTarget - spin) * (1 - Math.exp(-3.2 * dt));
  };

  const step = (dt: number, zoom: number) => {
    time += dt;
    maybeSpawn();
    for (const body of bodies) stepBody(body, dt);
    for (let i = dust.length - 1; i >= 0; i--) {
      const d = dust[i];
      d.age += dt;
      if (d.age >= d.life) {
        dust.splice(i, 1);
        continue;
      }
      const drag = Math.exp(-1.6 * dt);
      d.vx *= drag;
      d.vy = d.vy * drag + 26 * dt;
      d.x += d.vx * dt;
      d.y += d.vy * dt;
    }
    while (pulses.length && time - pulses[0] > 2.2) pulses.shift();
    stepFace(dt, zoom);
  };

  const drawRings = (x: number, y: number, r: number, alpha: number) => {
    ctx.lineWidth = 1;
    for (let i = 0; i < 5; i++) {
      const radius = r * (1.72 + i * 0.4 + Math.sin(time * 0.5 - i * 0.7) * 0.02);
      ctx.strokeStyle = `rgba(${palette.lightRgb}, ${((0.2 - i * 0.03) * alpha).toFixed(3)})`;
      ctx.beginPath();
      ctx.arc(x, y, radius, 0, Math.PI * 2);
      ctx.stroke();
    }
    for (const born of pulses) {
      const t = (time - born) / 2.2;
      ctx.lineWidth = 1 + (1 - t) * 5;
      ctx.strokeStyle = `rgba(${palette.lightRgb}, ${(0.34 * Math.pow(1 - t, 2) * alpha).toFixed(3)})`;
      ctx.beginPath();
      ctx.arc(x, y, r * (1 + (1 - Math.pow(1 - t, 2)) * 1.5), 0, Math.PI * 2);
      ctx.stroke();
    }
  };

  const draw = (zoom: number) => {
    const { w, h, dpr } = layout;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, w, h);

    if (progress >= HERO_COVERED_AT) {
      ctx.fillStyle = palette.page;
      ctx.fillRect(0, 0, w, h);
      return;
    }

    const fullR = Math.hypot(w, h) * 0.56;
    const r = layout.orbR * Math.pow(fullR / layout.orbR, zoom);
    const x = lerp(layout.orbX, w / 2, zoom);
    const y = lerp(layout.orbY, h / 2, zoom);
    const scenery = 1 - ramp(progress, 0.2, 0.36);

    if (scenery > 0) {
      drawRings(x, y, r, scenery);
      ctx.globalAlpha = scenery;
      // Horns end left of the headline, thick side down-left as in the logo.
      const tilt = Math.PI - 0.6 + Math.sin(time * 0.45) * 0.07 + pose.yaw * 0.16;
      drawCrescent(ctx, x, y, r, tilt + spin + zoom * 1.9, palette);
      ctx.globalAlpha = 1;
    }

    drawOrb(ctx, x, y, r, pose, palette);

    const dustAlpha = 1 - ramp(progress, 0.02, 0.12);
    for (const d of dust) {
      const t = d.age / d.life;
      ctx.fillStyle = `rgba(${palette.lightRgb}, ${((1 - t) * 0.95 * dustAlpha).toFixed(3)})`;
      ctx.beginPath();
      ctx.arc(d.x, d.y, d.size * (1 - t * 0.6), 0, Math.PI * 2);
      ctx.fill();
    }

    const cover = ramp(progress, 0.3, HERO_COVERED_AT - 0.04);
    if (cover > 0) {
      ctx.globalAlpha = cover;
      ctx.fillStyle = palette.page;
      ctx.beginPath();
      ctx.arc(x, y, r + 1, 0, Math.PI * 2);
      ctx.fill();
      ctx.globalAlpha = 1;
    }
  };

  const placeChips = () => {
    const fade = 1 - ramp(progress, 0.02, 0.12);
    for (const b of bodies) {
      let opacity = b.state === "idle" ? 0 : clamp01(b.age / 0.3);
      let scale = b.state === "held" ? 1.06 : 1;
      if (b.state === "orbiting") opacity = 1;
      if (b.state === "burning") {
        const t = clamp01(b.age / 0.36);
        opacity = 1 - t;
        scale = 1 - t * 0.35;
      }
      b.el.style.opacity = (opacity * fade).toFixed(3);
      b.el.style.pointerEvents = opacity * fade > 0.5 ? "auto" : "none";
      b.el.style.transform = `translate3d(${(b.x - b.w / 2).toFixed(1)}px, ${(b.y - 18).toFixed(1)}px, 0) rotate(${b.rot.toFixed(4)}rad) scale(${scale.toFixed(3)})`;
    }
  };

  const zoomFor = () => ramp(progress, 0.03, HERO_COVERED_AT);

  const render = () => {
    draw(zoomFor());
    placeChips();
  };

  const loop = (now: number) => {
    rafId = 0;
    const dt = lastTs ? Math.min(0.05, (now - lastTs) / 1000) : 0.016;
    lastTs = now;
    step(dt, zoomFor());
    render();
    if (visible && !document.hidden && progress < HERO_COVERED_AT) {
      rafId = requestAnimationFrame(loop);
    } else {
      lastTs = 0;
    }
  };

  const wake = () => {
    if (animate && !rafId) rafId = requestAnimationFrame(loop);
  };

  const resize = () => {
    layout = measure(stage, copyEl);
    canvas.width = Math.round(layout.w * layout.dpr);
    canvas.height = Math.round(layout.h * layout.dpr);
    for (const b of bodies) b.w = b.el.offsetWidth;
    render();
  };

  const toStage = (e: PointerEvent) => {
    const rect = stage.getBoundingClientRect();
    return { x: e.clientX - rect.left, y: e.clientY - rect.top };
  };

  const onPointerMove = (e: PointerEvent) => {
    const p = toStage(e);
    const dt = Math.max(0.008, (e.timeStamp - pointer.ts) / 1000);
    pointer.vx = lerp(pointer.vx, (p.x - pointer.x) / dt, 0.4);
    pointer.vy = lerp(pointer.vy, (p.y - pointer.y) / dt, 0.4);
    pointer.x = p.x;
    pointer.y = p.y;
    pointer.ts = e.timeStamp;
    pointer.movedAt = time;
  };

  const onPointerDown = (e: PointerEvent) => {
    // Touch keeps scrolling the page; only a mouse can grab.
    if (e.pointerType !== "mouse" || e.button !== 0 || progress > 0.1) return;
    if (!(e.target instanceof Element) || e.target.closest("a, button")) return;
    onPointerMove(e);
    const grabbed = bodies.find((b) => e.target instanceof Node && b.el.contains(e.target));
    if (grabbed) {
      e.preventDefault();
      held = grabbed;
      held.state = "held";
      held.el.dataset.caught = "false";
      return;
    }
    if (Math.hypot(pointer.x - layout.orbX, pointer.y - layout.orbY) < layout.orbR) {
      happyUntil = time + 1.1;
      spinTarget += Math.PI * 2;
      pulses.push(time);
    }
  };

  const onPointerUp = () => {
    if (!held) return;
    const speed = Math.hypot(pointer.vx, pointer.vy);
    const cap = speed > 900 ? 900 / speed : 1;
    held.vx = pointer.vx * cap;
    held.vy = pointer.vy * cap;
    held.age = 1;
    held.state = "falling";
    held = null;
  };

  const themeObserver = new MutationObserver(() => {
    palette = readPalette();
    render();
  });
  const sizeObserver = new ResizeObserver(resize);
  const viewObserver = new IntersectionObserver(([entry]) => {
    visible = entry?.isIntersecting ?? true;
    if (visible) wake();
  });

  resize();
  // Start mid-story: messages already falling and a few already in orbit.
  for (let t = 0; t < PREWARM_SEC; t += 1 / 60) step(1 / 60, 0);
  dust.length = 0;
  render();

  themeObserver.observe(document.documentElement, { attributeFilter: ["data-theme"] });
  sizeObserver.observe(stage);
  sizeObserver.observe(copyEl);
  if (animate) {
    viewObserver.observe(stage);
    window.addEventListener("pointermove", onPointerMove, { passive: true });
    window.addEventListener("pointerup", onPointerUp);
    window.addEventListener("pointercancel", onPointerUp);
    stage.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("visibilitychange", wake);
    wake();
  }

  return {
    setProgress: (next) => {
      progress = next;
      wake();
    },
    destroy: () => {
      cancelAnimationFrame(rafId);
      themeObserver.disconnect();
      sizeObserver.disconnect();
      viewObserver.disconnect();
      window.removeEventListener("pointermove", onPointerMove);
      window.removeEventListener("pointerup", onPointerUp);
      window.removeEventListener("pointercancel", onPointerUp);
      stage.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("visibilitychange", wake);
    },
  };
}
