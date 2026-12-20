import { useEffect, useId, useRef } from "react";

interface Spring {
  val: number;
  vel: number;
  target: number;
  k: number;
  d: number;
  lo?: number;
  hi?: number;
}

type SpringKey =
  | "yaw"
  | "pitch"
  | "roll"
  | "leanX"
  | "leanY"
  | "sx"
  | "sy"
  | "hop"
  | "eyeL"
  | "eyeR"
  | "happy"
  | "glow"
  | "crescentExtra";

type ReactionKind = "none" | "happy_orbit" | "wink" | "curious";

const clamp = (v: number, lo: number, hi: number) =>
  v < lo ? lo : v > hi ? hi : v;

const mk = (
  val: number,
  k: number,
  d: number,
  lo?: number,
  hi?: number
): Spring => ({ val, vel: 0, target: val, k, d, lo, hi });

const stepSpring = (s: Spring, dt: number) => {
  s.vel += ((s.target - s.val) * s.k - s.vel * s.d) * dt;
  s.val += s.vel * dt;
  return s.lo !== undefined && s.hi !== undefined
    ? clamp(s.val, s.lo, s.hi)
    : s.val;
};

function projectEyeOnSphere(
  alpha: number,
  beta: number,
  yaw: number,
  pitch: number,
  roll: number
) {
  const cb = Math.cos(beta);
  let x = Math.sin(alpha) * cb;
  let y = Math.sin(beta);
  let z = Math.cos(alpha) * cb;
  const cp = Math.cos(pitch);
  const sp = Math.sin(pitch);
  const cy = Math.cos(yaw);
  const sy = Math.sin(yaw);
  const cr = Math.cos(roll);
  const sr = Math.sin(roll);
  [y, z] = [y * cp + z * sp, -y * sp + z * cp];
  [x, z] = [x * cy + z * sy, -x * sy + z * cy];
  return { x: x * cr - y * sr, y: x * sr + y * cr, z };
}

const mapCursorAxis = (delta: number, negSpan: number, posSpan: number) =>
  Math.sign(delta) *
  Math.pow(
    clamp(
      Math.abs(delta) /
        (delta < 0 ? Math.max(48, negSpan) : Math.max(260, posSpan)),
      0,
      1
    ),
    0.68
  );

const REST = { yaw: 0.44, pitch: -0.24, roll: -0.34 };
const ORB = { cx: 52.5, cy: 47.5, r: 27.5 };
const EYE = { azimuth: 0.34, w: 8.8, h: 19.0 };
const GLANCES = [
  { y: 0.58, p: -0.02, r: -0.24 },
  { y: 0.14, p: 0.24, r: -0.1 },
  { y: -0.24, p: -0.18, r: 0.16 },
  { y: 0.46, p: -0.26, r: -0.34 },
];
const POKE_ORDER: ReactionKind[] = ["happy_orbit", "wink", "curious"];

export function InteractiveZenoLogo({
  size = 48,
  className = "",
  pokeSignal = 0,
  hovered = false,
}: {
  size?: number;
  className?: string;
  pokeSignal?: number;
  hovered?: boolean;
}) {
  const uid = useId();
  const id = (k: string) => `${uid}-${k}`;
  const svgRef = useRef<SVGSVGElement | null>(null);
  const crescentGroupRef = useRef<SVGGElement | null>(null);
  const glowCircleRef = useRef<SVGCircleElement | null>(null);
  const orbGroupRef = useRef<SVGGElement | null>(null);
  const orbGradRef = useRef<SVGRadialGradientElement | null>(null);
  const eyeGroups = useRef<Array<SVGGElement | null>>([null, null]);
  const capsules = useRef<Array<SVGRectElement | null>>([null, null]);
  const happys = useRef<Array<SVGPathElement | null>>([null, null]);

  const hoveredRef = useRef(hovered);
  hoveredRef.current = hovered;
  const triggerPokeRef = useRef<(() => void) | null>(null);
  const prevPokeRef = useRef(pokeSignal);

  useEffect(() => {
    if (pokeSignal !== prevPokeRef.current) {
      prevPokeRef.current = pokeSignal;
      triggerPokeRef.current?.();
    }
  }, [pokeSignal]);

  useEffect(() => {
    const svg = svgRef.current;
    if (!svg) return;
    const reduceMotion =
      typeof window !== "undefined" &&
      window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;

    const applyPose = (
      yaw: number,
      pitch: number,
      roll: number,
      leanX: number,
      bobY: number,
      sx: number,
      sy: number,
      eyeL: number,
      eyeR: number,
      happy: number,
      cDeg: number,
      glow: number
    ) => {
      crescentGroupRef.current?.setAttribute(
        "transform",
        `rotate(${cDeg.toFixed(2)} 50 50)`
      );
      glowCircleRef.current?.setAttribute("opacity", glow.toFixed(3));
      orbGroupRef.current?.setAttribute(
        "transform",
        `translate(${(ORB.cx + leanX).toFixed(2)} ${(ORB.cy + bobY).toFixed(2)}) scale(${sx.toFixed(4)} ${sy.toFixed(4)}) translate(${-ORB.cx} ${-ORB.cy})`
      );
      if (orbGradRef.current) {
        orbGradRef.current.setAttribute("fx", (46 - yaw * 12).toFixed(2));
        orbGradRef.current.setAttribute("fy", (37 - pitch * 12).toFixed(2));
      }
      const capOp = clamp(1 - happy * 1.4, 0, 1).toFixed(3);
      const hapOp = clamp((happy - 0.15) * 1.35, 0, 1).toFixed(3);
      for (const i of [0, 1] as const) {
        const g = eyeGroups.current[i];
        if (!g) continue;
        const p = projectEyeOnSphere(
          i === 0 ? -EYE.azimuth : EYE.azimuth,
          0,
          yaw,
          pitch,
          roll
        );
        const dx = clamp(Math.pow(Math.max(0.22, p.z), 0.72), 0.46, 1.0);
        const dy =
          clamp(0.84 + Math.max(0, p.z) * 0.16, 0.84, 1.0) *
          (i === 0 ? eyeL : eyeR);
        g.setAttribute(
          "transform",
          `translate(${(ORB.cx + p.x * ORB.r * 0.82).toFixed(2)} ${(ORB.cy + p.y * ORB.r * 0.82).toFixed(2)}) rotate(${((roll * 180) / Math.PI - p.x * p.y * 14).toFixed(2)}) scale(${dx.toFixed(3)} ${dy.toFixed(3)})`
        );
        capsules.current[i]?.setAttribute("opacity", capOp);
        happys.current[i]?.setAttribute("opacity", hapOp);
      }
    };

    applyPose(REST.yaw, REST.pitch, REST.roll, 0, 0, 1, 1, 1, 1, 0, 0, 0.46);
    if (reduceMotion) return;

    const sp: Record<SpringKey, Spring> = {
      yaw: mk(REST.yaw, 150, 18),
      pitch: mk(REST.pitch, 150, 18),
      roll: mk(REST.roll, 110, 16),
      leanX: mk(0, 130, 16),
      leanY: mk(0, 130, 16),
      sx: mk(1, 170, 14),
      sy: mk(1, 170, 14),
      hop: mk(0, 150, 12),
      eyeL: mk(1, 420, 26, 0.06, 1.15),
      eyeR: mk(1, 420, 26, 0.06, 1.15),
      happy: mk(0, 180, 18, 0, 1),
      glow: mk(0.46, 45, 10, 0.24, 0.88),
      crescentExtra: mk(0, 52, 11),
    };

    let elapsed = 0;
    let lastTs = performance.now();
    let rafId = 0;
    let nextBlinkAt = 2.4 + Math.random() * 2.2;
    let blinkPhase = 0;
    let blinkTimer = 0;
    let doubleBlink = false;
    let hoverWinkTimer = 0;
    let nextGlanceAt = 4.5 + Math.random() * 3.0;
    let glanceEndAt = 0;
    let glance = { y: REST.yaw, p: REST.pitch, r: REST.roll };
    let reaction: ReactionKind = "none";
    let reactionAge = 0;
    let reactionCycle = 0;
    let wasHovered = false;
    let pointerActive = false;
    let pointerLastMove = -20;
    let px = 0;
    let py = 0;
    let visible = true;

    const io = new IntersectionObserver(
      (entries) => {
        if (entries[0]) visible = entries[0].isIntersecting;
      },
      { threshold: 0.05 }
    );
    io.observe(svg);

    triggerPokeRef.current = () => {
      reaction = POKE_ORDER[reactionCycle++ % POKE_ORDER.length];
      reactionAge = 0;
      if (reaction === "wink") {
        sp.sx.vel += 2.2;
        sp.sy.vel -= 2.0;
        sp.hop.vel -= 24;
      } else if (reaction === "happy_orbit") {
        sp.sx.vel += 2.8;
        sp.sy.vel -= 2.4;
        sp.hop.vel -= 34;
        sp.crescentExtra.target += 360;
      } else if (reaction === "curious") {
        sp.hop.vel -= 16;
      }
    };

    const rec = (x: number, y: number) => {
      px = x;
      py = y;
      pointerActive = true;
      pointerLastMove = elapsed;
    };
    const onPM = (e: PointerEvent) => rec(e.clientX, e.clientY);
    const onLeave = () => {
      pointerActive = false;
    };
    window.addEventListener("pointermove", onPM, { passive: true });
    document.addEventListener("mouseleave", onLeave);

    const tick = (now: number) => {
      rafId = requestAnimationFrame(tick);
      if (document.hidden || !visible) {
        lastTs = now;
        return;
      }
      const dt = clamp((now - lastTs) / 1000, 0.001, 0.05);
      lastTs = now;
      elapsed += dt;

      const isHovered = hoveredRef.current;
      if (isHovered && !wasHovered && reaction === "none") {
        sp.sx.vel += 1.4;
        sp.sy.vel -= 1.2;
        sp.hop.vel -= 15;
        hoverWinkTimer = 0.24;
      }
      wasHovered = isHovered;
      if (hoverWinkTimer > 0) hoverWinkTimer = Math.max(0, hoverWinkTimer - dt);

      let tYaw = REST.yaw;
      let tPitch = REST.pitch;
      let tRoll = REST.roll;
      let tLeanX = 0;
      let tLeanY = 0;
      let tEyeL = 1;
      let tEyeR = 1;
      let tHappy = 0;
      let tScale = isHovered ? 1.05 : 1.0;
      let tracking = false;

      if (pointerActive && elapsed - pointerLastMove < 8.0 && reaction === "none") {
        const r = svg.getBoundingClientRect();
        if (r.width > 0 && r.height > 0) {
          tracking = true;
          const cx = r.left + r.width * 0.5;
          const cy = r.top + r.height * 0.5;
          const nx = mapCursorAxis(px - cx, cx + 24, window.innerWidth * 0.68);
          const ny = mapCursorAxis(py - cy, cy + 24, window.innerHeight * 0.68);
          tYaw = clamp(nx * 0.68, -0.66, 0.68);
          tPitch = clamp(ny * 0.46, -0.44, 0.46);
          tRoll = clamp(-nx * 0.14 + nx * ny * 0.14, -0.24, 0.24);
          tLeanX = nx * 2.8;
          tLeanY = ny * 2.6;
        }
      }

      if (!tracking && reaction === "none") {
        if (elapsed > nextGlanceAt) {
          glance = GLANCES[Math.floor(Math.random() * GLANCES.length)];
          glanceEndAt = elapsed + 1.3 + Math.random() * 1.1;
          nextGlanceAt = glanceEndAt + 3.8 + Math.random() * 3.8;
        }
        if (elapsed < glanceEndAt) {
          tYaw = glance.y;
          tPitch = glance.p;
          tRoll = glance.r;
        }
      }

      if (reaction === "none") {
        if (hoverWinkTimer > 0) {
          tEyeR = 0.08;
        } else if (blinkPhase === 0 && elapsed >= nextBlinkAt) {
          blinkPhase = 1;
          blinkTimer = 0;
          doubleBlink = Math.random() < 0.25;
        } else if (blinkPhase === 1) {
          blinkTimer += dt;
          if (
            blinkTimer < 0.105 ||
            (doubleBlink && blinkTimer >= 0.21 && blinkTimer < 0.31)
          ) {
            tEyeL = 0.08;
            tEyeR = 0.08;
          } else if (!(doubleBlink && blinkTimer < 0.21)) {
            blinkPhase = 0;
            nextBlinkAt = elapsed + 2.6 + Math.random() * 3.0;
          }
        }
      } else {
        reactionAge += dt;
        if (reaction === "wink") {
          tYaw = 0.24;
          tPitch = -0.1;
          tRoll = -0.18;
          tScale = 1.06;
          if (reactionAge < 0.34) {
            tEyeL = 1.04;
            tEyeR = 0.08;
          }
          if (reactionAge > 0.56) reaction = "none";
        } else if (reaction === "happy_orbit") {
          tYaw = 0.18;
          tPitch = -0.12;
          tRoll = -0.2;
          tScale = 1.07;
          tHappy = reactionAge < 0.92 ? 1 : 0;
          if (reactionAge > 1.15) reaction = "none";
        } else if (reactionAge < 0.42) {
          tYaw = -0.45;
          tPitch = -0.1;
          tRoll = 0.2;
        } else if (reactionAge < 0.92) {
          tYaw = 0.56;
          tPitch = -0.18;
          tRoll = -0.32;
          if (reactionAge > 0.55 && reactionAge < 0.67) {
            tEyeL = 0.08;
            tEyeR = 0.08;
          }
        } else {
          reaction = "none";
        }
      }

      sp.yaw.target = tYaw;
      sp.pitch.target = tPitch;
      sp.roll.target = tRoll;
      sp.leanX.target = tLeanX;
      sp.leanY.target = tLeanY;
      sp.sx.target = tScale;
      sp.sy.target = tScale;
      sp.hop.target = 0;
      sp.eyeL.target = tEyeL;
      sp.eyeR.target = tEyeR;
      sp.happy.target = tHappy;
      sp.glow.target =
        isHovered || reaction !== "none"
          ? 0.68
          : 0.46 + Math.sin(elapsed * 1.5) * 0.08;

      const yaw = stepSpring(sp.yaw, dt);
      const pitch = stepSpring(sp.pitch, dt);
      const roll = stepSpring(sp.roll, dt);
      const bobY =
        Math.sin(elapsed * 1.7) * 1.2 +
        stepSpring(sp.leanY, dt) +
        stepSpring(sp.hop, dt) * 0.14;
      const cDeg =
        stepSpring(sp.crescentExtra, dt) +
        Math.sin(elapsed * 0.8) * 5.2 +
        clamp((yaw - REST.yaw) * -10 + (pitch - REST.pitch) * 8, -14, 14);

      applyPose(
        yaw,
        pitch,
        roll,
        stepSpring(sp.leanX, dt),
        bobY,
        stepSpring(sp.sx, dt),
        stepSpring(sp.sy, dt),
        stepSpring(sp.eyeL, dt),
        stepSpring(sp.eyeR, dt),
        stepSpring(sp.happy, dt),
        cDeg,
        stepSpring(sp.glow, dt)
      );
    };

    rafId = requestAnimationFrame(tick);
    return () => {
      cancelAnimationFrame(rafId);
      io.disconnect();
      window.removeEventListener("pointermove", onPM);
      document.removeEventListener("mouseleave", onLeave);
      triggerPokeRef.current = null;
    };
  }, []);

  return (
    <svg
      ref={svgRef}
      width={size}
      height={size}
      viewBox="0 0 100 100"
      fill="none"
      xmlns="http://www.w3.org/2000/svg"
      aria-hidden="true"
      className={`zeno-logo-drop shrink-0 select-none ${className}`}
    >
      <defs>
        <clipPath id={id("sq")}>
          <path d="M50 0 C76 0,86 0,93 7 C100 14,100 24,100 50 C100 76,100 86,93 93 C86 100,76 100,50 100 C24 100,14 100,7 93 C0 86,0 76,0 50 C0 24,0 14,7 7 C14 0,24 0,50 0 Z" />
        </clipPath>
        <linearGradient id={id("bg")} x1="20" y1="0" x2="80" y2="100" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="var(--logo-bg-start)" />
          <stop offset="52%" stopColor="var(--logo-bg-mid)" />
          <stop offset="100%" stopColor="var(--logo-bg-end)" />
        </linearGradient>
        <radialGradient id={id("glow")} cx="34" cy="66" r="46" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="var(--logo-glow-start)" stopOpacity="0.85" />
          <stop offset="52%" stopColor="var(--logo-glow-mid)" stopOpacity="0.3" />
          <stop offset="100%" stopColor="var(--logo-bg-end)" stopOpacity="0" />
        </radialGradient>
        <linearGradient id={id("cgrad")} x1="16" y1="24" x2="76" y2="86" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="var(--logo-crescent-start)" />
          <stop offset="48%" stopColor="var(--logo-crescent-mid)" />
          <stop offset="82%" stopColor="var(--logo-crescent-end)" />
          <stop offset="100%" stopColor="var(--logo-crescent-start)" />
        </linearGradient>
        <mask id={id("cmask")}>
          <rect width="100" height="100" fill="white" />
          <circle cx="53.5" cy="46.5" r="39" fill="black" />
        </mask>
        <filter id={id("blur")} x="-25%" y="-25%" width="150%" height="150%">
          <feGaussianBlur stdDeviation="2.6" />
        </filter>
        <clipPath id={id("orbclip")}>
          <circle cx={ORB.cx} cy={ORB.cy} r={ORB.r - 0.5} />
        </clipPath>
        <radialGradient ref={orbGradRef} id={id("orb")} cx="52.5" cy="47.5" fx="40" fy="35" r="30" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="var(--logo-orb-0)" />
          <stop offset="52%" stopColor="var(--logo-orb-1)" />
          <stop offset="80%" stopColor="var(--logo-orb-2)" />
          <stop offset="93%" stopColor="var(--logo-orb-3)" />
          <stop offset="100%" stopColor="var(--logo-orb-4)" />
        </radialGradient>
        <radialGradient id={id("oshad")} cx="52.5" cy="51" r="30" gradientUnits="userSpaceOnUse">
          <stop offset="65%" stopColor="var(--logo-shadow)" stopOpacity="0.34" />
          <stop offset="100%" stopColor="var(--logo-shadow)" stopOpacity="0" />
        </radialGradient>
        <linearGradient id={id("eye")} x1="-4" y1="-9" x2="4" y2="9" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="var(--logo-eye-0)" />
          <stop offset="45%" stopColor="var(--logo-eye-1)" />
          <stop offset="100%" stopColor="var(--logo-eye-2)" />
        </linearGradient>
      </defs>
      <g clipPath={`url(#${id("sq")})`}>
        <rect width="100" height="100" fill={`url(#${id("bg")})`} />
        <g ref={crescentGroupRef}>
          <circle ref={glowCircleRef} cx="34" cy="66" r="46" fill={`url(#${id("glow")})`} opacity="0.46" />
          <circle cx="49" cy="51" r="38" fill="var(--logo-glow-start)" fillOpacity="0.48" mask={`url(#${id("cmask")})`} filter={`url(#${id("blur")})`} />
          <circle cx="49" cy="51" r="38" fill={`url(#${id("cgrad")})`} mask={`url(#${id("cmask")})`} />
        </g>
        <g ref={orbGroupRef}>
          <circle cx="52.5" cy="50.5" r="29.5" fill={`url(#${id("oshad")})`} />
          <circle cx={ORB.cx} cy={ORB.cy} r={ORB.r} fill={`url(#${id("orb")})`} />
          <g clipPath={`url(#${id("orbclip")})`}>
            {[0, 1].map((i) => (
              <g
                key={i}
                ref={(el) => {
                  eyeGroups.current[i] = el;
                }}
              >
                <rect
                  ref={(el) => {
                    capsules.current[i] = el;
                  }}
                  x={-EYE.w / 2}
                  y={-EYE.h / 2}
                  width={EYE.w}
                  height={EYE.h}
                  rx={EYE.w / 2}
                  fill={`url(#${id("eye")})`}
                />
                <path
                  ref={(el) => {
                    happys.current[i] = el;
                  }}
                  d="M -5.4 1.8 Q 0 -5.6 5.4 1.8"
                  stroke="var(--logo-eye-1)"
                  strokeWidth="3.6"
                  strokeLinecap="round"
                  fill="none"
                  opacity="0"
                />
              </g>
            ))}
          </g>
        </g>
        <path
          d="M50 0.75 C75.7 0.75,85.6 0.75,92.47 7.53 C99.25 14.4,99.25 24.3,99.25 50 C99.25 75.7,99.25 85.6,92.47 92.47 C85.6 99.25,75.7 99.25,50 99.25 C24.3 99.25,14.4 99.25,7.53 92.47 C0.75 85.6,0.75 75.7,0.75 50 C0.75 24.3,0.75 14.4,7.53 7.53 C14.4 0.75,24.3 0.75,50 0.75 Z"
          stroke="white"
          strokeOpacity="0.26"
          strokeWidth="1.2"
        />
      </g>
    </svg>
  );
}
