import { useEffect, useId, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type Ref } from "react";
import { zenoReaction, type ZenoReactionKind } from "../configBus";
import { detailFor, logoMarkup, logoPainter } from "../logo/logoDrawing";
import type { Line, LogoSign, Point } from "../logo/logoLine";
import type { LogoStyle } from "../logo/logoStyle";
import { clamp, createLogoMotion, restingPose, type LogoMotion } from "../logo/zenoLogoMotion";
import { useLogoStyle } from "../utils/appearance";

export interface ZenoLogoHandle {
  /** Shows the line a hand is drawing; null: the hand let go. */
  draw: (next: { line: Line; tip: Point } | null) => void;
  poke: () => void;
  suitUp: () => void;
}

export interface ZenoLogoProps {
  size?: number; className?: string; animated?: boolean; trackCursor?: boolean;
  busy?: boolean;
  /** What the line turns into. `done` lasts a moment; with `brief` the others do too. */
  sign?: LogoSign | null;
  brief?: boolean;
  /** News shows its sign first and then a face. Otherwise the face comes at once. */
  signFirst?: boolean;
  /** When something was last finished elsewhere, in ms: a later time than before is news. */
  finishedAt?: number;
  sleepy?: boolean;
  expressive?: boolean;
  visorOpen?: boolean;
  hovered?: boolean; pokeSignal?: number;
  listenReactions?: boolean; initialReaction?: ZenoReactionKind;
  /** Faded out behind something else: an observer still reports such a logo as on screen, so the parent has to say. */
  paused?: boolean;
  /** Another look than the chosen one. */
  look?: LogoStyle;
  ref?: Ref<ZenoLogoHandle>;
}

const mapCursorAxis = (delta: number, negSpan: number, posSpan: number) =>
  Math.sign(delta) * Math.pow(clamp(Math.abs(delta) / (delta < 0 ? Math.max(48, negSpan) : Math.max(260, posSpan)), 0, 1), 0.68);

export function ZenoLogo({
  size = 34, className = "", animated = true, trackCursor = true, busy = false, sign = null, brief = false, signFirst = false, finishedAt = 0, sleepy = false, expressive = false, visorOpen = false, hovered = false, pokeSignal = 0,
  listenReactions = false, initialReaction, paused = false, look, ref,
}: ZenoLogoProps) {
  const chosen = useLogoStyle(), style = look ?? chosen;
  const id = `zl${useId().replace(/[^\w-]/g, "")}`;
  const detail = detailFor(size);
  // A sign that lasts only a moment is not shown by a logo that stands still.
  const stillSign = sign === "done" || brief ? null : sign;
  const markup = useMemo(() => logoMarkup(style, id, detail), [style, id, detail]);
  const html = useMemo(() => ({ __html: markup }), [markup]);
  const svgRef = useRef<SVGSVGElement | null>(null);
  // Once a logo has moved it may finish; one that never does has no loop, no observer and no listeners.
  const [moves, setMoves] = useState(animated);
  if (animated && !moves) setMoves(true);

  const faces = signFirst ? "after" as const : "instead" as const, small = detail === "coarse";
  const latest = useRef({ style, sign, busy, brief, faces, small, sleepy, expressive, visorOpen, hovered, quiet: !animated, paused, trackCursor });
  latest.current = { style, sign, busy, brief, faces, small, sleepy, expressive, visorOpen, hovered, quiet: !animated, paused, trackCursor };
  const motionRef = useRef<LogoMotion | null>(null);
  const paintRef = useRef<ReturnType<typeof logoPainter> | null>(null);
  const wakeRef = useRef<(() => void) | null>(null);
  const pokeRef = useRef<(kind?: ZenoReactionKind) => void>(() => {});
  const prevPoke = useRef(pokeSignal);
  const lastFinished = useRef(Math.max(finishedAt, Date.now()));

  // Before the browser paints: new markup has no line and no eyes until a pose is put in. A new line alone does not change the markup.
  useLayoutEffect(() => {
    const paint = logoPainter(svgRef.current!, detail, style);
    paintRef.current = paint;
    const now = performance.now();
    if (motionRef.current) { motionRef.current.setStyle(style, now); paint(motionRef.current.step(now, { busy, hovered, focused: false, quiet: true, brief, faces, small, sleepy, expressive, visorOpen, pointer: () => null }).pose); }
    else paint(restingPose(style, stillSign, visorOpen));
  }, [markup, style]);

  useEffect(() => {
    if (pokeSignal !== prevPoke.current) { prevPoke.current = pokeSignal; pokeRef.current(); }
    motionRef.current?.setSign(sign, performance.now());
    if (finishedAt > lastFinished.current) { lastFinished.current = finishedAt; motionRef.current?.finished(performance.now()); }
    if (!motionRef.current) paintRef.current?.(restingPose(latest.current.style, stillSign, latest.current.visorOpen));
    wakeRef.current?.();
  }, [pokeSignal, sign, finishedAt, busy, brief, faces, sleepy, expressive, visorOpen, hovered, animated, paused, markup, style]);
  useEffect(() => {
    const off = listenReactions ? zenoReaction.on((kind) => pokeRef.current(kind)) : undefined;
    const t = initialReaction ? window.setTimeout(() => pokeRef.current(initialReaction), 140) : 0;
    return () => { off?.(); window.clearTimeout(t); };
  }, [listenReactions, initialReaction]);
  useImperativeHandle(ref, () => ({
    draw: (next) => { motionRef.current?.draw(next); wakeRef.current?.(); },
    poke: () => pokeRef.current(),
    suitUp: () => { motionRef.current?.suitUp(performance.now()); wakeRef.current?.(); },
  }), []);

  useEffect(() => {
    const svg = svgRef.current;
    if (!svg || !moves || window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;
    const motion = createLogoMotion(performance.now(), latest.current.style, latest.current.sign);
    motionRef.current = motion;
    let rafId = 0, timer = 0, onScreen = false, px = 0, py = 0;
    let cachedRect: DOMRect | null = null, rectAt = 0;
    const pointer = () => {
      if (!latest.current.trackCursor) return null;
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
      if (!rafId && onScreen && !latest.current.paused && !document.hidden) rafId = requestAnimationFrame(tick);
    };
    const tick = (now: number) => {
      rafId = 0;
      const { pose, wait } = motion.step(now, { ...latest.current, focused: document.hasFocus(), pointer });
      paintRef.current?.(pose);
      if (wait === 0) wake();
      else if (wait !== Infinity) timer = window.setTimeout(wake, wait);
    };

    wakeRef.current = wake;
    pokeRef.current = (kind) => { motion.poke(kind, performance.now()); wake(); };
    const onMove = (e: MouseEvent) => {
      if (!onScreen || latest.current.paused) return;
      px = e.clientX; py = e.clientY; motion.pointerMoved(performance.now()); wake();
    };
    const onKey = () => { motion.touched(performance.now()); wake(); };
    const onLeave = () => { motion.pointerLeft(); wake(); };
    const invalidateRect = () => { cachedRect = null; };
    // Covers a logo that is scrolled away or not displayed.
    const observer = new IntersectionObserver((entries) => {
      onScreen = entries[entries.length - 1]!.isIntersecting;
      cachedRect = null;
      wake();
    });
    observer.observe(svg);
    const listening = new AbortController(), { signal } = listening;
    if (trackCursor) {
      window.addEventListener("pointermove", onMove, { passive: true, capture: true, signal });
      window.addEventListener("resize", invalidateRect, { passive: true, signal });
      document.addEventListener("mouseleave", onLeave, { signal });
      if (sleepy) window.addEventListener("keydown", onKey, { passive: true, capture: true, signal });
    }
    window.addEventListener("focus", wake, { signal });
    document.addEventListener("visibilitychange", wake, { signal });
    return () => {
      cancelAnimationFrame(rafId);
      window.clearTimeout(timer);
      observer.disconnect();
      listening.abort();
      pokeRef.current = () => {};
      wakeRef.current = motionRef.current = null;
    };
  }, [moves, trackCursor, sleepy]);

  const halo = { "--logo-halo": `${style.tile}40` } as CSSProperties;
  return (
    <svg
      ref={svgRef} style={halo} width={size} height={size} viewBox="0 0 100 100" fill="none" xmlns="http://www.w3.org/2000/svg" aria-hidden="true"
      className={`zeno-logo-shadow shrink-0 select-none ${moves ? "will-change-transform" : ""} ${className}`} dangerouslySetInnerHTML={html}
    />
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
