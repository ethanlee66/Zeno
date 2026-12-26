/** Builds the sandboxed HTML document for `zeno_show_html` on Android, aligned with `web/src/components/html-view/htmlViewDocument.ts`. */

import { obj, str, type Json } from "./model.ts";
import { bareToolName, type Step } from "./trace.ts";

export interface HtmlPage {
  title: string;
  html: string;
  height: number;
}

export function parseHtmlPage(body: Json): HtmlPage | null {
  const p = obj(body.page);
  const html = str(p.html);
  if (!html.trim()) return null;
  const h = typeof p.height === "number" && Number.isFinite(p.height) && p.height > 0 ? p.height : 320;
  return { title: str(p.title), html, height: Math.max(80, Math.min(2000, Math.round(h))) };
}

/** Pictures inside the page are megabytes of letters nobody reads. */
export const readableSource = (html: string): string =>
  html.replace(/(data:[\w/+.-]+;base64,)[A-Za-z0-9+/=]{80,}/g, "$1…");

/** Puts a picked answer into the input: replaces the pick before it, keeps what the owner typed. Same rules as the console. */
export function withReply(typed: string, reply: string, before: string): string {
  if (before && typed === before) return reply;
  const own = before && typed.endsWith(`\n${before}`) ? typed.slice(0, -before.length) : typed;
  return own.trim() ? `${own.trimEnd()}\n${reply}` : reply;
}

export interface HtmlQuery {
  id: string;
  session: string;
  title: string;
  at?: string;
  durationMs?: number;
}

export interface HtmlThemePalette {
  shell: string;
  ink: string;
  pill: string;
  inkMuted: string;
  card: string;
  line: string;
  brand: string;
  onBrand: string;
  live: string;
  danger: string;
}

const CSP = [
  "default-src 'none'",
  "script-src 'unsafe-inline'",
  "style-src 'unsafe-inline'",
  "img-src data: blob:",
  "font-src data:",
  "media-src data: blob:",
  "form-action 'none'",
  "base-uri 'none'",
].join("; ");

const FIXED_VARS = {
  light: {
    warning: "#b45309",
    info: "#2563eb",
    charts: ["#257de0", "#f47230", "#00b894", "#f2a600", "#ee7fac", "#008a17"],
  },
  dark: {
    warning: "#fbbf24",
    info: "#60a5fa",
    charts: ["#338ced", "#e76624", "#00a888", "#d28e05", "#e24d8b", "#0aac23"],
  },
} as const;

const BASE_CSS = `html,body{height:auto!important;min-height:0!important}
html{padding:8px;background:transparent}
body{margin:0;background:transparent;color:var(--foreground);font:14px/1.6 var(--font-sans);overflow-wrap:break-word}
*,*::before,*::after{box-sizing:border-box}
[data-reply]{cursor:pointer}`;

const BRIDGE = `(() => {
  const post = (type, value) => {
    try { window.ZenoBridge && window.ZenoBridge.post(type, String(value ?? "")); } catch {}
  };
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
    const probe = document.createElement("zeno-frame-probe");
    probe.style.cssText = "all:initial;position:fixed;inset:0;visibility:hidden;pointer-events:none";
    document.documentElement.append(probe);
    const observer = new ResizeObserver((entries) => {
      const frame = entries.find((entry) => entry.target === probe);
      const frameGrew = Boolean(frame) && frame.contentRect.width === frameWidth;
      if (frame) frameWidth = frame.contentRect.width;
      report(frameGrew);
    });
    [document.documentElement, document.body, probe].forEach((el) => observer.observe(el));
    report(false);
  });
  addEventListener("load", () => report(false));
  addEventListener("click", (event) => {
    const target = event.target instanceof Element ? event.target : null;
    const link = target && target.closest("a[href]");
    if (link) {
      event.preventDefault();
      const href = link.getAttribute("href") || "";
      if (href.startsWith("#")) {
        const anchor = href.length > 1 && document.getElementById(decodeURIComponent(href.slice(1)));
        if (anchor) anchor.scrollIntoView({ behavior: "smooth" });
      } else if (/^https?:/i.test(href)) {
        post("open", href);
      }
    }
    const choice = target && target.closest("[data-reply]");
    if (choice && choice.dataset.reply) post("reply", choice.dataset.reply);
  });
})();`;

function fixScreenHeight(html: string, screenHeight: number): string {
  return html.replace(/<style\b[^>]*>[\s\S]*?<\/style>|\bstyle\s*=\s*(?:"[^"]*"|'[^']*')/gi, (css) =>
    css.replace(
      /(?<![\w.#-])(\d*\.?\d+)[sld]?vh\b/gi,
      (_, share: string) => `${(Number(share) * screenHeight) / 100}px`,
    ),
  );
}

export function mobileThemeCss(scheme: "light" | "dark", palette: HtmlThemePalette): string {
  const fixed = FIXED_VARS[scheme];
  const vars = [
    `--background:${palette.shell}`,
    `--foreground:${palette.ink}`,
    `--muted:${palette.pill}`,
    `--muted-foreground:${palette.inkMuted}`,
    `--card:${palette.card}`,
    `--card-foreground:${palette.ink}`,
    `--border:${palette.line}`,
    `--primary:${palette.brand}`,
    `--primary-foreground:${palette.onBrand}`,
    `--success:${palette.live}`,
    `--destructive:${palette.danger}`,
    `--warning:${fixed.warning}`,
    `--info:${fixed.info}`,
    ...fixed.charts.map((color, i) => `--chart-${i + 1}:${color}`),
    "--radius:12px",
    "--font-sans:system-ui,-apple-system,Roboto,sans-serif",
    "--font-mono:ui-monospace,monospace",
  ];
  return `:root{color-scheme:${scheme};${vars.join(";")}}`;
}

export function buildMobileHtmlDocument(
  html: string,
  scheme: "light" | "dark",
  palette: HtmlThemePalette,
  screenHeight?: number,
): string {
  const page = screenHeight === undefined ? html : fixScreenHeight(html, screenHeight);
  const themeStyle = mobileThemeCss(scheme, palette);
  return (
    `<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="${CSP}">` +
    `<meta name="viewport" content="width=device-width,initial-scale=1"><style>${themeStyle}\n${BASE_CSS}</style><script>${BRIDGE}</script>\n${page}`
  );
}

/** Extracts successful `zeno_show_html` queries from a turn's steps, in order. */
export function htmlQueriesOf(steps: readonly Step[], session: string): HtmlQuery[] {
  if (!session) return [];
  const out: HtmlQuery[] = [];
  for (const s of steps) {
    if (s.kind === "thinking" || s.state !== "ok") continue;
    if (/^\{"ok":\s*false/.test(s.output ?? "")) continue;
    if (bareToolName(s.tool) !== "show_html") continue;
    const titleArg = str(s.args?.title).trim();
    if (!titleArg) continue;
    out.push({
      id: s.id,
      session,
      title: titleArg,
      ...(s.at ? { at: s.at } : {}),
      ...(s.durationMs !== undefined ? { durationMs: s.durationMs } : {}),
    });
  }
  return out;
}
