import { useEffect, useRef } from "react";
import type { ThemeMode } from "../../hooks/usePreferences";

interface EmberMote {
  nx: number;
  ny: number;
  r: number;
  speedY: number;
  swayAmp: number;
  swayFreq: number;
  phase: number;
  depth: number;
}

interface OrbitSpec {
  rxFactor: number;
  ryFactor: number;
  cyFactor: number;
  baseTilt: number;
  wobbleSpeed: number;
  cometSpeed: number;
  cometOffset: number;
  lineWidth: number;
}

const ORBITS: OrbitSpec[] = [
  {
    rxFactor: 0.56,
    ryFactor: 0.21,
    cyFactor: 0.43,
    baseTilt: -0.21,
    wobbleSpeed: 0.32,
    cometSpeed: 0.38,
    cometOffset: 0.2,
    lineWidth: 1.5,
  },
  {
    rxFactor: 0.46,
    ryFactor: 0.17,
    cyFactor: 0.46,
    baseTilt: 0.19,
    wobbleSpeed: 0.27,
    cometSpeed: -0.31,
    cometOffset: 2.1,
    lineWidth: 1.25,
  },
  {
    rxFactor: 0.66,
    ryFactor: 0.25,
    cyFactor: 0.5,
    baseTilt: -0.09,
    wobbleSpeed: 0.22,
    cometSpeed: 0.25,
    cometOffset: 4.0,
    lineWidth: 1.15,
  },
];

function createEmbers(count: number): EmberMote[] {
  const list: EmberMote[] = [];
  for (let i = 0; i < count; i++) {
    // Keep more motes along left & right flanks so center copy stays ultra-clean
    const side = i % 2 === 0 ? 0.04 + (i / count) * 0.28 : 0.68 + ((i % 17) / 17) * 0.28;
    list.push({
      nx: side,
      ny: ((i * 37) % 100) / 100,
      r: 1.5 + (i % 4) * 0.85,
      speedY: 0.012 + (i % 5) * 0.004,
      swayAmp: 10 + (i % 4) * 6,
      swayFreq: 0.5 + (i % 3) * 0.25,
      phase: i * 1.37,
      depth: 0.4 + (i % 4) * 0.22,
    });
  }
  return list;
}

function orbitPoint(
  cx: number,
  cy: number,
  rx: number,
  ry: number,
  tilt: number,
  angle: number
): { x: number; y: number } {
  const ex = Math.cos(angle) * rx;
  const ey = Math.sin(angle) * ry;
  const ct = Math.cos(tilt);
  const st = Math.sin(tilt);
  return {
    x: cx + ex * ct - ey * st,
    y: cy + ex * st + ey * ct,
  };
}

/**
 * 60fps Animated Hero Backdrop unified with Zeno's Vermilion Crescent-Orb Logo:
 * 1. Breathing warm vermilion & peach dawn aurora fields around the Hero shoulders
 * 2. Precessing 3D tilted crescent planetary orbits with variable crescent illumination
 * 3. Luminous signal comets gliding smoothly along the orbits with tapered glowing tails
 * 4. Floating warm ember motes with gentle mouse-cursor spring parallax
 */
export function LivingOrbitCanvas({ theme }: { theme: ThemeMode }) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;

    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    const reduceMotion =
      typeof window !== "undefined" &&
      window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;

    const embers = createEmbers(34);
    let dpr = Math.min(2, window.devicePixelRatio || 1);
    let w = 0;
    let h = 0;
    let visible = true;
    let rafId = 0;
    let targetMouseX = 0;
    let targetMouseY = 0;
    let smoothMouseX = 0;
    let smoothMouseY = 0;

    // Read theme RGB tokens from CSS variables
    const styles = getComputedStyle(document.documentElement);
    const primaryRgb =
      styles.getPropertyValue("--orbit-primary-rgb").trim() || "239, 64, 35";
    const secondaryRgb =
      styles.getPropertyValue("--orbit-secondary-rgb").trim() || "255, 136, 92";
    const warmRgb =
      styles.getPropertyValue("--orbit-warm-rgb").trim() || "255, 190, 152";
    const ringAlpha = Number.parseFloat(
      styles.getPropertyValue("--orbit-ring-alpha").trim() || "0.24"
    );
    const glowAlpha = Number.parseFloat(
      styles.getPropertyValue("--orbit-glow-alpha").trim() || "0.2"
    );

    const resize = () => {
      const rect = canvas.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) return;
      dpr = Math.min(2, window.devicePixelRatio || 1);
      w = Math.round(rect.width * dpr);
      h = Math.round(rect.height * dpr);
      canvas.width = w;
      canvas.height = h;
    };

    resize();
    const ro = new ResizeObserver(resize);
    ro.observe(canvas);

    const io = new IntersectionObserver(
      (entries) => {
        if (entries[0]) visible = entries[0].isIntersecting;
      },
      { threshold: 0.04 }
    );
    io.observe(canvas);

    const onPointerMove = (e: PointerEvent) => {
      targetMouseX = (e.clientX / Math.max(1, window.innerWidth) - 0.5) * 2;
      targetMouseY = (e.clientY / Math.max(1, window.innerHeight) - 0.5) * 2;
    };
    window.addEventListener("pointermove", onPointerMove, { passive: true });

    const renderFrame = (timeSec: number) => {
      if (w <= 0 || h <= 0) return;
      ctx.clearRect(0, 0, w, h);

      smoothMouseX += (targetMouseX - smoothMouseX) * 0.05;
      smoothMouseY += (targetMouseY - smoothMouseY) * 0.05;

      const parX = smoothMouseX * 18 * dpr;
      const parY = smoothMouseY * 12 * dpr;

      // 1. Breathing Solar Dawn Glows (Left & Right shoulders + subtle top halo behind logo)
      const breatheA = 0.85 + 0.15 * Math.sin(timeSec * 0.75);
      const breatheB = 0.85 + 0.15 * Math.cos(timeSec * 0.62 + 1.2);

      const glows = [
        {
          x: w * (0.14 + 0.025 * Math.sin(timeSec * 0.35)) + parX * 0.6,
          y: h * (0.36 + 0.025 * Math.cos(timeSec * 0.28)) + parY * 0.6,
          r: Math.max(w, h) * 0.38 * breatheA,
          rgb: primaryRgb,
          alpha: glowAlpha * 0.85,
        },
        {
          x: w * (0.86 + 0.025 * Math.cos(timeSec * 0.31)) - parX * 0.6,
          y: h * (0.34 + 0.03 * Math.sin(timeSec * 0.4)) + parY * 0.6,
          r: Math.max(w, h) * 0.4 * breatheB,
          rgb: secondaryRgb,
          alpha: glowAlpha * 0.95,
        },
        {
          x: w * 0.5 + parX * 0.3,
          y: h * 0.12 + parY * 0.3,
          r: Math.min(w, h) * 0.34 * breatheA,
          rgb: warmRgb,
          alpha: glowAlpha * 0.72,
        },
      ];

      for (const g of glows) {
        const grad = ctx.createRadialGradient(g.x, g.y, 0, g.x, g.y, g.r);
        grad.addColorStop(0, `rgba(${g.rgb}, ${g.alpha.toFixed(3)})`);
        grad.addColorStop(0.52, `rgba(${g.rgb}, ${(g.alpha * 0.38).toFixed(3)})`);
        grad.addColorStop(1, `rgba(${g.rgb}, 0)`);
        ctx.fillStyle = grad;
        ctx.fillRect(0, 0, w, h);
      }

      // 2. Precessing 3D Tilted Crescent Orbits + Glowing Comet Signal Trails
      for (const orb of ORBITS) {
        const cx = w * 0.5 + parX * 0.45;
        const cy = h * orb.cyFactor + parY * 0.45;
        const rx = w * orb.rxFactor;
        const ry = h * orb.ryFactor;
        const tilt =
          orb.baseTilt + Math.sin(timeSec * orb.wobbleSpeed + orb.cometOffset) * 0.045;

        // Draw crescent-shaded orbital ring in segments so left/right wings glow like a crescent moon
        const segments = 96;
        for (let s = 0; s < segments; s++) {
          const a0 = (s / segments) * Math.PI * 2;
          const a1 = ((s + 1) / segments) * Math.PI * 2;
          const p0 = orbitPoint(cx, cy, rx, ry, tilt, a0);
          const p1 = orbitPoint(cx, cy, rx, ry, tilt, a1);

          // Fade softly behind center headline so text stays razor-sharp
          const nx = ((p0.x + p1.x) * 0.5) / w;
          const ny = ((p0.y + p1.y) * 0.5) / h;
          const centerProtect =
            ny < 0.38 && nx > 0.25 && nx < 0.75
              ? Math.pow(Math.abs(nx - 0.5) / 0.25, 1.8)
              : 1;

          // Crescent illumination curve around the orbit
          const crescentGlow = 0.35 + 0.65 * Math.pow(Math.cos(a0 - timeSec * 0.2) * 0.5 + 0.5, 1.4);
          const segAlpha = ringAlpha * crescentGlow * centerProtect;
          if (segAlpha <= 0.015) continue;

          ctx.beginPath();
          ctx.moveTo(p0.x, p0.y);
          ctx.lineTo(p1.x, p1.y);
          ctx.strokeStyle = `rgba(${primaryRgb}, ${segAlpha.toFixed(3)})`;
          ctx.lineWidth = orb.lineWidth * dpr * (0.7 + crescentGlow * 0.55);
          ctx.stroke();
        }

        // Draw luminous comet gliding along the orbit with a smooth 26-step tapered tail
        const headAngle = timeSec * orb.cometSpeed + orb.cometOffset;
        const tailSteps = 26;
        const tailArc = 0.42 * Math.sign(orb.cometSpeed);

        for (let k = 0; k < tailSteps; k++) {
          const t0 = k / tailSteps;
          const t1 = (k + 1) / tailSteps;
          const ang0 = headAngle - tailArc * t0;
          const ang1 = headAngle - tailArc * t1;
          const pt0 = orbitPoint(cx, cy, rx, ry, tilt, ang0);
          const pt1 = orbitPoint(cx, cy, rx, ry, tilt, ang1);

          const decay = Math.pow(1 - t0, 2.1);
          ctx.beginPath();
          ctx.moveTo(pt0.x, pt0.y);
          ctx.lineTo(pt1.x, pt1.y);
          ctx.strokeStyle = `rgba(${primaryRgb}, ${(0.68 * decay).toFixed(3)})`;
          ctx.lineWidth = (2.8 * decay + 0.6) * dpr;
          ctx.lineCap = "round";
          ctx.stroke();
        }

        // Glowing comet head orb
        const head = orbitPoint(cx, cy, rx, ry, tilt, headAngle);
        const headHalo = ctx.createRadialGradient(
          head.x,
          head.y,
          0,
          head.x,
          head.y,
          11 * dpr
        );
        headHalo.addColorStop(0, `rgba(${primaryRgb}, 0.85)`);
        headHalo.addColorStop(0.4, `rgba(${secondaryRgb}, 0.36)`);
        headHalo.addColorStop(1, `rgba(${primaryRgb}, 0)`);
        ctx.fillStyle = headHalo;
        ctx.beginPath();
        ctx.arc(head.x, head.y, 11 * dpr, 0, Math.PI * 2);
        ctx.fill();

        ctx.fillStyle = "rgba(255, 252, 248, 0.95)";
        ctx.beginPath();
        ctx.arc(head.x, head.y, 2.1 * dpr, 0, Math.PI * 2);
        ctx.fill();
      }

      // 3. Drifting Warm Ember Motes with Mouse Parallax
      for (const m of embers) {
        const yNorm = (m.ny - timeSec * m.speedY) % 1;
        const wrappedY = yNorm < 0 ? yNorm + 1 : yNorm;
        const swayX = Math.sin(timeSec * m.swayFreq + m.phase) * m.swayAmp * dpr;
        const px = m.nx * w + swayX + parX * m.depth;
        const py = wrappedY * h + parY * m.depth;

        const edgeFade =
          (wrappedY < 0.12 ? wrappedY / 0.12 : 1) *
          (wrappedY > 0.86 ? (1 - wrappedY) / 0.14 : 1);
        const twinkle = 0.6 + 0.4 * Math.sin(timeSec * 1.8 + m.phase);
        const alpha = 0.36 * edgeFade * twinkle;
        if (alpha <= 0.02) continue;

        ctx.fillStyle = `rgba(${primaryRgb}, ${alpha.toFixed(3)})`;
        ctx.beginPath();
        ctx.arc(px, py, m.r * dpr, 0, Math.PI * 2);
        ctx.fill();
      }
    };

    if (reduceMotion) {
      renderFrame(1.8);
      return () => {
        ro.disconnect();
        io.disconnect();
        window.removeEventListener("pointermove", onPointerMove);
      };
    }

    const start = performance.now();
    const loop = (now: number) => {
      rafId = requestAnimationFrame(loop);
      if (document.hidden || !visible) return;
      renderFrame((now - start) / 1000);
    };
    rafId = requestAnimationFrame(loop);

    return () => {
      cancelAnimationFrame(rafId);
      ro.disconnect();
      io.disconnect();
      window.removeEventListener("pointermove", onPointerMove);
    };
  }, [theme]);

  return (
    <canvas
      ref={canvasRef}
      aria-hidden="true"
      className="pointer-events-none absolute inset-0 h-full w-full select-none"
    />
  );
}
