import { useCallback, useEffect, useRef, useState } from "react";
import {
  CURSOR_SEGMENTS,
  DEMO_REDUCED_MOTION_DEFAULT_MS,
  DEMO_TOTAL_MS,
} from "./demoScenario";

interface Point {
  x: number;
  y: number;
}

function easeInOutCubic(x: number): number {
  return x < 0.5 ? 4 * x * x * x : 1 - Math.pow(-2 * x + 2, 3) / 2;
}

function quadraticBezierPoint(p0: Point, p1: Point, arcOffset: number, u: number): Point {
  const mx = (p0.x + p1.x) * 0.5;
  const my = (p0.y + p1.y) * 0.5;
  const dx = p1.x - p0.x;
  const dy = p1.y - p0.y;
  const len = Math.hypot(dx, dy) || 1;
  // Perpendicular normal for subtle human wrist arc
  const nx = -dy / len;
  const ny = dx / len;
  const cx = mx + nx * arcOffset;
  const cy = my + ny * arcOffset;

  const inv = 1 - u;
  return {
    x: inv * inv * p0.x + 2 * inv * u * cx + u * u * p1.x,
    y: inv * inv * p0.y + 2 * inv * u * cy + u * u * p1.y,
  };
}

/** `active` holds playback while the stage is in view but not revealed yet. */
export function useCursorDemo(active: boolean) {
  const prefersReducedMotion =
    typeof window !== "undefined" &&
    window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;

  const [timeMs, setTimeMs] = useState<number>(() =>
    prefersReducedMotion ? DEMO_REDUCED_MOTION_DEFAULT_MS : 0
  );
  const [isPlaying, setIsPlaying] = useState<boolean>(() => !prefersReducedMotion);
  const [isDragging, setIsDragging] = useState<boolean>(false);

  const stageRef = useRef<HTMLDivElement | null>(null);
  const cursorRef = useRef<HTMLDivElement | null>(null);
  const anchorCacheRef = useRef<Map<string, Point>>(new Map());
  const timeRef = useRef<number>(timeMs);
  const visibleRef = useRef<boolean>(true);

  timeRef.current = timeMs;

  const getParkPoint = useCallback((stage: HTMLElement): Point => {
    return {
      x: stage.offsetWidth * 0.72,
      y: stage.offsetHeight * 0.76,
    };
  }, []);

  const resolveAnchor = useCallback(
    (targetId: string, fx = 0.5, fy = 0.5): Point => {
      const stage = stageRef.current;
      if (!stage) return { x: 240, y: 180 };
      if (targetId === "park") return getParkPoint(stage);

      const el = stage.querySelector<HTMLElement>(`[data-demo-target="${targetId}"]`);
      if (el) {
        const sr = stage.getBoundingClientRect();
        const er = el.getBoundingClientRect();
        if (sr.width > 0 && er.width > 0) {
          const scaleX = stage.offsetWidth / sr.width;
          const scaleY = stage.offsetHeight / sr.height;
          const pt: Point = {
            x: (er.left - sr.left + er.width * fx) * scaleX,
            y: (er.top - sr.top + er.height * fy) * scaleY,
          };
          anchorCacheRef.current.set(targetId, pt);
          return pt;
        }
      }

      return anchorCacheRef.current.get(targetId) ?? getParkPoint(stage);
    },
    [getParkPoint]
  );

  const computeCursorPosition = useCallback(
    (t: number): Point => {
      const stage = stageRef.current;
      let lastPoint = stage ? getParkPoint(stage) : { x: 320, y: 220 };
      let lastTarget = "park";
      let lastFx = 0.5;
      let lastFy = 0.5;

      for (const seg of CURSOR_SEGMENTS) {
        const toFx = seg.fx ?? 0.5;
        const toFy = seg.fy ?? 0.5;

        if (t >= seg.t1) {
          lastPoint = resolveAnchor(seg.to, toFx, toFy);
          lastTarget = seg.to;
          lastFx = toFx;
          lastFy = toFy;
          continue;
        }

        if (t >= seg.t0) {
          const fromPt =
            seg.from === lastTarget
              ? resolveAnchor(lastTarget, lastFx, lastFy)
              : resolveAnchor(seg.from, 0.5, 0.5);
          const toPt = resolveAnchor(seg.to, toFx, toFy);
          const u = easeInOutCubic((t - seg.t0) / Math.max(1, seg.t1 - seg.t0));
          return quadraticBezierPoint(fromPt, toPt, seg.arc ?? 0, u);
        }

        break;
      }

      return resolveAnchor(lastTarget, lastFx, lastFy) ?? lastPoint;
    },
    [getParkPoint, resolveAnchor]
  );

  const syncCursorDom = useCallback(
    (t: number) => {
      const cursorEl = cursorRef.current;
      const stage = stageRef.current;
      if (!cursorEl) return;
      const pt = computeCursorPosition(t);
      cursorEl.style.transform = `translate3d(${pt.x.toFixed(1)}px, ${pt.y.toFixed(1)}px, 0)`;
      if (stage && pt.x > stage.offsetWidth * 0.62) {
        cursorEl.dataset.side = "left";
      } else {
        cursorEl.dataset.side = "right";
      }
    },
    [computeCursorPosition]
  );

  // Sync cursor position whenever discrete DOM layout / time updates
  useEffect(() => {
    syncCursorDom(timeMs);
  }, [timeMs, syncCursorDom]);

  // Pause RAF when off-screen and re-measure on resize
  useEffect(() => {
    const stage = stageRef.current;
    if (!stage) return;

    const io = new IntersectionObserver(
      (entries) => {
        const entry = entries[0];
        if (entry) visibleRef.current = entry.isIntersecting;
      },
      { threshold: 0.08 }
    );
    io.observe(stage);

    const ro = new ResizeObserver(() => {
      anchorCacheRef.current.clear();
      syncCursorDom(timeRef.current);
    });
    ro.observe(stage);

    return () => {
      io.disconnect();
      ro.disconnect();
    };
  }, [syncCursorDom]);

  // Main playback RAF loop
  useEffect(() => {
    if (!active || !isPlaying || isDragging) return;

    let rafId = 0;
    let prevTs = 0;

    const tick = (now: number) => {
      rafId = requestAnimationFrame(tick);
      if (document.hidden || !visibleRef.current) {
        prevTs = now;
        return;
      }
      const delta = prevTs ? Math.min(now - prevTs, 120) : 0;
      prevTs = now;
      if (delta <= 0) return;

      let next = timeRef.current + delta;
      if (next >= DEMO_TOTAL_MS) {
        next = 0;
      }
      timeRef.current = next;
      syncCursorDom(next);
      setTimeMs(next);
    };

    rafId = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(rafId);
  }, [active, isPlaying, isDragging, syncCursorDom]);

  const seekTo = useCallback(
    (nextMs: number) => {
      const clamped = Math.max(0, Math.min(DEMO_TOTAL_MS, nextMs));
      timeRef.current = clamped;
      setTimeMs(clamped);
      requestAnimationFrame(() => syncCursorDom(clamped));
    },
    [syncCursorDom]
  );

  const togglePlay = useCallback(() => {
    setIsPlaying((prev) => !prev);
  }, []);

  const restart = useCallback(() => {
    anchorCacheRef.current.clear();
    seekTo(0);
    setIsPlaying(true);
  }, [seekTo]);

  return {
    stageRef,
    cursorRef,
    timeMs,
    totalMs: DEMO_TOTAL_MS,
    isPlaying,
    setIsPlaying,
    isDragging,
    setIsDragging,
    seekTo,
    togglePlay,
    restart,
  };
}
