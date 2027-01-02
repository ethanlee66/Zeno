import { FRAGMENT, SOFT_MATERIALS, SOFT_SHAPES, VERTEX } from "./softBodyShader.ts";
import { hexToRgb } from "./themeColors.ts";

export type SoftShape = (typeof SOFT_SHAPES)[number];
export type SoftMaterial = (typeof SOFT_MATERIALS)[number];
export interface SoftLook {
  shape: SoftShape; material: SoftMaterial;
  /** `#rrggbb`. The colour of the tile shines back on the body. */
  skin: string; tile: string;
}
/** A body without eyes, in a square picture. `embedded` draws it once more as text, for pictures that leave the page. */
export interface SoftBody { url: string; embedded: () => string | null }

/** How a picture lies around the middle of its body: half the width of the body is 1. */
export const SOFT_PLACE = { x: -1.948, y: -2.226, size: 3.896 } as const;
/** Pixels of a finished picture. It is drawn twice as large, which makes its edges smooth. */
const PIXELS = { fine: 480, coarse: 192 } as const;
const KEPT = 200;

interface Studio { gl: WebGL2RenderingContext; canvas: HTMLCanvasElement; at: (name: string) => WebGLUniformLocation | null }
function open(): Studio | null {
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = PIXELS.fine * 2;
  const gl = canvas.getContext("webgl2", { antialias: false, depth: false, powerPreference: "low-power" });
  if (!gl) return null;
  const program = gl.createProgram();
  for (const [type, text] of [[gl.VERTEX_SHADER, VERTEX], [gl.FRAGMENT_SHADER, FRAGMENT]] as const) {
    const shader = gl.createShader(type);
    if (!shader) return null;
    gl.shaderSource(shader, text);
    gl.compileShader(shader);
    gl.attachShader(program, shader);
  }
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
    console.warn("The logo is drawn without its 3D body:", gl.getProgramInfoLog(program));
    return null;
  }
  gl.useProgram(program);
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
  gl.enableVertexAttribArray(0);
  gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
  return { gl, canvas, at: (name) => gl.getUniformLocation(program, name) };
}

/** undefined: not tried yet; null: this computer cannot. */
let studio: Studio | null | undefined;
const linear = (hex: string) => hexToRgb(hex).map((v) => (v / 255) ** 2.2);

function photograph({ shape, material, skin, tile }: SoftLook, pixels: number): string | null {
  // The graphics process may have been restarted since the last picture.
  if (studio === undefined || studio?.gl.isContextLost()) studio = open();
  if (!studio) return null;
  const { gl, canvas, at } = studio, drawn = pixels * 2;
  gl.viewport(0, 0, drawn, drawn);
  gl.uniform1f(at("res"), drawn);
  gl.uniform1i(at("shape"), SOFT_SHAPES.indexOf(shape));
  gl.uniform1i(at("mat"), SOFT_MATERIALS.indexOf(material));
  gl.uniform3fv(at("skin"), linear(skin));
  gl.uniform3fv(at("tile"), linear(tile));
  gl.clear(gl.COLOR_BUFFER_BIT);
  gl.drawArrays(gl.TRIANGLES, 0, 3);
  if (gl.isContextLost()) return null;
  const small = document.createElement("canvas");
  small.width = small.height = pixels;
  const to = small.getContext("2d")!;
  to.imageSmoothingQuality = "high";
  to.drawImage(canvas, 0, canvas.height - drawn, drawn, drawn, 0, 0, pixels, pixels);
  return small.toDataURL("image/png");
}

function bodyOf(look: SoftLook, pixels: number): SoftBody | null {
  const text = photograph(look, pixels);
  if (!text) return null;
  const bytes = Uint8Array.from(atob(text.slice(text.indexOf(",") + 1)), (c) => c.charCodeAt(0));
  return { url: URL.createObjectURL(new Blob([bytes], { type: "image/png" })), embedded: () => photograph(look, pixels) };
}

const kept = new Map<string, SoftBody>();
/** Lets go of the picture that was not asked for the longest. One on the page stays: a logo that is put there anew would miss its body. */
function dropOldest(): void {
  for (const [key, body] of [...kept]) {
    kept.delete(key);
    if (!document.querySelector(`image[href="${body.url}"]`)) { URL.revokeObjectURL(body.url); return; }
    kept.set(key, body);
  }
}

/**
 * The body of Zeno or of a bot as a picture. It is drawn once for each look: shape, material and colours can be anything,
 * and a logo on the page costs no more than an image. null: no WebGL here, so the caller draws a plain body.
 */
export function softBody(look: SoftLook, detail: "fine" | "coarse"): SoftBody | null {
  if (typeof document === "undefined") return null;
  const key = `${look.shape} ${look.material} ${look.skin} ${look.tile} ${detail}`;
  const body = kept.get(key) ?? bodyOf(look, PIXELS[detail]);
  if (!body) return null;
  kept.delete(key);
  if (kept.size >= KEPT) dropOldest();
  kept.set(key, body);
  return body;
}
