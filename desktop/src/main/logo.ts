import fs from "node:fs";
import path from "node:path";

/** The look of Zeno chosen in the console, kept as pictures so that the Dock and the menu bar have it from the start. */

const PARTS = ["app", "tray"] as const;
export type LogoFiles = Record<(typeof PARTS)[number], string>;

const MAX_BYTES = 2_000_000;
const PREFIX = "data:image/png;base64,";
const PNG = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

function pngOf(value: unknown): Buffer | null {
  if (typeof value !== "string" || !value.startsWith(PREFIX) || value.length > MAX_BYTES * 1.4) return null;
  const bytes = Buffer.from(value.slice(PREFIX.length), "base64");
  return bytes.subarray(0, PNG.length).equals(PNG) ? bytes : null;
}

export const logoFiles = (dir: string): LogoFiles => ({ app: path.join(dir, "logo-app.png"), tray: path.join(dir, "logo-tray.png") });

/** The kept pictures, or null when the app's own icons apply. */
export function keptLogo(dir: string): LogoFiles | null {
  const files = logoFiles(dir);
  return PARTS.every((part) => fs.existsSync(files[part])) ? files : null;
}

/** Keeps what the console sent; null goes back to the app's own icons. Returns false when it is not two pictures. */
export function keepLogo(dir: string, logo: unknown): boolean {
  const files = logoFiles(dir);
  if (logo === null) {
    for (const part of PARTS) fs.rmSync(files[part], { force: true });
    return true;
  }
  const sent = (logo ?? {}) as Record<string, unknown>, app = pngOf(sent.app), tray = pngOf(sent.tray);
  if (!app || !tray) return false;
  fs.writeFileSync(files.app, app);
  fs.writeFileSync(files.tray, tray);
  return true;
}
