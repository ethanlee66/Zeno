import { BrowserWindow, nativeTheme } from "electron";
import { guardServicePage } from "./servicePage";
import { resolveWindowThemeVisuals } from "./theme";
import type { UpdateState } from "./updaterRules";

const WIDTH = 480;
const HEIGHT = 460;
const MIN_WIDTH = 420;
const MIN_HEIGHT = 360;
/** A page that loaded but never reports its first paint is shown anyway. */
const FIRST_SHOW_MS = 1_200;
/** A service that accepts the connection but never answers. */
const LOAD_TIMEOUT_MS = 10_000;

export interface UpdateWindowOptions {
  getUrl: () => string;
  getTitle: () => string;
  webPreferences: Electron.WebPreferences;
  isInternalUrl: (url: string) => boolean;
  /** The owner closed it. */
  onClosed: () => void;
}

export interface UpdateWindow {
  /** `focus: false` leaves the keyboard where it is. Resolves to false when the page could not be shown. */
  open: (opts?: { focus?: boolean }) => Promise<boolean>;
  close: () => void;
  sendState: (state: UpdateState) => void;
  current: () => BrowserWindow | null;
  isShown: () => boolean;
  destroy: () => void;
}

/** The Software Update window: a page of the local service, independent of the console window. */
export function createUpdateWindow(opts: UpdateWindowOptions): UpdateWindow {
  let win: BrowserWindow | null = null;
  /** Until the page is there or has failed. */
  let opening: { focus: boolean; shown: Promise<boolean>; settle: (ok: boolean) => void } | null = null;
  let timer: NodeJS.Timeout | null = null;

  const startTimer = (fn: () => void, ms: number) => {
    if (timer) clearTimeout(timer);
    timer = setTimeout(fn, ms);
  };
  const settle = (ok: boolean) => {
    if (timer) clearTimeout(timer);
    timer = null;
    opening?.settle(ok);
    opening = null;
  };
  const reveal = (w: BrowserWindow, focus: boolean) => {
    if (w.isMinimized()) w.restore();
    if (focus) { w.show(); w.focus(); }
    else w.showInactive();
  };
  const destroy = () => {
    const old = win;
    win = null;
    if (old && !old.isDestroyed()) old.destroy();
    settle(false);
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
      title: opts.getTitle(), width: WIDTH, height: HEIGHT, minWidth: MIN_WIDTH, minHeight: MIN_HEIGHT, show: false,
      maximizable: false, fullscreenable: false, backgroundColor: visuals.backgroundColor,
      ...titlebarOpts, webPreferences: opts.webPreferences,
    });
    w.setMenuBarVisibility(false);
    // The title is ours, not the one of the page.
    w.on("page-title-updated", (event) => event.preventDefault());

    const failed = () => { if (win === w) destroy(); };
    let loaded = false;
    // Also comes for Chromium's own error page, which must not flash up.
    const firstShow = () => {
      if (win !== w || !loaded || !opening) return;
      reveal(w, opening.focus);
      settle(true);
    };
    w.on("ready-to-show", firstShow);
    w.webContents.on("did-navigate", (_e, _url, status) => {
      if (win !== w || !opening || status >= 400) return;
      loaded = true;
      startTimer(firstShow, FIRST_SHOW_MS);
    });
    w.on("closed", () => {
      if (win !== w) return;
      win = null;
      settle(false);
      opts.onClosed();
    });
    guardServicePage(w.webContents, { isInternalUrl: opts.isInternalUrl, onFailed: failed });
    startTimer(failed, LOAD_TIMEOUT_MS);
    // A failure is handled above.
    w.loadURL(opts.getUrl()).catch(() => {});
    return w;
  };

  return {
    open: ({ focus = true } = {}) => {
      if (opening) {
        opening.focus ||= focus;
        return opening.shown;
      }
      if (win && !win.isDestroyed()) {
        win.setTitle(opts.getTitle());
        reveal(win, focus);
        return Promise.resolve(true);
      }
      let done: (ok: boolean) => void = () => {};
      const shown = new Promise<boolean>((resolve) => { done = resolve; });
      opening = { focus, shown, settle: done };
      win = create();
      return shown;
    },
    close: () => { if (win && !win.isDestroyed()) win.close(); },
    sendState: (state) => { if (win && !win.isDestroyed()) win.webContents.send("zeno:update-state", state); },
    current: () => win,
    isShown: () => Boolean(win && !win.isDestroyed() && win.isVisible() && !win.isMinimized()),
    destroy,
  };
}
