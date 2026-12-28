import { logoMarkup, logoPainter, logoStencil, type TileColors } from "../logo/logoDrawing";
import { DEFAULT_LOGO, encodeLogo, type LogoStyle } from "../logo/logoStyle";
import { restingPose } from "../logo/zenoLogoMotion";

/** The chosen logo as a picture: for the tab, the start screen, shared images, the Dock and the menu bar. */

/** `index.html` reads it before the page starts. */
const KEY_IMAGE = "zeno.pref.logoImage";
let current = "/favicon.svg";
export const logoImageUrl = (): string => current;

export function accentColors(): TileColors {
  const css = getComputedStyle(document.documentElement), read = (name: string) => css.getPropertyValue(`--logo-${name}`).trim() || "#ef4023";
  return { start: read("bg-start"), mid: read("bg-mid"), end: read("bg-end"), glow: read("glow-start"), shadow: read("shadow") };
}

function drawnSvg(style: LogoStyle, inner: string, detail: "fine" | "coarse", viewBox: string, size: number): string {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", viewBox);
  svg.setAttribute("width", String(size));
  svg.setAttribute("height", String(size));
  svg.innerHTML = inner;
  logoPainter(svg, detail, style.furry)(restingPose(style));
  return `data:image/svg+xml,${encodeURIComponent(new XMLSerializer().serializeToString(svg))}`;
}

async function toPng(url: string, size: number): Promise<string> {
  const image = new Image();
  image.src = url;
  await image.decode();
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = size;
  canvas.getContext("2d")!.drawImage(image, 0, 0, size, size);
  return canvas.toDataURL("image/png");
}

let sent: string | null = null;
async function shareWithDesktop(style: LogoStyle): Promise<void> {
  const setLogo = window.zenoDesktop?.setLogo;
  // The menu bar panel and the other windows are pages of their own; one of them is enough.
  if (!setLogo || sent === current || window.location.pathname !== "/") return;
  sent = current;
  try {
    if (encodeLogo(style) === encodeLogo(DEFAULT_LOGO)) { await setLogo(null); return; }
    // macOS icons keep a margin; the menu bar shows 18 points, drawn at twice that.
    const app = await toPng(drawnSvg(style, logoMarkup(style, "app", "fine", accentColors()), "fine", "-12 -12 124 124", 512), 512);
    const tray = await toPng(drawnSvg(style, logoStencil(style, "tray"), "coarse", "4 4 92 92", 36), 36);
    await setLogo({ app, tray });
  } catch { sent = null; }
}

/** Called whenever the look or the accent may have changed. Does nothing when the picture stays the same. */
export function shareLogoImage(style: LogoStyle): void {
  if (typeof document === "undefined") return;
  const url = drawnSvg(style, logoMarkup(style, "icon", "coarse", accentColors()), "coarse", "0 0 100 100", 128);
  if (url !== current) {
    current = url;
    document.querySelector<HTMLLinkElement>('link[rel="icon"]')?.setAttribute("href", url);
    try { localStorage.setItem(KEY_IMAGE, url); } catch { /* the start screen then shows the standard logo */ }
  }
  void shareWithDesktop(style);
}
