import { execFile } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import {
  BrowserWindow, Menu, Notification, app, dialog, globalShortcut, ipcMain,
  nativeImage, powerMonitor, screen, shell, type MenuItemConstructorOptions,
} from "electron";
import { startBridge, type SupervisorBridge } from "./bridge";
import { requestCalendarAccess } from "./calendar";
import { loadDesktopConfig, saveDesktopConfig, type DesktopConfig, type WindowBounds } from "./config";
import {
  adoptExistingDefaultRoot, buildChildPath, checkDataRootChoice, defaultDataRoot, expandTilde, hasDataRootConfig, isValidWorkspaceDir, resolveAssetPath,
  resolveBackendDir, resolveDataRoot, resolveWorkspace, type WorkspaceLocation,
} from "./paths";
import { ZenoSupervisor } from "./supervisor";
import { updateGlobalShortcut } from "./shortcut";
import { createZenoTray, type TrayController } from "./tray";
import { currentLocale, t, type Locale } from "./i18n";
import type { DesktopAction, DesktopSettingsPatch, WindowControlAction } from "../preload/index";
import { envCompat } from "./legacy";

/** `zenoAppName` in the packaged package.json (set via `-c.extraMetadata.zenoAppName=...`) gives a side-by-side
 *  build (e.g. "Zeno Trial") its own userData, desktop-config.json and single-instance lock. */
function sideBySideName(): string | undefined {
  try {
    const v = JSON.parse(fs.readFileSync(path.join(app.getAppPath(), "package.json"), "utf-8")).zenoAppName;
    return typeof v === "string" && v.trim() ? v.trim() : undefined;
  } catch { return undefined; }
}

app.setName(sideBySideName() ?? "Zeno");
if (process.platform === "win32") app.setAppUserModelId("com.jarvis.desktop");
const gotSingleInstanceLock = app.requestSingleInstanceLock();
if (!gotSingleInstanceLock) app.quit();

let mainWindow: BrowserWindow | null = null;
let tray: TrayController | null = null;
let supervisor: ZenoSupervisor | null = null;
let bridge: SupervisorBridge | null = null;
let workspace: WorkspaceLocation | null = null;
let backendDir = "";
let stopLocaleWatch: (() => void) | null = null;
let dataRootDialogOpen = false;
let desktopConfig: DesktopConfig;
let configFilePath = "";
let hideReleaseTimer: NodeJS.Timeout | null = null;
let boundsSaveTimer: NodeJS.Timeout | null = null;
let pendingAction: DesktopAction | null = null;
let isQuitting = false;
let cleanupStarted = false;

/** Loading-page badge: `web/public/favicon.svg` (the app logo), inlined at 44 px. */
const LOGO_SVG =
  '<svg width="44" height="44" viewBox="0 0 100 100" fill="none" xmlns="http://www.w3.org/2000/svg"><defs><clipPath id="sq"><path d="M50 0 C76 0,86 0,93 7 C100 14,100 24,100 50 C100 76,100 86,93 93 C86 100,76 100,50 100 C24 100,14 100,7 93 C0 86,0 76,0 50 C0 24,0 14,7 7 C14 0,24 0,50 0 Z"/></clipPath><linearGradient id="bg" x1="20" y1="0" x2="80" y2="100" gradientUnits="userSpaceOnUse"><stop offset="0%" stop-color="#F95C37"/><stop offset="52%" stop-color="#EF4023"/><stop offset="100%" stop-color="#D52B12"/></linearGradient><radialGradient id="glow" cx="36" cy="66" r="46" gradientUnits="userSpaceOnUse"><stop offset="0%" stop-color="#FFD9CB" stop-opacity="0.55"/><stop offset="58%" stop-color="#FF8C69" stop-opacity="0.16"/><stop offset="100%" stop-color="#D52B12" stop-opacity="0"/></radialGradient><linearGradient id="crescent" x1="16" y1="26" x2="72" y2="84" gradientUnits="userSpaceOnUse"><stop offset="0%" stop-color="#FFE6DC"/><stop offset="52%" stop-color="#FFFFFF"/><stop offset="100%" stop-color="#FFD5C5"/></linearGradient><mask id="crescent-cut"><rect width="100" height="100" fill="white"/><circle cx="56.5" cy="43.5" r="39.5" fill="black"/></mask><radialGradient id="orb" cx="48" cy="36" r="38" gradientUnits="userSpaceOnUse"><stop offset="0%" stop-color="#FFFFFF"/><stop offset="62%" stop-color="#FFFDFA"/><stop offset="88%" stop-color="#F3ECE9"/><stop offset="100%" stop-color="#F7DFD5"/></radialGradient></defs><g clip-path="url(#sq)"><rect width="100" height="100" fill="url(#bg)"/><rect width="100" height="100" fill="url(#glow)"/><circle cx="50" cy="50" r="37.5" fill="url(#crescent)" mask="url(#crescent-cut)"/><circle cx="54.5" cy="45.5" r="27" fill="url(#orb)"/><rect x="50.4" y="34.2" width="7.8" height="18" rx="3.9" fill="#161519" transform="rotate(-31 54.3 43.2)"/><rect x="66.5" y="27.8" width="6.2" height="15.8" rx="3.1" fill="#272226" transform="rotate(-31 69.6 35.7)"/><path d="M50 0.75 C75.7 0.75,85.6 0.75,92.47 7.53 C99.25 14.4,99.25 24.3,99.25 50 C99.25 75.7,99.25 85.6,92.47 92.47 C85.6 99.25,75.7 99.25,50 99.25 C24.3 99.25,14.4 99.25,7.53 92.47 C0.75 85.6,0.75 75.7,0.75 50 C0.75 24.3,0.75 14.4,7.53 7.53 C14.4 0.75,24.3 0.75,50 0.75 Z" stroke="white" stroke-opacity="0.24" stroke-width="1.2"/></g></svg>';

/** Effective UI locale: config/runtime.json `locale` → Chinese owner data → system locale → en (see i18n.ts). */
const uiLocale = (): Locale => currentLocale(workspace?.zenoRoot, app.getLocale());
const tr = (key: string, args?: Record<string, string | number>) => t(uiLocale(), key, args);

const escapeHtml = (text: string) => text.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]!);
const buildLoadingDataUrl = (title: string, subtitle: string) =>
  `data:text/html;charset=utf-8,${encodeURIComponent(
    `<!doctype html><html lang="${uiLocale()}"><head><meta charset="utf-8"><style>body{margin:0;height:100vh;display:flex;align-items:center;justify-content:center;background:#f2f2f5;color:#17171a;font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif;-webkit-app-region:drag;user-select:none;}.box{text-align:center;max-width:380px;padding:24px;}.badge{width:44px;height:44px;margin:0 auto 14px;display:flex;align-items:center;justify-content:center;}h1{font-size:16px;margin:0 0 6px;font-weight:600;}p{font-size:13px;color:#71717a;margin:0;line-height:1.5;}</style></head><body><div class="box"><div class="badge">${LOGO_SVG}</div><h1>${escapeHtml(title)}</h1><p>${escapeHtml(subtitle)}</p></div></body></html>`,
  )}`;

const syncLoginItem = (enabled: boolean) => {
  if (!app.isPackaged) return;
  try {
    app.setLoginItemSettings(process.platform === "win32" ? { openAtLogin: enabled, args: ["--hidden"] } : { openAtLogin: enabled });
  } catch { /* unsupported on some Linux desktops */ }
};

const persistConfig = () => {
  if (!configFilePath) return;
  try { saveDesktopConfig(configFilePath, desktopConfig); } catch { /* ignore */ }
};

const refreshTray = () =>
  tray?.update(supervisor?.getSnapshot() ?? { webRunning: false, webPid: null, webLastExit: null, daemons: [] }, desktopConfig);

const getDesktopInfo = () => ({
  version: app.getVersion(),
  platform: process.platform,
  isPackaged: app.isPackaged,
  isFullScreen: Boolean(mainWindow && !mainWindow.isDestroyed() && mainWindow.isFullScreen()),
  shortcut: desktopConfig.shortcut,
  launchAtLogin: desktopConfig.launchAtLogin,
  closeToTray: desktopConfig.closeToTray,
  releaseWindowOnHide: desktopConfig.releaseWindowOnHide,
  codeDir: workspace?.codeDir || "",
  zenoRoot: workspace?.zenoRoot || "",
  port: desktopConfig.port,
});

function updateDesktopSettings(patch: DesktopSettingsPatch) {
  if (typeof patch.shortcut === "string") {
    desktopConfig.shortcut = updateGlobalShortcut(globalShortcut, desktopConfig.shortcut, patch.shortcut, toggleMainWindow);
  }
  if (typeof patch.launchAtLogin === "boolean") {
    desktopConfig.launchAtLogin = patch.launchAtLogin;
    syncLoginItem(patch.launchAtLogin);
  }
  if (typeof patch.closeToTray === "boolean") desktopConfig.closeToTray = patch.closeToTray;
  if (typeof patch.releaseWindowOnHide === "boolean") {
    desktopConfig.releaseWindowOnHide = patch.releaseWindowOnHide;
    if (!patch.releaseWindowOnHide) cancelHideReleaseTimer();
  }
  persistConfig();
  refreshTray();
  return getDesktopInfo();
}

function showNativeNotification(title: string, body: string, subtitle = ""): void {
  if (!Notification.isSupported()) return;
  const iconPath = resolveAssetPath("tray.png", app.isPackaged, process.resourcesPath, __dirname);
  const note = new Notification({
    title: title || "Zeno",
    subtitle: subtitle || undefined,
    body,
    icon: fs.existsSync(iconPath) ? nativeImage.createFromPath(iconPath) : undefined,
  });
  note.on("click", () => showMainWindow());
  note.show();
}

function isAllowedInternalUrl(rawUrl: string): boolean {
  try {
    const u = new URL(rawUrl);
    if (u.protocol === "data:" || u.protocol === "about:") return true;
    const devUrl = envCompat(process.env, "DEV_URL");
    if (devUrl && u.origin === new URL(devUrl).origin) return true;
    return u.protocol === "http:" && (u.hostname === "127.0.0.1" || u.hostname === "localhost") && u.port === String(desktopConfig.port);
  } catch {
    return false;
  }
}

function sanitizeBounds(saved?: WindowBounds): WindowBounds {
  const base: WindowBounds = { width: saved?.width ?? 1280, height: saved?.height ?? 840, x: saved?.x, y: saved?.y, isMaximized: saved?.isMaximized };
  if (typeof base.x === "number" && typeof base.y === "number") {
    const visible = screen.getAllDisplays().some(({ workArea: b }) =>
      base.x! < b.x + b.width - 80 && base.x! + base.width > b.x + 80 &&
      base.y! < b.y + b.height - 80 && base.y! + base.height > b.y + 80,
    );
    if (!visible) { delete base.x; delete base.y; }
  }
  return base;
}

function scheduleBoundsSave(): void {
  if (!mainWindow || mainWindow.isDestroyed()) return;
  if (boundsSaveTimer) clearTimeout(boundsSaveTimer);
  boundsSaveTimer = setTimeout(() => {
    boundsSaveTimer = null;
    if (!mainWindow || mainWindow.isDestroyed()) return;
    const isMaximized = mainWindow.isMaximized();
    const b = isMaximized ? desktopConfig.windowBounds : mainWindow.getBounds();
    desktopConfig.windowBounds = {
      width: b?.width ?? 1280,
      height: b?.height ?? 840,
      ...(typeof b?.x === "number" ? { x: b.x } : {}),
      ...(typeof b?.y === "number" ? { y: b.y } : {}),
      isMaximized,
    };
    persistConfig();
  }, 400);
}

function cancelHideReleaseTimer(): void {
  if (hideReleaseTimer) { clearTimeout(hideReleaseTimer); hideReleaseTimer = null; }
}

function hideMainWindow(): void {
  if (!mainWindow || mainWindow.isDestroyed()) return;
  mainWindow.hide();
  if (process.platform === "darwin") app.dock?.hide();
  cancelHideReleaseTimer();
  if (!desktopConfig.releaseWindowOnHide) return;
  hideReleaseTimer = setTimeout(() => {
    hideReleaseTimer = null;
    if (mainWindow && !mainWindow.isDestroyed() && !mainWindow.isVisible()) {
      mainWindow.destroy();
      mainWindow = null;
    }
  }, desktopConfig.hideReleaseDelayMs);
}

function createMainWindow(startHidden = false): BrowserWindow {
  const bounds = sanitizeBounds(desktopConfig.windowBounds);
  const iconPath = resolveAssetPath("icon.png", app.isPackaged, process.resourcesPath, __dirname);
  const titlebarOpts: Electron.BrowserWindowConstructorOptions =
    process.platform === "darwin"
      ? { titleBarStyle: "hiddenInset", trafficLightPosition: { x: 15, y: 15 } }
      : process.platform === "win32"
        ? { titleBarStyle: "hidden", titleBarOverlay: { color: "#ffffff", symbolColor: "#52525b", height: 44 } }
        : { frame: false };

  const win = new BrowserWindow({
    title: "Zeno",
    width: bounds.width,
    height: bounds.height,
    ...(typeof bounds.x === "number" && typeof bounds.y === "number" ? { x: bounds.x, y: bounds.y } : {}),
    minWidth: 920,
    minHeight: 620,
    ...titlebarOpts,
    backgroundColor: "#f2f2f5",
    autoHideMenuBar: process.platform !== "darwin",
    show: false,
    ...(process.platform !== "darwin" && fs.existsSync(iconPath) ? { icon: iconPath } : {}),
    webPreferences: { preload: path.join(__dirname, "../preload/index.js"), contextIsolation: true, nodeIntegration: false, sandbox: false },
  });

  if (bounds.isMaximized) win.maximize();
  win.webContents.setWindowOpenHandler(({ url }) =>
    isAllowedInternalUrl(url) ? { action: "allow" } : (void shell.openExternal(url), { action: "deny" }),
  );
  win.webContents.on("will-navigate", (event, url) => {
    if (!isAllowedInternalUrl(url)) { event.preventDefault(); void shell.openExternal(url); }
  });
  win.webContents.on("did-finish-load", () => {
    if (pendingAction && isAllowedInternalUrl(win.webContents.getURL())) {
      const act = pendingAction;
      pendingAction = null;
      win.webContents.send("zeno:action", act);
    }
  });

  win.on("resize", scheduleBoundsSave);
  win.on("move", scheduleBoundsSave);
  win.on("enter-full-screen", () => { if (!win.isDestroyed()) win.webContents.send("zeno:fullscreen", true); });
  win.on("leave-full-screen", () => { if (!win.isDestroyed()) win.webContents.send("zeno:fullscreen", false); });
  win.on("close", (event) => {
    scheduleBoundsSave();
    if (!isQuitting && desktopConfig.closeToTray) { event.preventDefault(); hideMainWindow(); }
  });
  win.on("closed", () => { if (mainWindow === win) mainWindow = null; });
  if (!startHidden) win.once("ready-to-show", () => { if (!win.isDestroyed()) win.show(); });

  loadConsole(win);
  mainWindow = win;
  return win;
}

/** Shows the loading page until the (re)started web service answers, then the console. */
function loadConsole(win: BrowserWindow): void {
  const devUrl = envCompat(process.env, "DEV_URL");
  if (devUrl) {
    void win.loadURL(devUrl);
    return;
  }
  void win.loadURL(buildLoadingDataUrl(tr("loading.title"), tr("loading.subtitle", { port: desktopConfig.port })));
  void supervisor?.waitForWebReady(15_000).then((ready) => {
    if (win.isDestroyed()) return;
    void win.loadURL(
      ready
        ? `http://127.0.0.1:${desktopConfig.port}`
        : buildLoadingDataUrl(tr("loading.timeout_title"), tr("loading.timeout_body")),
    );
  });
}

function showMainWindow(action?: DesktopAction): BrowserWindow {
  cancelHideReleaseTimer();
  if (process.platform === "darwin") void app.dock?.show();
  if (!mainWindow || mainWindow.isDestroyed()) {
    const win = createMainWindow(false);
    if (action) pendingAction = action;
    return win;
  }
  if (mainWindow.isMinimized()) mainWindow.restore();
  mainWindow.show();
  mainWindow.focus();
  if (action) {
    if (!mainWindow.webContents.isLoadingMainFrame()) mainWindow.webContents.send("zeno:action", action);
    else pendingAction = action;
  }
  return mainWindow;
}

function toggleMainWindow(): void {
  if (mainWindow && !mainWindow.isDestroyed() && mainWindow.isVisible() && mainWindow.isFocused()) hideMainWindow();
  else showMainWindow();
}

let appMenuLocale: Locale | null = null;

function setupApplicationMenu(): void {
  const locale = uiLocale();
  appMenuLocale = locale;
  const L = (key: string) => t(locale, key);
  const sep: MenuItemConstructorOptions = { type: "separator" };
  const macMenu: MenuItemConstructorOptions[] = process.platform === "darwin"
    ? [{
        label: app.name,
        submenu: [
          { role: "about", label: L("menu.about") }, sep,
          { label: L("menu.preferences"), accelerator: "CommandOrControl+,", click: () => showMainWindow("open-settings") }, sep,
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

function resolveLocalFilePath(raw: string): { ok: true; path: string } | { ok: false; error: string } {
  let text = String(raw ?? "").trim();
  if (text.startsWith("<") && text.endsWith(">") && text.length >= 2) text = text.slice(1, -1);
  if (!text) return { ok: false, error: tr("file.empty") };
  if (/[\0\r\n]/.test(text)) return { ok: false, error: tr("file.invalid_chars") };
  let decoded = text;
  if (/^file:\/\//i.test(text)) {
    let rest = text.slice(7);
    if (/^localhost\//i.test(rest)) rest = rest.slice(9);
    try { decoded = decodeURIComponent(rest); } catch { decoded = rest; }
    if (process.platform === "win32" && /^\/[A-Za-z]:/.test(decoded)) decoded = decoded.slice(1);
  } else if (text.startsWith("~/") || text.startsWith("~\\")) {
    decoded = expandTilde(text);
  }
  const candidates = [decoded];
  const hashIdx = decoded.indexOf("#");
  if (hashIdx > 0) {
    const beforeHash = decoded.slice(0, hashIdx);
    candidates.push(beforeHash);
    const stripped = beforeHash.replace(/:\d+(?::\d+)?$/, "");
    if (stripped && stripped !== beforeHash) candidates.push(stripped);
  } else {
    const stripped = decoded.replace(/:\d+(?::\d+)?$/, "");
    if (stripped && stripped !== decoded) candidates.push(stripped);
  }
  if (!path.isAbsolute(candidates[0])) return { ok: false, error: tr("file.not_absolute") };
  for (const cand of candidates) {
    if (path.isAbsolute(cand) && fs.existsSync(cand)) return { ok: true, path: cand };
  }
  return { ok: false, error: tr("file.not_found", { path: candidates[candidates.length - 1] }) };
}

function registerIpc(): void {
  ipcMain.handle("zeno:get-desktop-info", () => getDesktopInfo());
  ipcMain.handle("zeno:update-desktop-settings", (_e, patch: DesktopSettingsPatch) => updateDesktopSettings(patch || {}));
  ipcMain.handle("zeno:test-notification", () => {
    showNativeNotification(tr("notify.test_title"), tr("notify.test_body"), tr("notify.test_subtitle"));
    return { ok: true };
  });
  ipcMain.handle("zeno:open-path", async (_e, kind: "logs" | "workspace") => {
    if (!workspace) return { ok: false };
    await shell.openPath(kind === "logs" ? path.join(workspace.zenoRoot, "state") : workspace.zenoRoot);
    return { ok: true };
  });
  ipcMain.handle("zeno:open-local-file", async (_e, filePath: string, opts?: { reveal?: boolean }) => {
    const resolved = resolveLocalFilePath(filePath);
    if (!resolved.ok) return resolved;
    if (opts?.reveal) {
      shell.showItemInFolder(resolved.path);
      return { ok: true, path: resolved.path };
    }
    const err = await shell.openPath(resolved.path);
    return err ? { ok: false, error: err } : { ok: true, path: resolved.path };
  });
  ipcMain.handle("zeno:pick-directory", async (_e, opts?: { title?: string; defaultPath?: string }) => {
    const rawDefault = typeof opts?.defaultPath === "string" ? opts.defaultPath.trim() : "";
    const expanded = rawDefault ? expandTilde(rawDefault) : "";
    const defaultPath = expanded && fs.existsSync(expanded)
      ? (fs.statSync(expanded).isDirectory() ? expanded : path.dirname(expanded))
      : undefined;
    const dialogOpts: Electron.OpenDialogOptions = {
      title: typeof opts?.title === "string" && opts.title.trim() ? opts.title.trim() : tr("dataroot.choose"),
      defaultPath,
      properties: ["openDirectory", "createDirectory"],
    };
    const pick = mainWindow && !mainWindow.isDestroyed()
      ? await dialog.showOpenDialog(mainWindow, dialogOpts)
      : await dialog.showOpenDialog(dialogOpts);
    if (pick.canceled || !pick.filePaths.length) return { ok: true, canceled: true };
    return { ok: true, canceled: false, path: pick.filePaths[0] };
  });
  ipcMain.handle("zeno:calendar-request-access", async () =>
    workspace ? requestCalendarAccess(workspace.codeDir, 310_000, uiLocale()) : { ok: false, permission: "unknown", error: tr("workspace.not_ready") },
  );
  ipcMain.handle("zeno:window-control", (_e, action: WindowControlAction) => {
    if (!mainWindow || mainWindow.isDestroyed()) return { ok: false };
    if (action === "minimize") mainWindow.minimize();
    else if (action === "maximize") mainWindow.isMaximized() ? mainWindow.unmaximize() : mainWindow.maximize();
    else if (action === "close") mainWindow.close();
    return { ok: true };
  });
}

async function resolveOrPickWorkspace(): Promise<WorkspaceLocation | null> {
  const found = resolveWorkspace({
    env: process.env, isPackaged: app.isPackaged, mainDir: __dirname,
    resourcesPath: process.resourcesPath,
    configuredCodeDir: desktopConfig.codeDir, configuredRoot: desktopConfig.dataRoot,
  });
  if (found) {
    // Do not persist bundled resourcesPath (on Linux AppImage it changes to a new /tmp/.mount_* path every run).
    if (!found.bundled && desktopConfig.codeDir !== found.codeDir) { desktopConfig.codeDir = found.codeDir; persistConfig(); }
    return found;
  }
  const pick = await dialog.showOpenDialog({
    title: tr("workspace.pick_title"), message: tr("workspace.pick_message"), properties: ["openDirectory"],
  });
  if (pick.canceled || !pick.filePaths.length) return null;
  const chosen = pick.filePaths[0];
  if (!isValidWorkspaceDir(chosen)) {
    dialog.showErrorBox(tr("workspace.invalid_title"), tr("workspace.invalid_body", { path: chosen }));
    return null;
  }
  desktopConfig.codeDir = chosen;
  persistConfig();
  const codeDir = path.resolve(chosen);
  return { codeDir, ...resolveDataRoot({ env: process.env, codeDir, configuredRoot: desktopConfig.dataRoot }) };
}

const tildify = (p: string): string => {
  if (process.platform === "win32") return p;
  const home = os.homedir();
  if (p === home) return "~";
  return p.startsWith(home + path.sep) ? `~${p.slice(home.length)}` : p;
};

/** Folder picker for the data root; re-prompts while the choice sits inside the code dir. Null on cancel. */
async function pickDataRootFolder(codeDir: string, defaultPath: string): Promise<string | null> {
  for (;;) {
    const pick = await dialog.showOpenDialog({
      title: tr("dataroot.pick_title"), message: tr("dataroot.pick_title"), buttonLabel: tr("dataroot.pick_button"), defaultPath,
      properties: ["openDirectory", "createDirectory", "promptToCreate"],
    });
    if (pick.canceled || !pick.filePaths.length) return null;
    const chosen = path.resolve(pick.filePaths[0]);
    if (checkDataRootChoice(chosen, codeDir) === "ok") return chosen;
    await dialog.showMessageBox({
      type: "warning", title: tr("dataroot.inside_code_title"), message: tr("dataroot.inside_code_title"),
      detail: tr("dataroot.inside_code_body", { path: chosen }),
    });
  }
}

/** First run without a configured / env / legacy root: use ~/ZenoData or pick a folder. Null = cancelled. */
async function chooseInitialDataRoot(codeDir: string): Promise<string | null> {
  const fallback = defaultDataRoot();
  const shown = tildify(fallback);
  const { response } = await dialog.showMessageBox({
    type: "question", title: tr("dataroot.first_title"), message: tr("dataroot.first_message"),
    detail: tr("dataroot.first_detail", { path: shown }),
    buttons: [tr("dataroot.use_default", { path: shown }), tr("dataroot.choose"), tr("dataroot.cancel")],
    defaultId: 0, cancelId: 2, noLink: true,
  });
  if (response === 2) return null;
  if (response === 0 && checkDataRootChoice(fallback, codeDir) === "ok") return fallback;
  return pickDataRootFolder(codeDir, path.dirname(fallback));
}

/** Best effort `zeno-runtime init-root` (idempotent skeleton + managed CLAUDE.md); output goes to state/init-root.log. */
function runInitRoot(root: string): Promise<void> {
  const codeDir = workspace?.codeDir ?? "";
  const bin = path.join(backendDir, process.platform === "win32" ? "zeno-runtime.exe" : "zeno-runtime");
  const log = (line: string) => {
    console.log(`[zeno] ${line}`);
    try {
      fs.mkdirSync(path.join(root, "state"), { recursive: true });
      fs.appendFileSync(path.join(root, "state", "init-root.log"), `${new Date().toISOString()} ${line}\n`);
    } catch { /* ignore disk errors */ }
  };
  if (!fs.existsSync(bin)) { log(`init-root skipped: ${bin} not found`); return Promise.resolve(); }
  try { fs.mkdirSync(root, { recursive: true }); } catch (err) { log(`init-root: cannot create ${root}: ${String(err)}`); return Promise.resolve(); }
  return new Promise((resolve) => {
    execFile(bin, ["init-root", "--root", root, "--locale", uiLocale()], {
      cwd: root, timeout: 60_000, windowsHide: true,
      env: { ...process.env, PATH: buildChildPath(root, process.env.PATH), ZENO_ROOT: root, ...(codeDir ? { ZENO_CODE_DIR: codeDir } : {}) },
    }, (err, stdout, stderr) => {
      if (err) log(`init-root failed: ${err.message}${stderr ? `\n${stderr.trim()}` : ""}`);
      else log(`init-root ok: ${stdout.trim()}`);
      resolve();
    });
  });
}

function startSupervisor(ws: WorkspaceLocation): void {
  supervisor = new ZenoSupervisor({
    codeDir: ws.codeDir, zenoRoot: ws.zenoRoot, backendDir,
    childPath: buildChildPath(ws.zenoRoot, process.env.PATH), stateDir: desktopConfig.stateDir,
    port: desktopConfig.port, bridgeUrl: bridge!.url, bridgeToken: bridge!.token,
    externalServer: envCompat(process.env, "EXTERNAL_SERVER") === "1", onStatusChange: refreshTray, getLocale: uiLocale,
  });
  supervisor.start();
}

/** Tray "Data folder…": show the current root, optionally switch to a new one (save → init-root → restart services). */
async function showDataRootDialog(): Promise<void> {
  if (!workspace || !bridge || dataRootDialogOpen) return;
  dataRootDialogOpen = true;
  try {
    const current = workspace.zenoRoot;
    const envLocked = workspace.rootSource === "env";
    const actions = envLocked ? (["reveal", "cancel"] as const) : (["change", "reveal", "cancel"] as const);
    const buttons = actions.map((a) => tr(`dataroot.${a}`));
    const { response } = await dialog.showMessageBox({
      type: "info", title: tr("dataroot.current_title"), message: tr("dataroot.current_title"),
      detail: envLocked ? tr("dataroot.env_locked", { path: current }) : tr("dataroot.current_detail", { path: current }),
      buttons, defaultId: 0, cancelId: buttons.length - 1, noLink: true,
    });
    const action = actions[response];
    if (action === "reveal") { void shell.openPath(current); return; }
    if (action !== "change") return;
    const chosen = await pickDataRootFolder(workspace.codeDir, current);
    if (!chosen || path.resolve(chosen) === path.resolve(current)) return;
    desktopConfig.dataRoot = chosen;
    persistConfig();
    await runInitRoot(chosen);
    await switchDataRoot(chosen);
  } finally {
    dataRootDialogOpen = false;
  }
}

async function switchDataRoot(root: string): Promise<void> {
  if (!workspace) return;
  try { await supervisor?.stopAll(); } catch { /* ignore */ }
  workspace = { ...workspace, zenoRoot: root, rootSource: "config" };
  startSupervisor(workspace);
  stopLocaleWatch?.();
  stopLocaleWatch = watchLocale(root);
  refreshTray();
  setupApplicationMenu();
  if (mainWindow && !mainWindow.isDestroyed()) loadConsole(mainWindow);
}

/** Applies a locale change (console setting → config/runtime.json) to the tray and app menu without a restart. */
function watchLocale(zenoRoot: string): () => void {
  let timer: NodeJS.Timeout | null = null;
  let watcher: fs.FSWatcher | null = null;
  const apply = () => {
    timer = null;
    refreshTray();
    if (uiLocale() !== appMenuLocale) setupApplicationMenu();
  };
  try {
    watcher = fs.watch(path.join(zenoRoot, "config"), (_event, file) => {
      if (file && String(file) !== "runtime.json") return;
      if (timer) clearTimeout(timer);
      timer = setTimeout(apply, 300);
    });
    watcher.on("error", () => { /* best effort: the next menu rebuild re-reads the locale anyway */ });
  } catch { /* config dir missing: same fallback */ }
  return () => {
    if (timer) { clearTimeout(timer); timer = null; }
    try { watcher?.close(); } catch { /* ignore */ }
    watcher = null;
  };
}

async function bootstrap(): Promise<void> {
  configFilePath = path.join(app.getPath("userData"), "desktop-config.json");
  desktopConfig = loadDesktopConfig(configFilePath);
  workspace = await resolveOrPickWorkspace();
  if (!workspace) return app.quit();

  const resolvedBackendDir = resolveBackendDir(workspace.codeDir, desktopConfig.backendDir, process.platform, process.env, app.isPackaged ? process.resourcesPath : undefined);
  if (!resolvedBackendDir) {
    dialog.showErrorBox(tr("backend.missing_title"), tr("backend.missing_body"));
    return app.quit();
  }
  backendDir = resolvedBackendDir;

  if (workspace.rootSource === "default") {
    const chosen = adoptExistingDefaultRoot(workspace) ?? await chooseInitialDataRoot(workspace.codeDir);
    if (!chosen) return app.quit();
    desktopConfig.dataRoot = chosen;
    persistConfig();
    workspace = { ...workspace, zenoRoot: chosen, rootSource: "config" };
  }
  if (!hasDataRootConfig(workspace.zenoRoot)) await runInitRoot(workspace.zenoRoot);

  bridge = await startBridge({
    getDaemonStatuses: () => supervisor?.getDaemonStatuses() ?? [],
    restartDaemon: (name) => supervisor ? supervisor.restartDaemon(name) : Promise.resolve({ ok: false, error: "supervisor not ready" }),
    onNotify: ({ title, subtitle, body }) => showNativeNotification(title, body, subtitle),
  });

  startSupervisor(workspace);
  setupApplicationMenu();
  registerIpc();

  tray = createZenoTray({
    isPackaged: app.isPackaged, resourcesPath: process.resourcesPath, mainDir: __dirname,
    initialConfig: desktopConfig, initialSnapshot: supervisor!.getSnapshot(),
    onShowWindow: () => showMainWindow(),
    onTriggerPrescreen: () => void supervisor?.triggerPrescreenNow(),
    onTriggerReminders: () => void supervisor?.triggerRemindersNow(),
    onRestartFeishu: async () => { await supervisor?.restartDaemon("feishu-events"); },
    onToggleLaunchAtLogin: (launchAtLogin) => updateDesktopSettings({ launchAtLogin }),
    onToggleReleaseOnHide: (releaseWindowOnHide) => updateDesktopSettings({ releaseWindowOnHide }),
    onOpenLogs: () => { if (workspace) void shell.openPath(path.join(workspace.zenoRoot, "state")); },
    onOpenWorkspace: () => { if (workspace) void shell.openPath(workspace.zenoRoot); },
    onChangeDataRoot: () => void showDataRootDialog(),
    onQuit: () => { isQuitting = true; app.quit(); },
    onNotify: (title, body) => showNativeNotification(title, body),
    getLocale: uiLocale,
  });
  stopLocaleWatch = watchLocale(workspace.zenoRoot);

  syncLoginItem(desktopConfig.launchAtLogin);
  try { globalShortcut.register(desktopConfig.shortcut, toggleMainWindow); } catch { /* ignore conflict */ }
  powerMonitor.on("resume", () => supervisor?.onResume());

  let openedAsHidden = process.argv.includes("--hidden");
  try { openedAsHidden ||= Boolean(app.getLoginItemSettings().wasOpenedAtLogin); } catch { /* unsupported */ }
  if (openedAsHidden) { if (process.platform === "darwin") app.dock?.hide(); }
  else createMainWindow(false);
}

if (gotSingleInstanceLock) {
  app.on("second-instance", () => showMainWindow());
  app.on("activate", () => showMainWindow());
  app.on("window-all-closed", () => { if (isQuitting || !desktopConfig?.closeToTray) app.quit(); });
  app.on("will-quit", () => globalShortcut.unregisterAll());
  app.on("before-quit", (event) => {
    if (cleanupStarted) return;
    isQuitting = true;
    cleanupStarted = true;
    event.preventDefault();
    cancelHideReleaseTimer();
    if (boundsSaveTimer) { clearTimeout(boundsSaveTimer); boundsSaveTimer = null; }
    globalShortcut.unregisterAll();
    tray?.destroy();
    tray = null;
    void (async () => {
      try { await supervisor?.stopAll(); } catch { /* ignore */ }
      try { await bridge?.close(); } catch { /* ignore */ }
      app.exit(0);
    })();
  });
  void app.whenReady().then(bootstrap);
}
