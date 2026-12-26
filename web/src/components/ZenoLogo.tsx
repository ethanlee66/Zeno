import { useEffect, useId, useRef } from "react";
import { zenoReaction, type ZenoReactionKind } from "../configBus";
import { clamp, createLogoMotion, REST_POSE, type LogoPose } from "./zenoLogoMotion";

export interface ZenoLogoProps {
  size?: number; className?: string; animated?: boolean; trackCursor?: boolean;
  busy?: boolean; hovered?: boolean; pokeSignal?: number;
  listenReactions?: boolean; initialReaction?: ZenoReactionKind;
  /** Faded out behind something else: an observer still reports such a logo as on screen, so the parent has to say. */
  paused?: boolean;
}

function projectEyeOnSphere(alpha: number, beta: number, yaw: number, pitch: number, roll: number) {
  const cb = Math.cos(beta);
  let x = Math.sin(alpha) * cb, y = Math.sin(beta), z = Math.cos(alpha) * cb;
  const [cp, sp, cy, sy, cr, sr] = [Math.cos(pitch), Math.sin(pitch), Math.cos(yaw), Math.sin(yaw), Math.cos(roll), Math.sin(roll)];
  [y, z] = [y * cp + z * sp, -y * sp + z * cp];
  [x, z] = [x * cy + z * sy, -x * sy + z * cy];
  return { x: x * cr - y * sr, y: x * sr + y * cr, z };
}

const mapCursorAxis = (delta: number, negSpan: number, posSpan: number) =>
  Math.sign(delta) * Math.pow(clamp(Math.abs(delta) / (delta < 0 ? Math.max(48, negSpan) : Math.max(260, posSpan)), 0, 1), 0.68);

const ORB = { cx: 52.5, cy: 47.5, r: 27.5 };
const EYE = { azimuth: 0.34, w: 8.8, h: 19.0 };

export function ZenoLogo({ size = 34, className = "", animated = true, trackCursor = true, busy = false, hovered = false, pokeSignal = 0, listenReactions = false, initialReaction, paused = false }: ZenoLogoProps) {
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

  const propsRef = useRef({ busy, hovered, animated, trackCursor, paused });
  propsRef.current = { busy, hovered, animated, trackCursor, paused };
  const triggerPokeRef = useRef<((forced?: ZenoReactionKind) => void) | null>(null);
  const wakeRef = useRef<(() => void) | null>(null);
  const prevPokeRef = useRef(pokeSignal);

  useEffect(() => {
    if (pokeSignal !== prevPokeRef.current) { prevPokeRef.current = pokeSignal; triggerPokeRef.current?.(); }
    wakeRef.current?.();
  }, [pokeSignal, busy, hovered, paused]);
  useEffect(() => {
    if (!listenReactions) return;
    return zenoReaction.on((kind) => triggerPokeRef.current?.(kind));
  }, [listenReactions]);
  useEffect(() => {
    if (!initialReaction) return;
    const t = window.setTimeout(() => triggerPokeRef.current?.(initialReaction), 140);
    return () => window.clearTimeout(t);
  }, [initialReaction]);

  useEffect(() => {
    const svg = svgRef.current;
    if (!svg) return;
    const reduceMotion = !propsRef.current.animated || (typeof window !== "undefined" && window.matchMedia?.("(prefers-reduced-motion: reduce)").matches);

    const applyPose = ({ yaw, pitch, roll, leanX, bobY, sx, sy, eyeL, eyeR, happy, crescentDeg, glow }: LogoPose) => {
      crescentGroupRef.current?.setAttribute("transform", `rotate(${crescentDeg.toFixed(2)} 50 50)`);
      glowCircleRef.current?.setAttribute("opacity", glow.toFixed(3));
      orbGroupRef.current?.setAttribute("transform", `translate(${(ORB.cx + leanX).toFixed(2)} ${(ORB.cy + bobY).toFixed(2)}) scale(${sx.toFixed(4)} ${sy.toFixed(4)}) translate(${-ORB.cx} ${-ORB.cy})`);
      if (orbGradRef.current) { orbGradRef.current.setAttribute("fx", (46 - yaw * 12).toFixed(2)); orbGradRef.current.setAttribute("fy", (37 - pitch * 12).toFixed(2)); }
      const capOp = clamp(1 - happy * 1.4, 0, 1).toFixed(3), hapOp = clamp((happy - 0.15) * 1.35, 0, 1).toFixed(3);
      for (const i of [0, 1] as const) {
        const g = eyeGroups.current[i];
        if (!g) continue;
        const p = projectEyeOnSphere(i === 0 ? -EYE.azimuth : EYE.azimuth, 0, yaw, pitch, roll);
        const dx = clamp(Math.pow(Math.max(0.22, p.z), 0.72), 0.46, 1.0);
        const dy = clamp(0.84 + Math.max(0, p.z) * 0.16, 0.84, 1.0) * (i === 0 ? eyeL : eyeR);
        g.setAttribute("transform", `translate(${(ORB.cx + p.x * ORB.r * 0.82).toFixed(2)} ${(ORB.cy + p.y * ORB.r * 0.82).toFixed(2)}) rotate(${((roll * 180) / Math.PI - p.x * p.y * 14).toFixed(2)}) scale(${dx.toFixed(3)} ${dy.toFixed(3)})`);
        capsules.current[i]?.setAttribute("opacity", capOp);
        happys.current[i]?.setAttribute("opacity", hapOp);
      }
    };

    applyPose(REST_POSE);
    if (reduceMotion) return;

    const motion = createLogoMotion(performance.now());
    let rafId = 0, timer = 0, onScreen = false, px = 0, py = 0;
    let cachedRect: DOMRect | null = null, rectAt = 0;
    const pointer = () => {
      if (!propsRef.current.trackCursor) return null;
      const nowMs = performance.now();
      if (!cachedRect || nowMs - rectAt > 250) {
        cachedRect = svg.getBoundingClientRect();
        rectAt = nowMs;
      }
      if (cachedRect.width === 0 || cachedRect.height === 0) return null;
      const cx = cachedRect.left + cachedRect.width * 0.5, cy = cachedRect.top + cachedRect.height * 0.5;
      return { nx: mapCursorAxis(px - cx, cx + 24, window.innerWidth * 0.68), ny: mapCursorAxis(py - cy, cy + 24, window.innerHeight * 0.68) };
    };

    const wake = () => {
      window.clearTimeout(timer);
      if (!rafId && onScreen && !propsRef.current.paused && !document.hidden) rafId = requestAnimationFrame(tick);
    };
    const tick = (now: number) => {
      rafId = 0;
      const { pose, wait } = motion.step(now, { busy: propsRef.current.busy, hovered: propsRef.current.hovered, focused: document.hasFocus(), pointer });
      applyPose(pose);
      if (wait === 0) wake();
      else if (wait !== Infinity) timer = window.setTimeout(wake, wait);
    };

    wakeRef.current = wake;
    triggerPokeRef.current = (forced) => { motion.poke(forced); wake(); };
    const onMove = (e: MouseEvent) => {
      if (!onScreen || propsRef.current.paused || !propsRef.current.trackCursor) return;
      px = e.clientX; py = e.clientY; motion.pointerMoved(performance.now()); wake();
    };
    const onLeave = () => { motion.pointerLeft(); wake(); };
    const invalidateRect = () => { cachedRect = null; };
    const moveEv = "PointerEvent" in window ? "pointermove" : "mousemove";
    // Covers a logo that is scrolled away or not displayed.
    const observer = new IntersectionObserver((entries) => {
      onScreen = entries[entries.length - 1]!.isIntersecting;
      cachedRect = null;
      wake();
    });
    observer.observe(svg);
    if (trackCursor) {
      window.addEventListener(moveEv, onMove, { passive: true, capture: true });
      window.addEventListener("resize", invalidateRect, { passive: true });
      document.addEventListener("mouseleave", onLeave);
    }
    window.addEventListener("focus", wake);
    document.addEventListener("visibilitychange", wake);
    return () => {
      cancelAnimationFrame(rafId);
      window.clearTimeout(timer);
      observer.disconnect();
      if (trackCursor) {
        window.removeEventListener(moveEv, onMove, { capture: true });
        window.removeEventListener("resize", invalidateRect);
        document.removeEventListener("mouseleave", onLeave);
      }
      window.removeEventListener("focus", wake);
      document.removeEventListener("visibilitychange", wake);
      triggerPokeRef.current = null;
      wakeRef.current = null;
    };
  }, [trackCursor]);

  return (
    <svg ref={svgRef} width={size} height={size} viewBox="0 0 100 100" fill="none" xmlns="http://www.w3.org/2000/svg" aria-hidden="true" className={`zeno-logo-shadow shrink-0 select-none ${animated ? "will-change-transform" : ""} ${className}`}>
      <defs>
        <clipPath id={id("sq")}><path d="M50 0 C76 0,86 0,93 7 C100 14,100 24,100 50 C100 76,100 86,93 93 C86 100,76 100,50 100 C24 100,14 100,7 93 C0 86,0 76,0 50 C0 24,0 14,7 7 C14 0,24 0,50 0 Z" /></clipPath>
        <linearGradient id={id("bg")} x1="20" y1="0" x2="80" y2="100" gradientUnits="userSpaceOnUse"><stop offset="0%" stopColor="var(--logo-bg-start)" /><stop offset="52%" stopColor="var(--logo-bg-mid)" /><stop offset="100%" stopColor="var(--logo-bg-end)" /></linearGradient>
        <radialGradient id={id("glow")} cx="34" cy="66" r="46" gradientUnits="userSpaceOnUse"><stop offset="0%" stopColor="var(--logo-glow-start)" stopOpacity="0.85" /><stop offset="52%" stopColor="var(--logo-glow-mid)" stopOpacity="0.3" /><stop offset="100%" stopColor="var(--logo-bg-end)" stopOpacity="0" /></radialGradient>
        <linearGradient id={id("cgrad")} x1="16" y1="24" x2="76" y2="86" gradientUnits="userSpaceOnUse"><stop offset="0%" stopColor="var(--logo-crescent-start)" /><stop offset="48%" stopColor="var(--logo-crescent-mid)" /><stop offset="82%" stopColor="var(--logo-crescent-end)" /><stop offset="100%" stopColor="var(--logo-crescent-start)" /></linearGradient>
        <mask id={id("cmask")}><rect width="100" height="100" fill="white" /><circle cx="53.5" cy="46.5" r="39" fill="black" /></mask>
        <filter id={id("blur")} x="-25%" y="-25%" width="150%" height="150%"><feGaussianBlur stdDeviation="2.6" /></filter>
        <clipPath id={id("orbclip")}><circle cx={ORB.cx} cy={ORB.cy} r={ORB.r - 0.5} /></clipPath>
        <radialGradient ref={orbGradRef} id={id("orb")} cx="52.5" cy="47.5" fx="40" fy="35" r="30" gradientUnits="userSpaceOnUse"><stop offset="0%" stopColor="var(--logo-orb-0)" /><stop offset="52%" stopColor="var(--logo-orb-1)" /><stop offset="80%" stopColor="var(--logo-orb-2)" /><stop offset="93%" stopColor="var(--logo-orb-3)" /><stop offset="100%" stopColor="var(--logo-orb-4)" /></radialGradient>
        <radialGradient id={id("oshad")} cx="52.5" cy="51" r="30" gradientUnits="userSpaceOnUse"><stop offset="65%" stopColor="var(--logo-shadow)" stopOpacity="0.34" /><stop offset="100%" stopColor="var(--logo-shadow)" stopOpacity="0" /></radialGradient>
        <linearGradient id={id("eye")} x1="-4" y1="-9" x2="4" y2="9" gradientUnits="userSpaceOnUse"><stop offset="0%" stopColor="var(--logo-eye-0)" /><stop offset="45%" stopColor="var(--logo-eye-1)" /><stop offset="100%" stopColor="var(--logo-eye-2)" /></linearGradient>
      </defs>
      <g clipPath={`url(#${id("sq")})`}>
        <rect width="100" height="100" fill={`url(#${id("bg")})`} />
        <g ref={crescentGroupRef}>
          <circle ref={glowCircleRef} cx="34" cy="66" r="46" fill={`url(#${id("glow")})`} opacity="0.42" />
          <circle cx="49" cy="51" r="38" fill="var(--logo-glow-start)" fillOpacity="0.48" mask={`url(#${id("cmask")})`} filter={`url(#${id("blur")})`} />
          <circle cx="49" cy="51" r="38" fill={`url(#${id("cgrad")})`} mask={`url(#${id("cmask")})`} />
        </g>
        <g ref={orbGroupRef}>
          <circle cx="52.5" cy="50.5" r="29.5" fill={`url(#${id("oshad")})`} />
          <circle cx={ORB.cx} cy={ORB.cy} r={ORB.r} fill={`url(#${id("orb")})`} />
          <g clipPath={`url(#${id("orbclip")})`}>
            {[0, 1].map((i) => (
              <g key={i} ref={(el) => { eyeGroups.current[i] = el; }}>
                <rect ref={(el) => { capsules.current[i] = el; }} x={-EYE.w / 2} y={-EYE.h / 2} width={EYE.w} height={EYE.h} rx={EYE.w / 2} fill={`url(#${id("eye")})`} />
                <path ref={(el) => { happys.current[i] = el; }} d="M -5.4 1.8 Q 0 -5.6 5.4 1.8" stroke="var(--logo-eye-1)" strokeWidth="3.6" strokeLinecap="round" fill="none" opacity="0" />
              </g>
            ))}
          </g>
        </g>
        <path d="M50 0.75 C75.7 0.75,85.6 0.75,92.47 7.53 C99.25 14.4,99.25 24.3,99.25 50 C99.25 75.7,99.25 85.6,92.47 92.47 C85.6 99.25,75.7 99.25,50 99.25 C24.3 99.25,14.4 99.25,7.53 92.47 C0.75 85.6,0.75 75.7,0.75 50 C0.75 24.3,0.75 14.4,7.53 7.53 C14.4 0.75,24.3 0.75,50 0.75 Z" stroke="white" strokeOpacity="0.24" strokeWidth="1.2" />
      </g>
    </svg>
  );
}

export function ZenoGlyph({ className = "h-4 w-4" }: { className?: string }) {
  const uid = useId();
  return (
    <svg viewBox="0 0 24 24" fill="none" xmlns="http://www.w3.org/2000/svg" aria-hidden="true" className={`shrink-0 ${className}`}>
      <defs>
        <mask id={`${uid}-cm`}><rect width="24" height="24" fill="white" /><circle cx="13.4" cy="10.6" r="10.9" fill="black" /></mask>
        <mask id={`${uid}-em`}><rect width="24" height="24" fill="white" /><rect x="11.55" y="7.9" width="2.1" height="4.8" rx="1.05" fill="black" transform="rotate(-30 12.6 10.3)" /><rect x="15.35" y="6.35" width="1.65" height="4.2" rx="0.82" fill="black" transform="rotate(-30 16.18 8.45)" /></mask>
      </defs>
      <circle cx="11.6" cy="12.4" r="10.9" fill="currentColor" mask={`url(#${uid}-cm)`} />
      <circle cx="13.2" cy="10.8" r="7.0" fill="currentColor" mask={`url(#${uid}-em)`} />
    </svg>
  );
}
