import fs from "node:fs";
import { Menu, Tray, nativeImage, type MenuItemConstructorOptions } from "electron";
import type { Attention, DesktopAction, WaitingItem } from "./attention";
import { t, type Locale } from "./i18n";
import type { LogoFiles } from "./logo";
import { resolveAssetPath } from "./paths";

/** Rows of a group; the rest is one click away in the console. */
const MAX_ROWS = 5;
/** Title width in half-width characters, so that Chinese and English rows end up about as wide. */
const TITLE_WIDTH = 44;

export interface TrayState {
  /** null: the service does not answer (starting, restarting or failed). */
  attention: Attention | null;
  shortcut: string;
  updateVersion: string | null;
}

export interface TrayMenuHandlers {
  onOpen: (action?: DesktopAction) => void;
  onSyncAndTriage: () => void;
  onOpenLogs: () => void;
  onChangeDataRoot: () => void;
  onCheckUpdates: () => void;
  onQuit: () => void;
}

export interface TrayController {
  update: (patch: Partial<TrayState>) => void;
  /** Shows the picture of the chosen logo, or the app's own icon when there is none any more. */
  reloadIcon: () => void;
  destroy: () => void;
}

export interface CreateTrayOptions extends TrayMenuHandlers {
  /** macOS: the icon was clicked while the service answers; `icon` is where it is on the screen. */
  onPanel: (icon: Electron.Rectangle) => void;
  /** macOS: the menu is about to open. */
  onMenu: () => void;
  isPackaged: boolean; resourcesPath: string; mainDir: string;
  /** The chosen logo's pictures, if one is chosen. */
  logo: () => LogoFiles | null;
  initialState: TrayState;
  /** Re-read on every menu rebuild, so a locale change applies on the next status update / refresh. */
  getLocale?: () => Locale;
}

function chosenIcon(files: LogoFiles): Electron.NativeImage {
  // The menu bar picture is 36 pixels for 18 points; Windows shows the logo in colour.
  if (process.platform !== "darwin") return nativeImage.createFromPath(files.app).resize({ width: 32, height: 32, quality: "best" });
  const img = nativeImage.createFromBuffer(fs.readFileSync(files.tray), { scaleFactor: 2 });
  img.setTemplateImage(true);
  return img;
}

function loadTrayIcon({ isPackaged, resourcesPath, mainDir, logo }: CreateTrayOptions): Electron.NativeImage {
  const files = logo();
  if (files) {
    const chosen = chosenIcon(files);
    if (!chosen.isEmpty()) return chosen;
  }
  if (process.platform === "darwin") {
    const tmplPath = resolveAssetPath("trayTemplate.png", isPackaged, resourcesPath, mainDir);
    if (fs.existsSync(tmplPath)) {
      const img = nativeImage.createFromPath(tmplPath);
      img.setTemplateImage(true);
      return img;
    }
  }
  const fallback = resolveAssetPath("tray.png", isPackaged, resourcesPath, mainDir);
  return fs.existsSync(fallback) ? nativeImage.createFromPath(fallback) : nativeImage.createEmpty();
}

function clip(title: string): string {
  let width = 0, out = "";
  for (const ch of title) {
    width += /[\u1100-\uffff]/.test(ch) ? 2 : 1;
    if (width > TITLE_WIDTH) return `${out.trimEnd()}…`;
    out += ch;
  }
  return out;
}

function ago(locale: Locale, at: number, now: number): string {
  const min = Math.floor((now - at) / 60_000);
  if (min < 1) return t(locale, "tray.just_now");
  if (min < 60) return t(locale, "tray.minutes_ago", { n: min });
  return min < 1440 ? t(locale, "tray.hours_ago", { n: Math.floor(min / 60) }) : t(locale, "tray.days_ago", { n: Math.floor(min / 1440) });
}

/** Text next to the menu bar icon: how much waits for the owner, and "!" when something needs repair. */
export const trayBadge = (attention: Attention | null): string =>
  [attention?.waiting.length || "", attention?.alerts.length ? "!" : ""].filter(Boolean).join(" ");

export function trayTooltip(locale: Locale, attention: Attention | null): string {
  const parts = [
    attention?.waiting.length ? t(locale, "tray.tip_waiting", { n: attention.waiting.length }) : "",
    attention?.alerts.length ? t(locale, "tray.tip_alerts", { n: attention.alerts.length }) : "",
  ].filter(Boolean);
  return parts.length ? `Zeno · ${parts.join(" · ")}` : "Zeno";
}

/** Pure tray menu template (no Electron calls) so it can be tested per locale. */
export function buildTrayTemplate(locale: Locale, state: TrayState, h: TrayMenuHandlers, now = Date.now()): MenuItemConstructorOptions[] {
  const { attention } = state;
  const sep: MenuItemConstructorOptions = { type: "separator" };
  // A single "&" would be taken for a keyboard mnemonic and dropped.
  const row = (title: string, note: string, action: DesktopAction | null, prefix = ""): MenuItemConstructorOptions => ({
    label: `${prefix}${clip(title)}${note ? `  ·  ${note}` : ""}`.replaceAll("&", "&&"), click: () => h.onOpen(action ?? undefined),
  });
  const group = <T>(key: string, items: T[], toRow: (item: T) => MenuItemConstructorOptions): MenuItemConstructorOptions[] => !items.length ? [] : [
    { label: t(locale, key), enabled: false },
    ...items.slice(0, MAX_ROWS).map(toRow),
    ...(items.length > MAX_ROWS ? [{ label: t(locale, "tray.more_rows", { n: items.length - MAX_ROWS }), click: () => h.onOpen("open-queue") }] : []),
  ];
  const waitingRow = (w: WaitingItem) => {
    const note = w.at === null ? "" : ago(locale, w.at, now);
    const prefix = w.kind === "finished" ? "" : t(locale, `tray.kind_${w.kind}`);
    return row(w.title, note, w.action, prefix);
  };
  const groups = attention ? [
    group("tray.group_alerts", attention.alerts, (a) => row(a.title, "", a.action)),
    group("tray.group_waiting", attention.waiting, waitingRow),
    group("tray.group_running", attention.running, (r) => row(r.title, "", r.action)),
    group("tray.group_due", attention.due, (d) => row(d.title, d.overdue ? t(locale, "tray.overdue") : d.time ?? "", d.action)),
  ].filter((g) => g.length) : [];
  const idle = attention ? "tray.nothing" : "tray.not_ready";
  return [
    ...(groups.length ? groups.flatMap((g) => [...g, sep]) : [{ label: t(locale, idle), enabled: false }, sep]),
    ...(state.updateVersion ? [{ label: t(locale, "tray.update_available", { version: state.updateVersion }), click: h.onCheckUpdates }, sep] : []),
    { label: t(locale, "tray.open"), accelerator: state.shortcut, click: () => h.onOpen() },
    { label: t(locale, "tray.quick_add"), click: () => h.onOpen("quick-add") },
    sep,
    {
      label: t(locale, "tray.more"),
      submenu: [
        { label: t(locale, "tray.sync_triage"), click: h.onSyncAndTriage },
        { label: t(locale, "tray.open_logs"), click: h.onOpenLogs },
        { label: t(locale, "tray.data_folder"), click: h.onChangeDataRoot },
        ...(state.updateVersion ? [] : [{ label: t(locale, "tray.check_updates"), click: h.onCheckUpdates }]),
      ],
    },
    { label: t(locale, "tray.quit"), click: h.onQuit },
  ];
}

/** Everything in a menu that can be seen, to tell whether a new one is needed. */
const visible = (items: MenuItemConstructorOptions[]): unknown[] =>
  items.map((i) => [i.type, i.label, i.accelerator, Array.isArray(i.submenu) ? visible(i.submenu) : null]);

/** macOS: a click opens the panel, unless it stands for a right click or the panel would have nothing to show. */
export const opensPanel = (ctrlKey: boolean | undefined, state: Pick<TrayState, "attention">): boolean => !ctrlKey && state.attention !== null;

/** What a new menu is needed for. Actions count too: two rows can carry the same words. */
export const menuKey = (template: MenuItemConstructorOptions[], a: Attention | null): string =>
  JSON.stringify([visible(template), a && [a.alerts, a.waiting, a.running, a.due].map((rows) => rows.map((r) => r.action))]);

export function createZenoTray(opts: CreateTrayOptions): TrayController {
  const isMac = process.platform === "darwin";
  const tray = new Tray(loadTrayIcon(opts));
  let state = opts.initialState;
  let shown = "";
  let open = false;
  let menu: Menu | null = null;
  const rebuild = () => {
    // Replacing the menu under the pointer would close it.
    if (open) return;
    const locale = opts.getLocale?.() ?? "zh-CN";
    if (isMac) tray.setTitle(trayBadge(state.attention), { fontType: "monospacedDigit" });
    tray.setToolTip(trayTooltip(locale, state.attention));
    const template = buildTrayTemplate(locale, state, opts);
    const key = menuKey(template, state.attention);
    if (key === shown) return;
    shown = key;
    menu = Menu.buildFromTemplate(template);
    menu.on("menu-will-show", () => { open = true; });
    // A click is reported after the menu closed and still needs the old menu.
    menu.on("menu-will-close", () => setTimeout(() => { open = false; if (!tray.isDestroyed()) rebuild(); }, 500));
    // On macOS a context menu would take the left click as well.
    if (!isMac) tray.setContextMenu(menu);
  };
  const popUp = () => {
    if (tray.isDestroyed() || !menu) return;
    opts.onMenu();
    tray.popUpContextMenu(menu);
  };
  if (isMac) {
    tray.setIgnoreDoubleClickEvents(true);
    tray.on("right-click", popUp);
    tray.on("click", (event) => {
      if (tray.isDestroyed()) return;
      if (opensPanel(event.ctrlKey, state)) opts.onPanel(tray.getBounds());
      else popUp();
    });
  } else tray.on("click", () => opts.onOpen());

  rebuild();
  return {
    update: (patch) => { state = { ...state, ...patch }; if (!tray.isDestroyed()) rebuild(); },
    reloadIcon: () => { if (!tray.isDestroyed()) tray.setImage(loadTrayIcon(opts)); },
    destroy: () => tray.destroy(),
  };
}
