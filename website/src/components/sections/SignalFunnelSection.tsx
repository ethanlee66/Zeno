import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { usePinnable, useTrackProgress } from "../../hooks/useScrollStage";
import { useStageFits } from "../../hooks/useStageFits";
import type { SiteCopy } from "../../i18n/copy";
import { cn } from "../../utils/cn";
import { ChannelIcon } from "../BrandIcons";
import { chipPose, countSignals, rowOpacity, type FieldGeometry } from "./funnelMotion";

type FunnelCopy = SiteCopy["funnel"];

const DOMAIN_TONE: Record<FunnelCopy["decisions"][number]["domainTone"], string> = {
  work: "bg-dom-work-bg text-dom-work",
  side: "bg-dom-side-bg text-dom-side",
  personal: "bg-dom-personal-bg text-dom-personal",
};

const stepAt = (progress: number) => (progress < 0.33 ? 0 : progress < 0.66 ? 1 : 2);

function DecisionRow({ item }: { item: FunnelCopy["decisions"][number] }) {
  return (
    <div className="flex w-full min-w-0 items-start gap-3 sm:gap-4">
      <span data-row-icon className="mt-0.5 shrink-0">
        <ChannelIcon kind={item.source} size={18} />
      </span>
      <div className="min-w-0 flex-1">
        <div className="flex items-center justify-between gap-2 text-xs">
          <span className="truncate text-sm font-semibold text-ink">{item.sender}</span>
          <span className="flex shrink-0 items-center gap-1.5">
            <span className={cn("rounded px-1.5 py-0.5 font-medium", DOMAIN_TONE[item.domainTone])}>
              {item.domain}
            </span>
            <span className="rounded bg-warn-bg px-1.5 py-0.5 font-medium text-warn tabular-nums">
              {item.priority}
            </span>
            <span className="text-ink-muted tabular-nums">{item.age}</span>
          </span>
        </div>
        <p className="mt-1 text-sm text-ink-secondary lg:text-base">{item.summary}</p>
      </div>
    </div>
  );
}

export function SignalFunnelSection({ copy }: { copy: FunnelCopy }) {
  const fits = useStageFits(660, 600);
  const pinned = usePinnable() && fits;
  const trackRef = useRef<HTMLDivElement>(null);
  const stageRef = useRef<HTMLDivElement>(null);
  const fieldRef = useRef<HTMLDivElement>(null);
  const chipRefs = useRef<Array<HTMLDivElement | null>>([]);
  const rowRefs = useRef<Array<HTMLLIElement | null>>([]);
  const geometryRef = useRef<FieldGeometry | null>(null);
  const progressRef = useRef(0);

  const signals = useMemo(() => {
    // The lowest chips let go first, so none falls across one that is still hanging.
    let muted = copy.signals.filter((signal) => signal.muted).length;
    let kept = 0;
    return copy.signals.map((signal) => ({
      ...signal,
      mutedOrder: signal.muted ? --muted : -1,
      row: signal.muted ? -1 : kept++,
    }));
  }, [copy.signals]);
  const mutedTotal = signals.filter((signal) => signal.muted).length;
  const keptTotal = signals.length - mutedTotal;

  const [count, setCount] = useState(0);
  const [step, setStep] = useState(0);
  const settled = !pinned || step === 2;

  const paint = useCallback(() => {
    const geometry = geometryRef.current;
    if (!geometry) return;
    const progress = progressRef.current;
    signals.forEach((signal, i) => {
      const chip = chipRefs.current[i];
      if (!chip) return;
      const pose = chipPose(progress, i, signal.mutedOrder, mutedTotal, geometry);
      chip.style.transform = `translate3d(${pose.x}px, ${pose.y}px, 0) rotate(${pose.rotate}deg)`;
      chip.style.opacity = String(pose.opacity);
    });
    rowRefs.current.forEach((row, i) => {
      if (row) row.style.opacity = String(rowOpacity(progress, i));
    });
  }, [signals, mutedTotal]);

  const measure = useCallback(() => {
    const field = fieldRef.current;
    if (!field) return;
    const origin = field.getBoundingClientRect();
    geometryRef.current = {
      width: field.clientWidth,
      height: field.clientHeight,
      chips: signals.map((signal, i) => {
        const chip = chipRefs.current[i];
        const width = chip?.offsetWidth ?? 0;
        const height = chip?.offsetHeight ?? 0;
        const chipIcon = chip?.querySelector<HTMLElement>("[data-chip-icon]");
        const rowIcon = rowRefs.current[signal.row]?.querySelector("[data-row-icon]");
        if (!chipIcon || !rowIcon) return { width, height, row: null };
        const target = rowIcon.getBoundingClientRect();
        return {
          width,
          height,
          row: {
            x: target.left - origin.left - chipIcon.offsetLeft,
            y: target.top + target.height / 2 - origin.top - height / 2,
          },
        };
      }),
    };
    paint();
  }, [signals, paint]);

  // Covers locale switches, where chip widths change but the field size may not.
  useLayoutEffect(() => {
    if (pinned) measure();
  }, [pinned, measure]);

  useEffect(() => {
    const field = fieldRef.current;
    if (!pinned || !field) return;
    const observer = new ResizeObserver(measure);
    observer.observe(field);
    return () => observer.disconnect();
  }, [pinned, measure]);

  useTrackProgress(trackRef, stageRef, pinned, (progress) => {
    progressRef.current = progress;
    setCount(countSignals(progress, signals.length, mutedTotal));
    setStep(stepAt(progress));
    paint();
  });

  return (
    <section id="funnel" className="border-b border-line-subtle">
      <div ref={trackRef} className={pinned ? "h-[300svh]" : undefined}>
        <div
          ref={stageRef}
          className={pinned ? "sticky top-14 h-[calc(100svh-3.5rem)] overflow-clip" : undefined}
        >
          <div
            className={cn(
              "mx-auto flex max-w-6xl flex-col gap-6 px-4 sm:px-8 lg:grid lg:grid-cols-[minmax(0,38fr)_minmax(0,62fr)] lg:items-center lg:gap-16",
              pinned ? "h-full py-6 lg:py-10" : "py-16 sm:py-24"
            )}
          >
            <div>
              <h2 className="section-heading text-2xl font-bold text-ink sm:text-3xl">
                {copy.heading}
              </h2>

              <p className="sr-only">
                {signals.length} {copy.countBefore}, {keptTotal} {copy.countAfter}
              </p>
              <div className="mt-4 flex items-baseline gap-3 lg:mt-10" aria-hidden="true">
                <span
                  className={cn(
                    "text-[clamp(4.5rem,9vw,8rem)] leading-none font-semibold tracking-tighter tabular-nums transition-colors duration-300",
                    settled ? "text-brand" : "text-ink"
                  )}
                >
                  {pinned ? count : keptTotal}
                </span>
                <span className="text-lg text-ink-secondary lg:text-xl">
                  {settled ? copy.countAfter : copy.countBefore}
                </span>
              </div>

              {/* Pinned: all sentences share one cell, so the tallest one reserves the height. */}
              <div className={cn("mt-3 grid lg:mt-6", !pinned && "gap-2")}>
                {copy.steps.map((sentence, i) => (
                  <p
                    key={sentence}
                    className={cn(
                      "max-w-md text-base text-balance text-ink-secondary lg:text-lg",
                      pinned && "col-start-1 row-start-1",
                      pinned && (i === step ? "animate-step-enter" : "opacity-0")
                    )}
                  >
                    {sentence}
                  </p>
                ))}
              </div>
            </div>

            <div
              ref={fieldRef}
              className={cn("relative", pinned && "min-h-0 flex-1 lg:h-full lg:max-h-[31rem]")}
            >
              {/* Remounted on mode change to drop the inline opacity left by scrubbing. */}
              <ol
                key={pinned ? "pinned" : "static"}
                className={cn(
                  "divide-y divide-line",
                  pinned && "grid h-full auto-rows-fr"
                )}
              >
                {copy.decisions.map((item, i) => (
                  <li
                    key={item.summary}
                    ref={(el) => {
                      rowRefs.current[i] = el;
                    }}
                    className={cn("flex items-center", pinned ? "opacity-0" : "py-5")}
                  >
                    <DecisionRow item={item} />
                  </li>
                ))}
              </ol>

              {pinned && (
                <div aria-hidden="true" className="pointer-events-none absolute inset-0">
                  {signals.map((signal, i) => (
                    <div
                      key={signal.text}
                      ref={(el) => {
                        chipRefs.current[i] = el;
                      }}
                      className={cn(
                        "absolute top-0 left-0 flex h-8 items-center gap-2 rounded-full border bg-elevated px-3 text-xs whitespace-nowrap opacity-0 will-change-transform sm:h-11 sm:px-4 sm:text-sm",
                        signal.muted
                          ? "border-line text-ink-muted"
                          : "z-10 border-line-strong font-medium text-ink"
                      )}
                    >
                      <span data-chip-icon className={cn(signal.muted && "opacity-50 grayscale")}>
                        <ChannelIcon kind={signal.source} size={18} />
                      </span>
                      {signal.text}
                    </div>
                  ))}
                </div>
              )}
            </div>
          </div>
        </div>
      </div>
    </section>
  );
}
