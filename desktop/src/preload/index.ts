import { contextBridge, ipcRenderer } from "electron";

export type DesktopAction = "open-settings";
export type WindowControlAction = "minimize" | "maximize" | "close";
export interface DesktopInfo {
  version: string; platform: NodeJS.Platform; isPackaged: boolean; isFullScreen: boolean;
  shortcut: string; launchAtLogin: boolean; closeToTray: boolean; releaseWindowOnHide: boolean;
  codeDir: string; zenoRoot: string; port: number;
}
export interface DesktopSettingsPatch { launchAtLogin?: boolean; closeToTray?: boolean; releaseWindowOnHide?: boolean; shortcut?: string }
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
  onAction: (cb: (action: DesktopAction) => void): (() => void) => subscribe("zeno:action", cb),
  onFullscreenChange: (cb: (isFullScreen: boolean) => void): (() => void) => subscribe("zeno:fullscreen", cb),
});
