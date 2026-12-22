import { Menu, type MenuItemConstructorOptions } from "electron";
import { t, type Locale } from "./i18n";

/** Loading-page badge: `web/public/favicon.svg` (the app logo), inlined at 44 px. */
const LOGO_SVG =
  '<svg width="44" height="44" viewBox="0 0 100 100" fill="none" xmlns="http://www.w3.org/2000/svg"><defs><clipPath id="sq"><path d="M50 0 C76 0,86 0,93 7 C100 14,100 24,100 50 C100 76,100 86,93 93 C86 100,76 100,50 100 C24 100,14 100,7 93 C0 86,0 76,0 50 C0 24,0 14,7 7 C14 0,24 0,50 0 Z"/></clipPath><linearGradient id="bg" x1="20" y1="0" x2="80" y2="100" gradientUnits="userSpaceOnUse"><stop offset="0%" stop-color="#F95C37"/><stop offset="52%" stop-color="#EF4023"/><stop offset="100%" stop-color="#D52B12"/></linearGradient><radialGradient id="glow" cx="36" cy="66" r="46" gradientUnits="userSpaceOnUse"><stop offset="0%" stop-color="#FFD9CB" stop-opacity="0.55"/><stop offset="58%" stop-color="#FF8C69" stop-opacity="0.16"/><stop offset="100%" stop-color="#D52B12" stop-opacity="0"/></radialGradient><linearGradient id="crescent" x1="16" y1="26" x2="72" y2="84" gradientUnits="userSpaceOnUse"><stop offset="0%" stop-color="#FFE6DC"/><stop offset="52%" stop-color="#FFFFFF"/><stop offset="100%" stop-color="#FFD5C5"/></linearGradient><mask id="crescent-cut"><rect width="100" height="100" fill="white"/><circle cx="56.5" cy="43.5" r="39.5" fill="black"/></mask><radialGradient id="orb" cx="48" cy="36" r="38" gradientUnits="userSpaceOnUse"><stop offset="0%" stop-color="#FFFFFF"/><stop offset="62%" stop-color="#FFFDFA"/><stop offset="88%" stop-color="#F3ECE9"/><stop offset="100%" stop-color="#F7DFD5"/></radialGradient></defs><g clip-path="url(#sq)"><rect width="100" height="100" fill="url(#bg)"/><rect width="100" height="100" fill="url(#glow)"/><circle cx="50" cy="50" r="37.5" fill="url(#crescent)" mask="url(#crescent-cut)"/><circle cx="54.5" cy="45.5" r="27" fill="url(#orb)"/><rect x="50.4" y="34.2" width="7.8" height="18" rx="3.9" fill="#161519" transform="rotate(-31 54.3 43.2)"/><rect x="66.5" y="27.8" width="6.2" height="15.8" rx="3.1" fill="#272226" transform="rotate(-31 69.6 35.7)"/><path d="M50 0.75 C75.7 0.75,85.6 0.75,92.47 7.53 C99.25 14.4,99.25 24.3,99.25 50 C99.25 75.7,99.25 85.6,92.47 92.47 C85.6 99.25,75.7 99.25,50 99.25 C24.3 99.25,14.4 99.25,7.53 92.47 C0.75 85.6,0.75 75.7,0.75 50 C0.75 24.3,0.75 14.4,7.53 7.53 C14.4 0.75,24.3 0.75,50 0.75 Z" stroke="white" stroke-opacity="0.24" stroke-width="1.2"/></g></svg>';

const escapeHtml = (text: string) =>
  text.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]!);

export function buildLoadingDataUrl(locale: Locale, title: string, subtitle: string, isDark = false): string {
  const bg = isDark ? "#0f1014" : "#f2f2f5";
  const fg = isDark ? "#f2f3f7" : "#17171a";
  const muted = isDark ? "#989db0" : "#71717a";
  return `data:text/html;charset=utf-8,${encodeURIComponent(
    `<!doctype html><html lang="${locale}"><head><meta charset="utf-8"><style>body{margin:0;height:100vh;display:flex;align-items:center;justify-content:center;background:${bg};color:${fg};font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif;-webkit-app-region:drag;user-select:none;}.box{text-align:center;max-width:380px;padding:24px;}.badge{width:44px;height:44px;margin:0 auto 14px;display:flex;align-items:center;justify-content:center;}h1{font-size:16px;margin:0 0 6px;font-weight:600;}p{font-size:13px;color:${muted};margin:0;line-height:1.5;}</style></head><body><div class="box"><div class="badge">${LOGO_SVG}</div><h1>${escapeHtml(title)}</h1><p>${escapeHtml(subtitle)}</p></div></body></html>`,
  )}`;
}

export function installApplicationMenu(opts: {
  appName: string;
  locale: Locale;
  updateVersion: string | null;
  onOpenSettings: () => void;
  onCheckUpdates: () => void;
}): void {
  const L = (key: string, args?: Record<string, string | number>) => t(opts.locale, key, args);
  const sep: MenuItemConstructorOptions = { type: "separator" };
  const updateItem: MenuItemConstructorOptions = {
    label: opts.updateVersion
      ? L("menu.update_available", { version: opts.updateVersion })
      : L("menu.check_updates"),
    click: opts.onCheckUpdates,
  };
  const macMenu: MenuItemConstructorOptions[] = process.platform === "darwin"
    ? [{
        label: opts.appName,
        submenu: [
          { role: "about", label: L("menu.about") },
          updateItem,
          sep,
          { label: L("menu.preferences"), accelerator: "CommandOrControl+,", click: opts.onOpenSettings },
          sep,
          { role: "services" }, sep,
          { role: "hide", label: L("menu.hide") }, { role: "hideOthers" }, { role: "unhide" }, sep,
          { role: "quit", label: L("menu.quit") },
        ],
      }]
    : [];
  Menu.setApplicationMenu(Menu.buildFromTemplate([
    ...macMenu,
    { label: L("menu.edit"), submenu: [{ role: "undo", label: L("menu.undo") }, { role: "redo", label: L("menu.redo") }, sep, { role: "cut", label: L("menu.cut") }, { role: "copy", label: L("menu.copy") }, { role: "paste", label: L("menu.paste") }, { role: "selectAll", label: L("menu.select_all") }] },
    { label: L("menu.view"), submenu: [{ role: "reload", label: L("menu.reload") }, { role: "forceReload", label: L("menu.force_reload") }, { role: "toggleDevTools", label: L("menu.devtools") }, sep, { role: "resetZoom", label: L("menu.reset_zoom") }, { role: "zoomIn", label: L("menu.zoom_in") }, { role: "zoomOut", label: L("menu.zoom_out") }, sep, { role: "togglefullscreen", label: L("menu.fullscreen") }] },
    { label: L("menu.window"), submenu: [{ role: "minimize", label: L("menu.minimize") }, { role: "zoom", label: L("menu.zoom") }, { role: "close", label: L("menu.close") }] },
  ]));
}
