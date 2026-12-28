import type { BrowserWindow } from "electron";
import type { WindowBounds } from "./config";
import { createPageWindow, type PageWindowOptions } from "./pageWindow";

export interface ChangesWindowOptions extends Pick<PageWindowOptions, "webPreferences" | "isInternalUrl"> {
  /** Address of a page of the local service. */
  pageUrl: (page: string) => string;
  /** Title without the name of a to-do or topic. */
  getTitle: () => string;
  /** Where the window was last, moved if that is off the screens by now. */
  getBounds: () => WindowBounds;
  saveBounds: (bounds: WindowBounds) => void;
  onClosed: () => void;
}

export interface ChangesWindow {
  /** `page` comes from the console: `{ query, title }`, the session as `/changes.html` takes it. */
  open: (page: unknown) => Promise<boolean>;
  current: () => BrowserWindow | null;
  destroy: () => void;
}

/** The window with the code changes of a session. It moves on to the session asked for last. */
export function createChangesWindow(opts: ChangesWindowOptions): ChangesWindow {
  let shown = { query: "", title: "" };
  const save = (win: BrowserWindow) => opts.saveBounds(win.getNormalBounds());
  const win = createPageWindow({
    webPreferences: opts.webPreferences,
    isInternalUrl: opts.isInternalUrl,
    // The title is not sent to the service.
    getUrl: () => opts.pageUrl(`changes.html?${shown.query}#${encodeURIComponent(shown.title)}`),
    getTitle: () => [shown.title, opts.getTitle()].filter(Boolean).join(" · "),
    getFrame: () => {
      const { width, height, x, y } = opts.getBounds();
      return { width, height, ...(x !== undefined && y !== undefined ? { x, y } : {}), minWidth: 720, minHeight: 480 };
    },
    onClose: save,
    onClosed: opts.onClosed,
  });
  return {
    open: (page) => {
      const { query, title } = (page ?? {}) as { query?: unknown; title?: unknown };
      if (typeof query !== "string" || !query) return Promise.resolve(false);
      shown = { query: new URLSearchParams(query).toString(), title: typeof title === "string" ? title : "" };
      return win.open();
    },
    current: win.current,
    destroy: () => {
      const open = win.current();
      if (open && !open.isDestroyed()) save(open);
      win.destroy();
    },
  };
}
