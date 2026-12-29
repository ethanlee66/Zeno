import { useCallback, useEffect, useRef } from "react";
import { useMotionValueEvent, useReducedMotion, useSpring, type MotionValue } from "motion/react";
import { EFFORT_LENS_FRAGMENT, EFFORT_LENS_VERTEX } from "./effortLensShader";
import { EffortGlyph } from "./EffortGlyph";

interface LensFrame { depth: number; index: number; count: number; mx: number; my: number; dark: boolean; ring: [number, number, number] }
interface LensRenderer { canvas: HTMLCanvasElement; draw: (size: number, ratio: number, f: LensFrame) => void }

/** One WebGL context for every lens in the app: it draws off screen and the frame is copied to the visible canvas. */
let RENDERER: LensRenderer | null | undefined;

function createRenderer(): LensRenderer | null {
  const canvas = document.createElement("canvas");
  const gl = canvas.getContext("webgl", { alpha: true, premultipliedAlpha: true, antialias: false });
  const program = gl?.createProgram();
  if (!gl || !program) return null;
  for (const [type, source] of [[gl.VERTEX_SHADER, EFFORT_LENS_VERTEX], [gl.FRAGMENT_SHADER, EFFORT_LENS_FRAGMENT]] as const) {
    const shader = gl.createShader(type);
    if (!shader) return null;
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    gl.attachShader(program, shader);
  }
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) return null;
  gl.useProgram(program);
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
  const corner = gl.getAttribLocation(program, "a");
  gl.enableVertexAttribArray(corner);
  gl.vertexAttribPointer(corner, 2, gl.FLOAT, false, 0, 0);
  const at = (name: string) => gl.getUniformLocation(program, name);
  const u = { R: at("R"), M: at("M"), X: at("X"), Q: at("Q"), K: at("K"), I: at("I"), N: at("N"), B: at("B") };
  canvas.addEventListener("webglcontextlost", () => { RENDERER = undefined; }, { once: true });
  return {
    canvas,
    draw: (size, ratio, f) => {
      const px = Math.round(size * ratio);
      if (canvas.width !== px) { canvas.width = px; canvas.height = px; }
      gl.viewport(0, 0, px, px);
      gl.uniform2f(u.R, size, size);
      gl.uniform2f(u.M, f.mx, f.my);
      gl.uniform1f(u.X, f.depth * 4);
      gl.uniform1f(u.Q, ratio);
      gl.uniform1f(u.K, f.dark ? 1 : 0);
      gl.uniform1f(u.I, f.index);
      gl.uniform1f(u.N, f.count);
      gl.uniform3f(u.B, ...f.ring);
      gl.clear(gl.COLOR_BUFFER_BIT);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    },
  };
}
const lensRenderer = () => (RENDERER === undefined ? (RENDERER = createRenderer()) : RENDERER);

/** The lens ring wears the logo colour, so it follows the theme colour chosen in settings. */
function ringColor(): [number, number, number] {
  const hex = getComputedStyle(document.documentElement).getPropertyValue("--logo-bg-mid").trim().match(/^#([0-9a-f]{6})$/i)?.[1] ?? "ef4023";
  return [0, 2, 4].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255) as [number, number, number];
}

const SHUTTER = { stiffness: 230, damping: 21 };
const DRIFT = { stiffness: 120, damping: 22 };

export interface EffortLensProps {
  size: number;
  /** 0 = shallowest level, 1 = deepest; below 0 the blades close. */
  depth: number;
  /** Selected level on the engraved scale, fractional while dragging; null = none. */
  index: number | null;
  count: number;
  /** Pointer over the control, -1..1 on both axes: reflections drift with it. */
  pointerX: MotionValue<number>;
  pointerY: MotionValue<number>;
  /** Shown instead of the lens where WebGL is unavailable. */
  fallbackEffort: string;
}

/** Draws only while something moves; a resting lens costs nothing. */
export function EffortLens({ size, depth, index, count, pointerX, pointerY, fallbackEffort }: EffortLensProps) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const still = useReducedMotion();
  const open = useSpring(-0.25, SHUTTER);
  const mark = useSpring(index ?? -2, SHUTTER);
  const mx = useSpring(pointerX, DRIFT);
  const my = useSpring(pointerY, DRIFT);

  const paint = useCallback(() => {
    const canvas = canvasRef.current, ctx = canvas?.getContext("2d"), lens = lensRenderer();
    if (!canvas || !ctx || !lens) return;
    // Rendered above screen resolution: the fine engraving and knurling need it.
    const ratio = Math.min(3, (window.devicePixelRatio || 1) * 1.5);
    lens.draw(size, ratio, {
      depth: open.get(), index: mark.get(), count, mx: still ? 0 : mx.get(), my: still ? 0 : my.get(),
      dark: document.documentElement.dataset.theme === "dark", ring: ringColor(),
    });
    if (canvas.width !== lens.canvas.width) { canvas.width = lens.canvas.width; canvas.height = lens.canvas.height; }
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    ctx.drawImage(lens.canvas, 0, 0);
  }, [size, count, still, open, mark, mx, my]);

  useMotionValueEvent(open, "change", paint);
  useMotionValueEvent(mark, "change", paint);
  useMotionValueEvent(mx, "change", paint);
  useMotionValueEvent(my, "change", paint);

  useEffect(() => {
    if (still) { open.jump(depth); mark.jump(index ?? -2); }
    else { open.set(depth); mark.set(index ?? -2); }
    paint();
  }, [depth, index, still, open, mark, paint]);

  if (!lensRenderer()) {
    return <span className="flex items-center justify-center" style={{ width: size, height: size }}><EffortGlyph effort={fallbackEffort} size={size * 0.72} /></span>;
  }
  return <canvas ref={canvasRef} aria-hidden="true" className="block" style={{ width: size, height: size }} />;
}
