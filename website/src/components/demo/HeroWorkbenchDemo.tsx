import { useRef } from "react";
import { Check, Pause, Play, RotateCcw } from "lucide-react";
import type { Locale } from "../../hooks/usePreferences";
import { cn } from "../../utils/cn";
import { DemoSidebar } from "./DemoSidebar";
import { DemoStageViews } from "./DemoStageViews";
import {
  deriveDemoSnapshot,
  getDemoChapters,
  getDemoRows,
} from "./demoScenario";
import { useCursorDemo } from "./useCursorDemo";

export function HeroWorkbenchDemo({
  locale,
  active,
}: {
  locale: Locale;
  active: boolean;
}) {
  const isEn = locale === "en";
  const trackRef = useRef<HTMLDivElement | null>(null);

  const {
    stageRef,
    cursorRef,
    timeMs,
    totalMs,
    isPlaying,
    setIsPlaying,
    setIsDragging,
    seekTo,
    togglePlay,
    restart,
  } = useCursorDemo(active);

  const snap = deriveDemoSnapshot(timeMs, locale);
  const chapters = getDemoChapters(locale);
  const allRows = getDemoRows(locale);
  const visibleRows =
    snap.filter === "work" ? allRows.filter((r) => r.domain === "work") : allRows;

  const progressRatio = Math.max(0, Math.min(100, (timeMs / totalMs) * 100));

  const scrubFromClientX = (clientX: number) => {
    const track = trackRef.current;
    if (!track) return;
    const rect = track.getBoundingClientRect();
    if (rect.width <= 0) return;
    const ratio = Math.max(0, Math.min(1, (clientX - rect.left) / rect.width));
    seekTo(ratio * totalMs);
  };

  const handleManualJump = (targetMs: number) => {
    setIsPlaying(false);
    seekTo(targetMs);
  };

  return (
    <div className="mx-auto w-full max-w-5xl">
      {/* ==================== WARM SUNSET-GLASS STAGE RIM ==================== */}
      <div className="zeno-sunset-rim rounded-3xl p-2.5 sm:p-4">
        <div ref={stageRef} className="relative select-none">
          {/* Luminous Floating Zeno App Window */}
          <div className="overflow-hidden rounded-2xl bg-app-surface shadow-window">
            <div className="relative grid min-h-[530px] grid-cols-1 lg:grid-cols-[184px_minmax(0,1fr)]">
              <DemoSidebar isEn={isEn} snap={snap} />

              <div className="relative flex flex-col">
                <DemoStageViews
                  isEn={isEn}
                  snap={snap}
                  visibleRows={visibleRows}
                  onJump={handleManualJump}
                />

                {snap.toastMessage && (
                  <div
                    aria-live="polite"
                    className="animate-step-enter pointer-events-none absolute bottom-14 left-1/2 -translate-x-1/2 rounded-full border border-ok-border bg-ok-bg px-3.5 py-1 text-xs font-medium text-ok"
                  >
                    <span className="inline-flex items-center gap-1.5">
                      <Check className="h-3.5 w-3.5" />
                      {snap.toastMessage}
                    </span>
                  </div>
                )}
              </div>
            </div>
          </div>

          {/* Precision Pointer + Warm Vermilion-Dot Gesture Pill */}
          <div
            ref={cursorRef}
            aria-hidden="true"
            data-side="right"
            className="group/cur pointer-events-none absolute top-0 left-0 z-30 will-change-transform"
          >
            {snap.clickingTarget && (
              <span
                key={`${snap.clickingTarget}-${Math.floor(timeMs / 500)}`}
                className="animate-click-ripple absolute top-0 left-0 h-7 w-7 rounded-full border-2 border-brand"
              />
            )}

            <div
              className={cn(
                "relative flex items-start transition-transform duration-100",
                snap.cursorPressed && "scale-90"
              )}
            >
              <svg
                width="18"
                height="20"
                viewBox="0 0 19 22"
                fill="none"
                className="-mt-0.5 -ml-0.5 shrink-0 drop-shadow-md"
              >
                <path
                  d="M1.8 1.5L16.6 10.6C17.4 11.1 17.2 12.3 16.2 12.5L9.6 13.9L6.1 19.7C5.6 20.5 4.4 20.3 4.2 19.3L0.8 2.5C0.6 1.7 1.2 1.1 1.8 1.5Z"
                  fill="var(--cursor-fill)"
                  stroke="var(--cursor-stroke)"
                  strokeWidth="1.5"
                  strokeLinejoin="round"
                />
              </svg>

              {snap.cursorHud && (
                <span className="zeno-cursor-hud animate-step-enter absolute top-4 left-3 inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-xs font-medium whitespace-nowrap group-data-[side=left]/cur:right-2 group-data-[side=left]/cur:left-auto">
                  <span className="h-1.5 w-1.5 rounded-full bg-brand" />
                  {snap.cursorHud}
                </span>
              )}
            </div>
          </div>
        </div>
      </div>

      {/* Warm Porcelain & Vermilion Floating Capsule Controller */}
      <div className="mt-4 flex justify-center">
        <div className="inline-flex flex-wrap items-center justify-center gap-2 rounded-full border border-brand-border bg-elevated px-3 py-1.5">
          <button
            type="button"
            onClick={togglePlay}
            aria-label={
              isPlaying
                ? isEn
                  ? "Pause demo"
                  : "暂停演示"
                : isEn
                  ? "Play demo"
                  : "播放演示"
            }
            className="flex h-7 w-7 items-center justify-center rounded-full text-brand-ink transition-colors hover:bg-brand-tint"
          >
            {isPlaying ? (
              <Pause className="h-3.5 w-3.5" />
            ) : (
              <Play className="h-3.5 w-3.5" />
            )}
          </button>

          <div
            ref={trackRef}
            role="slider"
            tabIndex={0}
            aria-label={isEn ? "Demo progress" : "演示进度"}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={Math.round(progressRatio)}
            onPointerDown={(e) => {
              e.currentTarget.setPointerCapture(e.pointerId);
              setIsDragging(true);
              scrubFromClientX(e.clientX);
            }}
            onPointerMove={(e) => {
              if (e.buttons === 1) {
                scrubFromClientX(e.clientX);
              }
            }}
            onPointerUp={() => setIsDragging(false)}
            onPointerCancel={() => setIsDragging(false)}
            onKeyDown={(e) => {
              if (e.key === "ArrowRight") {
                e.preventDefault();
                seekTo(timeMs + 2500);
              } else if (e.key === "ArrowLeft") {
                e.preventDefault();
                seekTo(timeMs - 2500);
              }
            }}
            className="flex h-7 w-24 items-center px-1 sm:w-28"
          >
            <div className="h-1.5 w-full overflow-hidden rounded-full bg-brand-tint">
              <div
                className="h-full rounded-full bg-brand transition-none"
                style={{ width: `${progressRatio}%` }}
              />
            </div>
          </div>

          <div
            role="tablist"
            aria-label={isEn ? "Workflow chapters" : "演示阶段"}
            className="hidden items-center gap-0.5 border-l border-line-subtle pl-2 sm:flex"
          >
            {chapters.map((ch, idx) => {
              const active = snap.activeChapterIndex === idx;
              return (
                <button
                  key={ch.id}
                  type="button"
                  role="tab"
                  aria-selected={active}
                  onClick={() => {
                    seekTo(ch.startMs + 200);
                    setIsPlaying(true);
                  }}
                  className={cn(
                    "h-7 rounded-full px-2.5 text-xs transition-colors",
                    active
                      ? "bg-brand-tint font-medium text-brand-ink"
                      : "text-ink-muted hover:text-ink"
                  )}
                >
                  {ch.label}
                </button>
              );
            })}
          </div>

          <button
            type="button"
            onClick={restart}
            aria-label={isEn ? "Restart demo" : "重播演示"}
            className="flex h-7 w-7 items-center justify-center rounded-full text-ink-muted transition-colors hover:bg-brand-tint hover:text-brand-ink"
          >
            <RotateCcw className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>
    </div>
  );
}
