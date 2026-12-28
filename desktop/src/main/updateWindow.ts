import { BrowserWindow, nativeTheme, shell } from "electron";
import { resolveWindowThemeVisuals } from "./theme";
import type { UpdateState } from "./updater";

const WIDTH = 480;
const HEIGHT = 460;
const MIN_WIDTH = 420;
const MIN_HEIGHT = 360;
const FIRST_SHOW_MS = 1200;
/** Chromium's code for a load that another one replaced. */
const ERR_ABORTED = -3;

export interface UpdateWindowOptions {
  getUrl: () => string;
  getTitle: () => string;
  webPreferences: Electron.WebPreferences;
  isInternalUrl: (url: string) => boolean;
  getState: () => UpdateState | null;
}

export interface UpdateWindow {
  open: () => void;
  close: () => void;
  sendState: (state: UpdateState) => void;
  applyTheme: () => void;
  destroy: () => void;
  isOpen: () => boolean;
}

/**
 * Standalone Sparkle-style Software Update window, independent of the main console window:
 * movable, theme-aware, does not block the main window, and can pop up even while Zeno lives in the tray.
 */
export function createUpdateWindow(opts: UpdateWindowOptions): UpdateWindow {
  let win: BrowserWindow | null = null;
  let showTimer: NodeJS.Timeout | null = null;

  const stopTimer = () => {
    if (showTimer) {
      clearTimeout(showTimer);
      showTimer = null;
    }
  };

  const applyThemeTo = (target: BrowserWindow | null) => {
    if (!target || target.isDestroyed()) return;
    const visuals = resolveWindowThemeVisuals(nativeTheme.shouldUseDarkColors);
    target.setBackgroundColor(visuals.backgroundColor);
    if (process.platform === "win32") {
      try { target.setTitleBarOverlay(visuals.titleBarOverlay); } catch { /* ignore */ }
    }
  };

  const reveal = (target: BrowserWindow) => {
    stopTimer();
    if (target.isDestroyed()) return;
    if (target.isMinimized()) target.restore();
    if (!target.isVisible()) target.show();
    target.focus();
  };

  const destroy = () => {
    stopTimer();
    const old = win;
    win = null;
    if (old && !old.isDestroyed()) old.destroy();
  };

  const create = (): BrowserWindow => {
    const visuals = resolveWindowThemeVisuals(nativeTheme.shouldUseDarkColors);
    const titlebarOpts: Electron.BrowserWindowConstructorOptions =
      process.platform === "darwin"
        ? { titleBarStyle: "hiddenInset", trafficLightPosition: { x: 14, y: 14 } }
        : process.platform === "win32"
          ? { titleBarStyle: "hidden", titleBarOverlay: visuals.titleBarOverlay }
          : { frame: true };

    const w = new BrowserWindow({
      title: opts.getTitle(),
      width: WIDTH,
      height: HEIGHT,
      minWidth: MIN_WIDTH,
      minHeight: MIN_HEIGHT,
      show: false,
      resizable: true,
      minimizable: true,
      maximizable: false,
      fullscreenable: false,
      backgroundColor: visuals.backgroundColor,
      ...titlebarOpts,
      webPreferences: opts.webPreferences,
    });
    w.setMenuBarVisibility(false);

    w.once("ready-to-show", () => { if (win === w) reveal(w); });
    w.on("closed", () => { if (win === w) { stopTimer(); win = null; } });

    const page = w.webContents;
    const failed = () => setImmediate(() => { if (win === w) destroy(); });
    page.on("did-fail-load", (_e, code, _text, _url, isMainFrame) => { if (isMainFrame && code !== ERR_ABORTED) failed(); });
    page.on("did-navigate", (_e, _url, status) => { if (status >= 400) failed(); });
    page.on("render-process-gone", failed);
    page.on("did-finish-load", () => {
      if (win !== w || w.isDestroyed()) return;
      const st = opts.getState();
      if (st) w.webContents.send("zeno:update-state", st);
    });

    const leave = (url: string) => { if (!opts.isInternalUrl(url)) void shell.openExternal(url); };
    page.setWindowOpenHandler(({ url }) => { leave(url); return { action: "deny" }; });
    page.on("will-navigate", (event, url) => { if (url !== page.getURL()) { event.preventDefault(); leave(url); } });

    w.loadURL(opts.getUrl()).catch(() => {});
    showTimer = setTimeout(() => { if (win === w) reveal(w); }, FIRST_SHOW_MS);
    return w;
  };

  return {
    open: () => {
      if (win && !win.isDestroyed()) {
        win.setTitle(opts.getTitle());
        const st = opts.getState();
        if (st) win.webContents.send("zeno:update-state", st);
        reveal(win);
        return;
      }
      win = create();
    },
    close: () => {
      stopTimer();
      if (win && !win.isDestroyed()) win.close();
    },
    sendState: (state) => {
      if (win && !win.isDestroyed()) win.webContents.send("zeno:update-state", state);
    },
    applyTheme: () => applyThemeTo(win),
    destroy,
    isOpen: () => Boolean(win && !win.isDestroyed()),
  };
}
