import { useEffect, useRef, useState, type RefObject } from "react";

/** Pinned scenes need motion permission and enough height to show a whole stage. */
const PINNABLE_QUERY = "(prefers-reduced-motion: no-preference) and (min-height: 600px)";

export function usePinnable(): boolean {
  const [pinnable, setPinnable] = useState(() => window.matchMedia(PINNABLE_QUERY).matches);

  useEffect(() => {
    const mq = window.matchMedia(PINNABLE_QUERY);
    const sync = () => setPinnable(mq.matches);
    sync();
    mq.addEventListener("change", sync);
    return () => mq.removeEventListener("change", sync);
  }, []);

  return pinnable;
}

interface TrackGeometry {
  /** Document offset at which the stage starts to stick. */
  start: number;
  /** Scroll distance during which the stage stays pinned. */
  travel: number;
}

function measureTrack(track: HTMLElement, stage: HTMLElement): TrackGeometry {
  const stickyTop = Number.parseFloat(getComputedStyle(stage).top) || 0;
  return {
    start: track.getBoundingClientRect().top + window.scrollY - stickyTop,
    travel: Math.max(1, track.offsetHeight - stage.offsetHeight),
  };
}

/** Scrolls so that the pinned stage inside `track` shows the given 0..1 progress. */
export function scrollToTrackProgress(track: HTMLElement, stage: HTMLElement, progress: number) {
  const { start, travel } = measureTrack(track, stage);
  window.scrollTo({ top: start + travel * progress });
}

/**
 * Reports 0..1 progress of a sticky `stage` through its taller `track`, lightly damped so
 * mouse wheels feel continuous. Frames are only requested while the value is still settling.
 */
export function useTrackProgress(
  trackRef: RefObject<HTMLElement | null>,
  stageRef: RefObject<HTMLElement | null>,
  enabled: boolean,
  onProgress: (progress: number) => void
) {
  const callbackRef = useRef(onProgress);
  callbackRef.current = onProgress;

  useEffect(() => {
    const track = trackRef.current;
    const stage = stageRef.current;
    if (!enabled || !track || !stage) return;

    let rafId = 0;
    let current = -1;

    const readTarget = () => {
      const { start, travel } = measureTrack(track, stage);
      return Math.max(0, Math.min(1, (window.scrollY - start) / travel));
    };

    const tick = () => {
      rafId = 0;
      const target = readTarget();
      const gap = target - current;
      current = current < 0 || Math.abs(gap) < 0.0006 ? target : current + gap * 0.2;
      callbackRef.current(current);
      if (current !== target) rafId = requestAnimationFrame(tick);
    };

    const request = () => {
      if (!rafId) rafId = requestAnimationFrame(tick);
    };

    tick();
    window.addEventListener("scroll", request, { passive: true });
    window.addEventListener("resize", request);
    return () => {
      cancelAnimationFrame(rafId);
      window.removeEventListener("scroll", request);
      window.removeEventListener("resize", request);
    };
  }, [trackRef, stageRef, enabled]);
}
