import { useCallback, useEffect, useRef, useState, type KeyboardEvent, type PointerEvent, type RefObject } from "react";
import { useT } from "../../i18n";
import { cn } from "../../utils/cn";
import { Tooltip } from "./Tooltip";

export interface UseResizableWidthOptions {
  storageKey: string;
  defaultWidth: number;
  min: number;
  max: number;
  containerRef?: RefObject<HTMLElement | null>;
  minSiblingWidth?: number;
}

const clamp = (v: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, v));

function readStoredWidth(key: string, fallback: number, min: number, max: number): number {
  try {
    const parsed = Number(localStorage.getItem(key));
    if (localStorage.getItem(key) && Number.isFinite(parsed)) return clamp(Math.round(parsed), min, max);
  } catch { /* unavailable */ }
  return fallback;
}

export function useResizableWidth({ storageKey, defaultWidth, min, max, containerRef, minSiblingWidth = 360 }: UseResizableWidthOptions) {
  const [rawWidth, setRawWidth] = useState(() => readStoredWidth(storageKey, defaultWidth, min, max));
  const [dragging, setDragging] = useState(false);
  const [containerWidth, setContainerWidth] = useState<number | null>(null);
  const rawWidthRef = useRef(rawWidth);
  rawWidthRef.current = rawWidth;
  const dragCleanupRef = useRef<(() => void) | null>(null);

  useEffect(() => () => { dragCleanupRef.current?.(); }, []);
  useEffect(() => {
    const el = containerRef?.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const update = () => setContainerWidth(el.getBoundingClientRect().width);
    update();
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, [containerRef]);

  const effectiveMax = useCallback(() => {
    const avail = containerRef?.current ? containerRef.current.getBoundingClientRect().width - minSiblingWidth
      : containerWidth !== null ? containerWidth - minSiblingWidth : max;
    return Math.max(min, Math.min(max, Math.floor(avail)));
  }, [containerRef, containerWidth, min, max, minSiblingWidth]);

  const width = clamp(rawWidth, min, effectiveMax());
  const persist = useCallback((next: number) => { try { localStorage.setItem(storageKey, String(Math.round(next))); } catch { /* ignore */ } }, [storageKey]);
  const commit = useCallback((target: number) => {
    const next = clamp(target, min, effectiveMax());
    setRawWidth(next);
    persist(next);
  }, [min, effectiveMax, persist]);
  const reset = useCallback(() => commit(defaultWidth), [commit, defaultWidth]);
  const nudge = useCallback((delta: number) => commit(rawWidthRef.current + delta), [commit]);

  const onPointerDown = useCallback((e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const startX = e.clientX, startWidth = clamp(rawWidthRef.current, min, effectiveMax());
    let latest = startWidth;
    setDragging(true);
    const prevCursor = document.body.style.cursor, prevSelect = document.body.style.userSelect;
    document.body.style.cursor = "col-resize";
    document.body.style.userSelect = "none";

    const onMove = (ev: globalThis.PointerEvent) => {
      latest = clamp(Math.round(startWidth + (ev.clientX - startX)), min, effectiveMax());
      setRawWidth(latest);
    };
    const finish = () => {
      dragCleanupRef.current = null;
      setDragging(false);
      document.body.style.cursor = prevCursor;
      document.body.style.userSelect = prevSelect;
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", finish);
      window.removeEventListener("pointercancel", finish);
      persist(latest);
    };
    dragCleanupRef.current = finish;
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", finish);
    window.addEventListener("pointercancel", finish);
  }, [min, effectiveMax, persist]);

  return {
    width, dragging, reset,
    handleProps: { dragging, valueNow: width, valueMin: min, valueMax: effectiveMax(), onPointerDown, onDoubleClick: reset, onNudge: nudge, onReset: reset },
  };
}

export interface ResizeHandleProps {
  label: string; dragging: boolean; valueNow: number; valueMin: number; valueMax: number;
  onPointerDown: (e: PointerEvent<HTMLDivElement>) => void; onDoubleClick: () => void;
  onNudge: (delta: number) => void; onReset: () => void; className?: string;
}

export function ResizeHandle({ label, dragging, valueNow, valueMin, valueMax, onPointerDown, onDoubleClick, onNudge, onReset, className }: ResizeHandleProps) {
  function handleKeyDown(e: KeyboardEvent<HTMLDivElement>) {
    if (e.key === "ArrowLeft") { e.preventDefault(); onNudge(-16); }
    else if (e.key === "ArrowRight") { e.preventDefault(); onNudge(16); }
    else if (e.key === "Home") { e.preventDefault(); onReset(); }
  }
  const t = useT();

  return (
    <Tooltip content={t.common.resizeHint} side="right" disabled={dragging}>
    <div
      role="separator" aria-orientation="vertical" aria-label={label}
      aria-valuenow={valueNow} aria-valuemin={valueMin} aria-valuemax={valueMax}
      tabIndex={0}
      onPointerDown={onPointerDown} onDoubleClick={onDoubleClick} onKeyDown={handleKeyDown}
      className={cn("zeno-no-drag group/resize relative z-20 w-px shrink-0 cursor-col-resize bg-stone-300/75 select-none outline-none transition-colors hover:bg-stone-400/90 focus-visible:bg-indigo-500", dragging && "bg-indigo-500/85", className)}
    >
      <span aria-hidden="true" className="absolute inset-y-0 -left-[5px] w-[11px] cursor-col-resize" />
      <span
        aria-hidden="true"
        className={cn(
          "pointer-events-none absolute inset-y-0 left-0 w-[2px] -translate-x-[0.5px] transition-opacity duration-150",
          dragging ? "bg-indigo-500 opacity-100" : "bg-stone-400/90 opacity-0 group-hover/resize:opacity-100 group-focus-visible/resize:bg-indigo-500 group-focus-visible/resize:opacity-100",
        )}
      />
    </div>
    </Tooltip>
  );
}
