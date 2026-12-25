/** Builds the sandboxed document for a page an agent shows in a conversation, and reads the messages it sends back.
 *  The page is untrusted: it runs in a frame without `allow-same-origin`, its CSP blocks every network request, and
 *  the `frame-src` policy in index.html keeps it from navigating itself to another site. */

export const HTML_VIEW_SANDBOX = "allow-scripts allow-forms";

const MAX_HEIGHT = 20_000;
const MIN_HEIGHT = 40;
const MAX_REPLY_CHARS = 500;

const CSP = [
  "default-src 'none'", "script-src 'unsafe-inline'", "style-src 'unsafe-inline'", "img-src data: blob:", "font-src data:",
  "media-src data: blob:", "form-action 'none'", "base-uri 'none'",
].join("; ");

/** Colours with no Zeno token. The chart colours are a colour-blind-safe order: use them from 1 upwards. */
const FIXED_VARS = {
  light: { warning: "#b45309", info: "#2563eb", charts: ["#257de0", "#f47230", "#00b894", "#f2a600", "#ee7fac", "#008a17"] },
  dark: { warning: "#fbbf24", info: "#60a5fa", charts: ["#338ced", "#e76624", "#00a888", "#d28e05", "#e24d8b", "#0aac23"] },
};

const TOKEN_VARS: Array<[name: string, token: string]> = [
  ["background", "--surface-shell"], ["foreground", "--ink-primary"], ["muted", "--surface-subtle"], ["muted-foreground", "--ink-muted"],
  ["card", "--surface-card"], ["card-foreground", "--ink-primary"], ["border", "--border-default"],
  ["primary", "--brand"], ["primary-foreground", "--on-brand"], ["success", "--live-ink"], ["destructive", "--danger-ink"],
];

export type HtmlViewScheme = "light" | "dark";

/** `token` reads a theme token of the console, e.g. `--ink-primary`. */
export function themeCss(scheme: HtmlViewScheme, token: (name: string) => string): string {
  const fixed = FIXED_VARS[scheme];
  const vars = [
    ...TOKEN_VARS.map(([name, from]) => `--${name}:${token(from).trim()}`),
    `--warning:${fixed.warning}`, `--info:${fixed.info}`,
    ...fixed.charts.map((color, i) => `--chart-${i + 1}:${color}`),
    "--radius:12px",
    `--font-sans:-apple-system,BlinkMacSystemFont,"Segoe UI","PingFang SC","Microsoft YaHei",sans-serif`,
    `--font-mono:"SF Mono",ui-monospace,Menlo,Consolas,monospace`,
  ];
  return `:root{color-scheme:${scheme};${vars.join(";")}}`;
}

/** `!important`: a page sized by its own viewport would grow with every resize of the frame. */
const BASE_CSS = `html,body{height:auto!important;min-height:0!important}
html{padding:8px;background:transparent}
body{margin:0;background:transparent;color:var(--foreground);font:14px/1.6 var(--font-sans);overflow-wrap:break-word}
*,*::before,*::after{box-sizing:border-box}
[data-reply]{cursor:pointer}`;

/** Runs inside the frame. Reports the content height, sends `data-reply` clicks and web links to the console, and keeps
 *  every link from leaving the page. Content that a script sizes by the frame would grow with every report, so growth that
 *  comes with a change of the frame's height is reported only a few times. */
const BRIDGE = `(() => {
  const post = (type, value) => parent.postMessage({ zenoHtmlView: type, value }, "*");
  let last = 0, echoes = 0, frameWidth = 0;
  const report = (frameGrew) => {
    if (innerWidth === 0) return;
    const root = document.documentElement;
    const height = Math.ceil(root.scrollHeight > innerHeight ? root.scrollHeight : root.getBoundingClientRect().height);
    if (height === last) return;
    if (frameGrew && height > last && ++echoes > 3) return;
    last = height;
    post("height", height);
  };
  addEventListener("DOMContentLoaded", () => {
    // Always as large as the frame, so the observer can tell a resized frame from changed content.
    const probe = document.createElement("zeno-frame-probe");
    probe.style.cssText = "all:initial;position:fixed;inset:0;visibility:hidden;pointer-events:none";
    document.documentElement.append(probe);
    const observer = new ResizeObserver((entries) => {
      const frame = entries.find((entry) => entry.target === probe);
      const frameGrew = Boolean(frame) && frame.contentRect.width === frameWidth;
      if (frame) frameWidth = frame.contentRect.width;
      report(frameGrew);
    });
    [document.documentElement, document.body, probe].forEach((element) => observer.observe(element));
    report(false);
  });
  addEventListener("load", () => report(false));
  addEventListener("click", (event) => {
    const target = event.target instanceof Element ? event.target : null;
    const link = target && target.closest("a[href]");
    if (link) {
      event.preventDefault();
      const href = link.getAttribute("href");
      if (href.startsWith("#")) {
        const anchor = href.length > 1 && document.getElementById(decodeURIComponent(href.slice(1)));
        if (anchor) anchor.scrollIntoView({ behavior: "smooth" });
      } else if (/^https?:/i.test(href)) post("open", href);
    }
    const choice = target && target.closest("[data-reply]");
    if (choice) post("reply", choice.dataset.reply);
  });
})();`;

/** Turns `vh` lengths in the page's styles into pixels: in a frame that fits its content, `100vh` would grow with it. */
function fixScreenHeight(html: string, screenHeight: number): string {
  return html.replace(/<style\b[^>]*>[\s\S]*?<\/style>|\bstyle\s*=\s*(?:"[^"]*"|'[^']*')/gi, (css) => (
    css.replace(/(?<![\w.#-])(\d*\.?\d+)[sld]?vh\b/gi, (_, share: string) => `${(Number(share) * screenHeight) / 100}px`)
  ));
}

/** `screenHeight` is what `100vh` means for a page shown at its content height; omit it for a frame of fixed size.
 *  The policy, theme and bridge come first, so they apply before anything of the page; a second doctype, `<html>` or
 *  `<head>` in the page's own markup is merged by the HTML parser. */
export function buildHtmlViewDocument(html: string, themeStyle: string, screenHeight?: number): string {
  const page = screenHeight === undefined ? html : fixScreenHeight(html, screenHeight);
  return `<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="${CSP}">`
    + `<meta name="viewport" content="width=device-width,initial-scale=1"><style>${themeStyle}\n${BASE_CSS}</style><script>${BRIDGE}</script>\n${page}`;
}

export type HtmlViewMessage =
  | { type: "height"; height: number }
  | { type: "reply"; text: string }
  | { type: "open"; url: string };

export function parseHtmlViewMessage(data: unknown): HtmlViewMessage | null {
  if (!data || typeof data !== "object") return null;
  const { zenoHtmlView: type, value } = data as { zenoHtmlView?: unknown; value?: unknown };
  if (type === "height") {
    return typeof value === "number" && Number.isFinite(value) ? { type, height: Math.min(MAX_HEIGHT, Math.max(MIN_HEIGHT, Math.ceil(value))) } : null;
  }
  if (typeof value !== "string") return null;
  if (type === "reply") {
    const text = value.trim().slice(0, MAX_REPLY_CHARS);
    return text ? { type, text } : null;
  }
  if (type === "open") return /^https?:\/\//i.test(value) ? { type, url: value } : null;
  return null;
}

/** The page's source for reading: embedded images are shortened. */
export const readableSource = (html: string): string => html.replace(/(data:[\w/+.-]+;base64,)[A-Za-z0-9+/=]{80,}/g, "$1…");
