import { shell, type WebContents } from "electron";

/** Chromium's code for a load that another one replaced. */
const ERR_ABORTED = -3;

export interface ServicePageOptions {
  isInternalUrl: (url: string) => boolean;
  /** The page did not load, or its process went away. */
  onFailed: () => void;
}

/** For the small windows that show one page of the local service: links leave to the browser, failures are reported. */
export function guardServicePage(page: WebContents, { isInternalUrl, onFailed }: ServicePageOptions): void {
  // Not from inside the event of the page that goes away.
  const failed = () => setImmediate(onFailed);
  page.on("did-fail-load", (_e, code, _text, _url, isMainFrame) => { if (isMainFrame && code !== ERR_ABORTED) failed(); });
  page.on("did-navigate", (_e, _url, status) => { if (status >= 400) failed(); });
  page.on("render-process-gone", failed);
  const leave = (url: string) => { if (!isInternalUrl(url)) void shell.openExternal(url); };
  page.setWindowOpenHandler(({ url }) => { leave(url); return { action: "deny" }; });
  page.on("will-navigate", (event, url) => { if (url !== page.getURL()) { event.preventDefault(); leave(url); } });
}
