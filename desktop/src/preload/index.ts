import { contextBridge, ipcRenderer } from "electron";
import type { Attention, DesktopAction } from "../main/attention";
import type { DesktopTheme } from "../main/theme";
import type { UpdateState } from "../main/updater";

export type WindowControlAction = "minimize" | "maximize" | "close";
export type { DesktopTheme };
export interface DesktopThemeResult { ok: boolean; theme: DesktopTheme; isDark: boolean }
export interface DesktopInfo {
  version: string; platform: NodeJS.Platform; isPackaged: boolean; isFullScreen: boolean;
  shortcut: string; launchAtLogin: boolean; closeToTray: boolean; releaseWindowOnHide: boolean;
  autoCheckUpdates: boolean; codeDir: string; zenoRoot: string; port: number;
}
export interface DesktopSettingsPatch {
  launchAtLogin?: boolean; closeToTray?: boolean; releaseWindowOnHide?: boolean;
  autoCheckUpdates?: boolean; shortcut?: string;
}
export interface CalendarAccessResult {
  ok: boolean; permission: "granted" | "denied" | "not_determined" | "restricted" | "unknown"; error?: string;
}

export interface OpenLocalFileResult { ok: boolean; path?: string; error?: string }
export interface PickDirectoryResult { ok: boolean; canceled?: boolean; path?: string; error?: string }

const subscribe = <T>(channel: string, cb: (value: T) => void): (() => void) => {
  const listener = (_e: Electron.IpcRendererEvent, value: T) => cb(value);
  ipcRenderer.on(channel, listener);
  return () => ipcRenderer.removeListener(channel, listener);
};

/** For the menu bar panel (`/tray.html`); the main process takes these from that window only. */
const panel = {
  /** Also delivers the current value right after subscribing. */
  onAttention: (cb: (attention: Attention | null) => void): (() => void) => {
    let first = true;
    const off = subscribe<Attention | null>("zeno:panel-attention", (value) => { first = false; cb(value); });
    // A newer value may arrive before this answer.
    void ipcRenderer.invoke("zeno:panel-get-attention").then((value: Attention | null) => { if (first) cb(value); });
    return () => { first = false; off(); };
  },
  /** The panel came on screen. */
  onShow: (cb: () => void): (() => void) => subscribe<void>("zeno:panel-show", () => cb()),
  refresh: (): void => ipcRenderer.send("zeno:panel-refresh"),
  setHeight: (px: number): void => ipcRenderer.send("zeno:panel-height", px),
  /** Shows the console at that place and hides the panel. */
  open: (action?: DesktopAction): void => ipcRenderer.send("zeno:panel-open", action),
  hide: (): void => ipcRenderer.send("zeno:panel-hide"),
};

contextBridge.exposeInMainWorld("zenoDesktop", {
  platform: process.platform,
  getInfo: (): Promise<DesktopInfo> => ipcRenderer.invoke("zeno:get-desktop-info"),
  updateSettings: (patch: DesktopSettingsPatch): Promise<DesktopInfo> => ipcRenderer.invoke("zeno:update-desktop-settings", patch),
  testNotification: (): Promise<{ ok: boolean }> => ipcRenderer.invoke("zeno:test-notification"),
  openPath: (kind: "logs" | "workspace"): Promise<{ ok: boolean }> => ipcRenderer.invoke("zeno:open-path", kind),
  openLocalFile: (filePath: string, opts?: { reveal?: boolean }): Promise<OpenLocalFileResult> =>
    ipcRenderer.invoke("zeno:open-local-file", filePath, opts),
  pickDirectory: (opts?: { title?: string; defaultPath?: string }): Promise<PickDirectoryResult> =>
    ipcRenderer.invoke("zeno:pick-directory", opts),
  requestCalendarAccess: (): Promise<CalendarAccessResult> => ipcRenderer.invoke("zeno:calendar-request-access"),
  windowControl: (action: WindowControlAction): Promise<{ ok: boolean }> => ipcRenderer.invoke("zeno:window-control", action),
  /** PNG data URLs; null: the app's own icons. */
  setLogo: (logo: { app: string; tray: string } | null): Promise<{ ok: boolean }> => ipcRenderer.invoke("zeno:set-logo", logo),
  setTheme: (theme: DesktopTheme): Promise<DesktopThemeResult> => ipcRenderer.invoke("zeno:set-theme", theme),
  getUpdateState: (): Promise<UpdateState> => ipcRenderer.invoke("zeno:update-get-state"),
  checkForUpdates: (): Promise<UpdateState> => ipcRenderer.invoke("zeno:update-check"),
  downloadUpdate: (): Promise<UpdateState> => ipcRenderer.invoke("zeno:update-download"),
  installUpdate: (): Promise<{ ok: boolean; error?: string }> => ipcRenderer.invoke("zeno:update-install"),
  openUpdateWindow: (): Promise<{ ok: boolean }> => ipcRenderer.invoke("zeno:update-open-window"),
  closeUpdateWindow: (): Promise<{ ok: boolean }> => ipcRenderer.invoke("zeno:update-close-window"),
  /** `query`: which session, as `/changes.html` takes it. */
  openChangesWindow: (page: { query: string; title: string }): Promise<{ ok: boolean }> => ipcRenderer.invoke("zeno:changes-open-window", page),
  skipUpdateVersion: (): Promise<{ ok: boolean }> => ipcRenderer.invoke("zeno:update-skip-version"),
  openUpdateSettings: (): Promise<{ ok: boolean }> => ipcRenderer.invoke("zeno:update-open-settings"),
  /** Also hands over what was asked for before the console was there. */
  onAction: (cb: (action: DesktopAction) => void): (() => void) => {
    const off = subscribe("zeno:action", cb);
    void ipcRenderer.invoke("zeno:take-action").then((action: DesktopAction | null) => { if (action) cb(action); });
    return off;
  },
  /** Finished turns moved back to the to-dos, so the tray does not count them. */
  setDismissedTurns: (turns: Record<string, string>): Promise<void> => ipcRenderer.invoke("zeno:set-dismissed-turns", turns),
  onFullscreenChange: (cb: (isFullScreen: boolean) => void): (() => void) => subscribe("zeno:fullscreen", cb),
  onUpdateState: (cb: (state: UpdateState) => void): (() => void) => subscribe("zeno:update-state", cb),
  panel,
});
