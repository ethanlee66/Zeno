import { BrowserWindow, nativeTheme } from "electron";
import { guardServicePage } from "./servicePage";
import { resolveWindowThemeVisuals } from "./theme";

/** A page that loaded but never reports its first paint is shown anyway. */
const FIRST_SHOW_MS = 1_200;
/** A service that accepts the connection but never answers. */
const LOAD_TIMEOUT_MS = 10_000;

export interface PageWindowOptions {
  /** Another page than the one on screen replaces it in the same window. A change after `#` alone does not. */
  getUrl: () => string;
  getTitle: () => string;
  /** Size, place and what the window can do, read when it is created. */
  getFrame: () => Electron.BrowserWindowConstructorOptions;
  webPreferences: Electron.WebPreferences;
  isInternalUrl: (url: string) => boolean;
  /** The owner closes it; the window is still there. */
  onClose?: (win: BrowserWindow) => void;
  /** The owner closed it. */
  onClosed?: () => void;
}

export interface PageWindow {
  /** `focus: false` leaves the keyboard where it is. Resolves to false when the page could not be shown. */
  open: (opts?: { focus?: boolean }) => Promise<boolean>;
  close: () => void;
  send: (channel: string, value: unknown) => void;
  current: () => BrowserWindow | null;
  isShown: () => boolean;
  destroy: () => void;
}

const withoutHash = (url: string) => url.split("#", 1)[0];

/** A window of its own for one page of the local service, independent of the console window. At most one is open. */
export function createPageWindow(opts: PageWindowOptions): PageWindow {
  let win: BrowserWindow | null = null;
  let loadedUrl = "";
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

  const load = (w: BrowserWindow) => {
    loadedUrl = opts.getUrl();
    // A failure is reported by `guardServicePage`.
    w.loadURL(loadedUrl).catch(() => {});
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
      ...opts.getFrame(), title: opts.getTitle(), show: false, backgroundColor: visuals.backgroundColor,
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
    w.on("close", () => { if (win === w) opts.onClose?.(w); });
    w.on("closed", () => {
      if (win !== w) return;
      win = null;
      settle(false);
      opts.onClosed?.();
    });
    guardServicePage(w.webContents, { isInternalUrl: opts.isInternalUrl, onFailed: failed });
    startTimer(failed, LOAD_TIMEOUT_MS);
    load(w);
    return w;
  };

  return {
    open: ({ focus = true } = {}) => {
      if (win && !win.isDestroyed()) {
        win.setTitle(opts.getTitle());
        if (withoutHash(opts.getUrl()) !== withoutHash(loadedUrl)) load(win);
      }
      if (opening) {
        opening.focus ||= focus;
        return opening.shown;
      }
      if (win && !win.isDestroyed()) {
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
    send: (channel, value) => { if (win && !win.isDestroyed()) win.webContents.send(channel, value); },
    current: () => win,
    isShown: () => Boolean(win && !win.isDestroyed() && win.isVisible() && !win.isMinimized()),
    destroy,
  };
}
