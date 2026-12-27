import { BrowserWindow, ipcMain, screen, shell, type Rectangle } from "electron";
import { parseDesktopAction, type Attention, type DesktopAction } from "./attention";
import { panelBounds } from "./panelBounds";

const WIDTH = 324;
/** Until the page reports its own. */
const FIRST_HEIGHT = 420;
/** A page that never reports its height is shown anyway. */
const FIRST_SHOW_MS = 1500;
/** The click that closes the panel first takes the focus from it, which hides it. */
const REOPEN_MS = 400;
/** Chromium's code for a load that another one replaced. */
const ERR_ABORTED = -3;

export interface TrayPanelOptions {
  getUrl: () => string;
  webPreferences: Electron.WebPreferences;
  /** How long a hidden panel is kept. */
  releaseDelayMs: () => number;
  isInternalUrl: (url: string) => boolean;
  getAttention: () => Attention | null;
  onVisible: (visible: boolean) => void;
  onRefresh: () => void;
  onOpen: (action?: DesktopAction) => void;
  /** Runs before the page loads. */
  onWindow?: (win: BrowserWindow) => void;
}

export interface TrayPanel {
  toggle: (tray: Rectangle) => void;
  hide: () => void;
  setAttention: (attention: Attention | null) => void;
  destroy: () => void;
  registerIpc: () => void;
}

/** The panel under the macOS menu bar icon: a page of the local service in a window that leaves other apps in front. */
export function createTrayPanel(opts: TrayPanelOptions): TrayPanel {
  let win: BrowserWindow | null = null;
  let icon: Rectangle | null = null;
  let height: number | null = null;
  /** Open, or about to be once the page has its height. */
  let open = false;
  let shown = false;
  let blurredAt = 0;
  let firstShow: NodeJS.Timeout | null = null;
  let release: NodeJS.Timeout | null = null;

  const stopTimers = () => {
    if (firstShow) clearTimeout(firstShow);
    if (release) clearTimeout(release);
    firstShow = release = null;
  };
  const place = () => {
    if (!win || !icon) return;
    win.setBounds(panelBounds(icon, screen.getDisplayMatching(icon).workArea, { width: WIDTH, height: height ?? FIRST_HEIGHT }), false);
  };
  const show = () => {
    if (!win || !open || shown) return;
    stopTimers();
    place();
    shown = true;
    win.show();
    win.webContents.send("zeno:panel-show");
    opts.onVisible(true);
  };
  const left = () => {
    stopTimers();
    open = false;
    if (!shown) return;
    shown = false;
    opts.onVisible(false);
  };
  const destroy = () => {
    const old = win;
    left();
    win = height = null;
    if (old && !old.isDestroyed()) old.destroy();
  };
  const hide = () => {
    if (!win || !open) return;
    left();
    win.hide();
    release = setTimeout(destroy, opts.releaseDelayMs());
  };

  const create = (): BrowserWindow => {
    const w = new BrowserWindow({
      // Takes the keyboard without bringing the console forward.
      type: "panel", title: "Zeno", width: WIDTH, height: FIRST_HEIGHT, show: false, frame: false, hasShadow: true, skipTaskbar: true,
      resizable: false, movable: false, minimizable: false, maximizable: false, fullscreenable: false,
      vibrancy: "popover", visualEffectState: "active", backgroundColor: "#00000000", webPreferences: opts.webPreferences,
    });
    w.setAlwaysOnTop(true, "pop-up-menu");
    // Without the skip the dock icon would come and go.
    w.setVisibleOnAllWorkspaces(true, { visibleOnFullScreen: true, skipTransformProcessType: true });
    opts.onWindow?.(w);
    w.on("blur", () => { if (win === w && shown) { blurredAt = Date.now(); hide(); } });
    w.on("closed", () => { if (win === w) { win = null; destroy(); } });
    const page = w.webContents;
    // The next click starts afresh. Not from inside the event of the page that goes away.
    const failed = () => setImmediate(() => { if (win === w) destroy(); });
    page.on("did-fail-load", (_e, code, _text, _url, isMainFrame) => { if (isMainFrame && code !== ERR_ABORTED) failed(); });
    page.on("did-navigate", (_e, _url, status) => { if (status >= 400) failed(); });
    page.on("render-process-gone", failed);
    const leave = (url: string) => { if (!opts.isInternalUrl(url)) void shell.openExternal(url); };
    page.setWindowOpenHandler(({ url }) => { leave(url); return { action: "deny" }; });
    page.on("will-navigate", (event, url) => { if (url !== page.getURL()) { event.preventDefault(); leave(url); } });
    // A failure is handled above.
    w.loadURL(opts.getUrl()).catch(() => {});
    return w;
  };

  const setHeight = (px: unknown) => {
    if (typeof px !== "number" || !Number.isFinite(px) || px <= 0) return;
    height = Math.ceil(px);
    if (shown) place();
    else show();
  };
  const fromPanel = (event: { sender: Electron.WebContents }) => win !== null && !win.isDestroyed() && event.sender === win.webContents;

  return {
    toggle: (tray) => {
      if (open) return hide();
      if (Date.now() - blurredAt < REOPEN_MS) return;
      stopTimers();
      [icon, open] = [tray, true];
      win ??= create();
      if (height !== null) show();
      else firstShow = setTimeout(show, FIRST_SHOW_MS);
    },
    hide,
    setAttention: (attention) => { if (win && !win.isDestroyed()) win.webContents.send("zeno:panel-attention", attention); },
    destroy,
    registerIpc: () => {
      ipcMain.handle("zeno:panel-get-attention", (e) => (fromPanel(e) ? opts.getAttention() : null));
      ipcMain.on("zeno:panel-refresh", (e) => { if (fromPanel(e)) opts.onRefresh(); });
      ipcMain.on("zeno:panel-height", (e, px: unknown) => { if (fromPanel(e)) setHeight(px); });
      ipcMain.on("zeno:panel-hide", (e) => { if (fromPanel(e)) hide(); });
      ipcMain.on("zeno:panel-open", (e, raw: unknown) => {
        const action = parseDesktopAction(raw);
        if (!fromPanel(e) || (raw != null && !action)) return;
        hide();
        opts.onOpen(action ?? undefined);
      });
    },
  };
}
