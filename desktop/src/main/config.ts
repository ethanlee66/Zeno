import fs from "node:fs";
import path from "node:path";
import { parseDesktopTheme, type DesktopTheme } from "./theme";
import type { UpdateReminder } from "./updatePrompt";

export interface WindowBounds { x?: number; y?: number; width: number; height: number; isMaximized?: boolean }
export interface DesktopConfig {
  /** Data root (owner data: config/, todos/, state/ …); persisted only under this key. */
  codeDir?: string; dataRoot?: string; backendDir?: string;
  /** Per-user state dir passed to services as ZENO_STATE_DIR (unset = backend default). */
  stateDir?: string;
  port: number; shortcut: string; launchAtLogin: boolean; closeToTray: boolean;
  releaseWindowOnHide: boolean; hideReleaseDelayMs: number; autoCheckUpdates: boolean;
  skippedUpdateVersion?: string; updateReminder?: UpdateReminder; windowBounds?: WindowBounds; changesBounds?: WindowBounds; theme?: DesktopTheme;
}

export const DEFAULT_DESKTOP_CONFIG: DesktopConfig = {
  port: 3721, shortcut: "CommandOrControl+Shift+J", launchAtLogin: true,
  closeToTray: true, releaseWindowOnHide: true, hideReleaseDelayMs: 5 * 60 * 1000,
  autoCheckUpdates: true,
};

export function loadDesktopConfig(configPath: string): DesktopConfig {
  try {
    if (!fs.existsSync(configPath)) return { ...DEFAULT_DESKTOP_CONFIG };
    const raw = JSON.parse(fs.readFileSync(configPath, "utf-8"));
    if (!raw || typeof raw !== "object") return { ...DEFAULT_DESKTOP_CONFIG };
    const cfg: DesktopConfig = { ...DEFAULT_DESKTOP_CONFIG };
    for (const k of ["codeDir", "dataRoot", "backendDir", "stateDir", "shortcut", "skippedUpdateVersion"] as const) {
      if (typeof raw[k] === "string" && raw[k].trim()) cfg[k] = raw[k].trim();
    }
    // Pre-rename key (see legacy.ts); dropped from the file on the next save.
    if (!cfg.dataRoot && typeof raw.jarvisRoot === "string" && raw.jarvisRoot.trim()) cfg.dataRoot = raw.jarvisRoot.trim();
    if (typeof raw.port === "number" && raw.port > 0 && raw.port < 65536) cfg.port = Math.trunc(raw.port);
    for (const k of ["launchAtLogin", "closeToTray", "releaseWindowOnHide", "autoCheckUpdates"] as const) {
      if (typeof raw[k] === "boolean") cfg[k] = raw[k];
    }
    if (typeof raw.hideReleaseDelayMs === "number" && raw.hideReleaseDelayMs >= 5000) cfg.hideReleaseDelayMs = Math.trunc(raw.hideReleaseDelayMs);
    for (const k of ["windowBounds", "changesBounds"] as const) {
      const wb = raw[k];
      if (!wb || typeof wb !== "object") continue;
      cfg[k] = {
        width: typeof wb.width === "number" && wb.width >= 600 ? Math.trunc(wb.width) : 1280,
        height: typeof wb.height === "number" && wb.height >= 480 ? Math.trunc(wb.height) : 840,
        ...(typeof wb.x === "number" ? { x: Math.trunc(wb.x) } : {}),
        ...(typeof wb.y === "number" ? { y: Math.trunc(wb.y) } : {}),
        ...(typeof wb.isMaximized === "boolean" ? { isMaximized: wb.isMaximized } : {}),
      };
    }
    const reminder = raw.updateReminder;
    if (typeof reminder?.version === "string" && Number.isFinite(reminder.at)) {
      cfg.updateReminder = { version: reminder.version, at: reminder.at };
    }
    const theme = parseDesktopTheme(raw.theme);
    if (theme) cfg.theme = theme;
    return cfg;
  } catch {
    return { ...DEFAULT_DESKTOP_CONFIG };
  }
}

export function saveDesktopConfig(configPath: string, next: DesktopConfig): void {
  fs.mkdirSync(path.dirname(configPath), { recursive: true });
  const tmpPath = `${configPath}.${process.pid}.tmp`;
  fs.writeFileSync(tmpPath, `${JSON.stringify(next, null, 2)}\n`, "utf-8");
  fs.renameSync(tmpPath, configPath);
}
