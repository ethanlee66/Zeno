import { useEffect, useRef, useState } from "react";
import { Download } from "lucide-react";
import type { Locale } from "../../hooks/usePreferences";
import { usePinnable, useTrackProgress } from "../../hooks/useScrollStage";
import type { SiteCopy } from "../../i18n/copy";
import { cn } from "../../utils/cn";
import { ramp } from "../../utils/ease";
import { ChannelIcon } from "../BrandIcons";
import { HeroWorkbenchDemo } from "../demo/HeroWorkbenchDemo";
import { createGravityScene, type GravityScene } from "./gravityScene";

const TOPBAR_HEIGHT = 56;
/** Progress at which the workbench is shown and starts playing. */
const WORKBENCH_AT = 0.58;
/** Progress at which the orb has passed behind the topbar. */
const TOPBAR_SWITCH_AT = 0.25;

interface ZenoHeroProps {
  copy: SiteCopy["hero"];
  signals: SiteCopy["funnel"]["signals"];
  locale: Locale;
  releasesUrl: string;
  /** Tells the topbar whether it currently sits on the vermilion stage. */
  onImmersedChange: (immersed: boolean) => void;
}

export function ZenoHero({
  copy,
  signals,
  locale,
  releasesUrl,
  onImmersedChange,
}: ZenoHeroProps) {
  const pinned = usePinnable();
  const trackRef = useRef<HTMLElement | null>(null);
  const stageRef = useRef<HTMLDivElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const copyRef = useRef<HTMLDivElement | null>(null);
  const chipRefs = useRef<Array<HTMLDivElement | null>>([]);
  const workbenchRef = useRef<HTMLDivElement | null>(null);
  const sceneRef = useRef<GravityScene | null>(null);
  const progressRef = useRef(0);
  const [entered, setEntered] = useState(false);

  const isExternalRelease = releasesUrl.startsWith("https://");
  const showWorkbench = entered || !pinned;

  useEffect(() => {
    const stage = stageRef.current;
    const canvas = canvasRef.current;
    const copyEl = copyRef.current;
    if (!stage || !canvas || !copyEl) return;
    const scene = createGravityScene({
      stage,
      canvas,
      copyEl,
      chips: signals.flatMap((signal, i) => {
        const el = chipRefs.current[i];
        return el ? [{ el, noise: Boolean(signal.muted) }] : [];
      }),
      animate: !window.matchMedia("(prefers-reduced-motion: reduce)").matches,
    });
    scene.setProgress(progressRef.current);
    sceneRef.current = scene;
    return () => {
      scene.destroy();
      sceneRef.current = null;
    };
  }, [signals, pinned]);

  useTrackProgress(trackRef, stageRef, pinned, (p) => {
    progressRef.current = p;
    sceneRef.current?.setProgress(p);
    setEntered(p > WORKBENCH_AT);
    onImmersedChange(p < TOPBAR_SWITCH_AT);

    const copyEl = copyRef.current;
    if (copyEl) {
      copyEl.style.opacity = (1 - ramp(p, 0.04, 0.17)).toFixed(3);
      copyEl.style.transform = `translate3d(0, ${(-p * 420).toFixed(1)}px, 0)`;
      copyEl.style.visibility = p > 0.18 ? "hidden" : "visible";
    }

    const bench = workbenchRef.current;
    const stage = stageRef.current;
    if (bench && stage) {
      const room = stage.clientHeight - TOPBAR_HEIGHT - 32;
      const fit = Math.min(1, room / Math.max(1, bench.offsetHeight));
      const q = ramp(p, 0.47, 0.7);
      bench.style.opacity = q.toFixed(3);
      bench.style.transform = `translate3d(0, ${((1 - q) * 72).toFixed(1)}px, 0) scale(${(fit * (0.86 + 0.14 * q)).toFixed(4)})`;
    }
  });

  // Un-pinned, the copy scrolls under the topbar, so it only stays clear at the very top.
  useEffect(() => {
    if (pinned) return;
    for (const el of [copyRef.current, workbenchRef.current]) el?.removeAttribute("style");
    const sync = () => onImmersedChange(window.scrollY < 24);
    sync();
    window.addEventListener("scroll", sync, { passive: true });
    return () => window.removeEventListener("scroll", sync);
  }, [pinned, onImmersedChange]);

  const workbench = (
    <div
      ref={workbenchRef}
      inert={!showWorkbench}
      className="w-full px-4 will-change-transform sm:px-8"
    >
      <HeroWorkbenchDemo locale={locale} active={showWorkbench} />
    </div>
  );

  return (
    <section
      ref={trackRef}
      className={cn("relative -mt-[57px] border-b border-line-subtle", pinned && "h-[290svh]")}
    >
      {pinned && <span id="demo" aria-hidden="true" className="absolute bottom-[110svh]" />}

      <div
        ref={stageRef}
        className={cn(
          "zeno-hero-stage overflow-hidden",
          pinned ? "sticky top-0 h-[100svh]" : "relative min-h-[760px]"
        )}
      >
        <canvas ref={canvasRef} aria-hidden="true" className="absolute inset-0 h-full w-full" />

        <div aria-hidden="true" className="absolute inset-0 select-none">
          {signals.map((signal, i) => (
            <div
              key={signal.text}
              ref={(el) => {
                chipRefs.current[i] = el;
              }}
              data-noise={signal.muted ? "true" : "false"}
              className="zeno-hero-chip absolute top-0 left-0 flex h-9 cursor-grab items-center gap-2 rounded-full px-3.5 text-sub font-medium whitespace-nowrap opacity-0 will-change-transform active:cursor-grabbing"
            >
              <ChannelIcon kind={signal.source} size={16} />
              <span>{signal.text}</span>
            </div>
          ))}
        </div>

        <div
          ref={copyRef}
          className="pointer-events-none absolute top-[clamp(5.5rem,13svh,8rem)] left-1/2 w-max max-w-[calc(100%-2rem)] -translate-x-1/2 text-center"
        >
          <h1 className="hero-display-title text-balance text-hero-ink">
            <span className="block">{copy.titleLine1}</span>
            <span className="block">{copy.titleLine2}</span>
          </h1>
          <p className="mx-auto mt-5 max-w-2xl text-base text-balance text-hero-ink sm:text-lg">
            {copy.subtitle}
          </p>
          <div className="mt-7 flex flex-wrap items-center justify-center gap-3">
            <a
              href={releasesUrl}
              target={isExternalRelease ? "_blank" : undefined}
              rel={isExternalRelease ? "noopener noreferrer" : undefined}
              className="zeno-hero-cta pointer-events-auto inline-flex h-11 items-center gap-2 rounded-full px-6 text-sm font-semibold"
            >
              <Download className="h-4 w-4" aria-hidden="true" />
              <span>{copy.ctaMac}</span>
            </a>
            <a
              href="#quickstart"
              className="zeno-hero-ghost pointer-events-auto inline-flex h-11 items-center rounded-full px-5 text-sm font-medium"
            >
              {copy.ctaWin}
            </a>
          </div>
        </div>

        {pinned && (
          <div className="pointer-events-none absolute inset-x-0 top-14 bottom-0 flex items-center justify-center *:pointer-events-auto">
            {workbench}
          </div>
        )}
      </div>

      {!pinned && (
        <div id="demo" className="scroll-mt-14 py-14">
          {workbench}
        </div>
      )}
    </section>
  );
}
