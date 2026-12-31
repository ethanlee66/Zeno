import fs from "node:fs";
import path from "node:path";
import {
  BrowserWindow, Notification, app, dialog, globalShortcut, ipcMain,
  nativeImage, nativeTheme, net, powerMonitor, screen, shell, systemPreferences,
} from "electron";
import type { DesktopAction } from "./attention";
import { AttentionWatcher } from "./attentionWatcher";
import { startBridge, type SupervisorBridge } from "./bridge";
import { requestCalendarAccess } from "./calendar";
import { createChangesWindow, type ChangesWindow } from "./changesWindow";
import { loadDesktopConfig, saveDesktopConfig, type DesktopConfig, type WindowBounds } from "./config";
import { buildLoadingDataUrl, installApplicationMenu } from "./menu";
import { createPageWindow, type PageWindow } from "./pageWindow";
import {
  adoptExistingDefaultRoot, buildChildPath, checkDataRootChoice, defaultDataRoot, expandTilde, isInitializedDataRoot, isValidWorkspaceDir, resolveAssetPath,
  resolveBackendDir, resolveDataRoot, resolveLocalFileCandidate, resolveWorkspace, runInitRootCommand, tildifyPath, type WorkspaceLocation,
} from "./paths";
import { installConsolePermissionHandlers } from "./permissions";
import { ZenoSupervisor } from "./supervisor";
import { updateGlobalShortcut } from "./shortcut";
import { createZenoTray, type TrayController } from "./tray";
import { createTrayPanel, type TrayPanel } from "./trayPanel";
import { UpdatePrompter } from "./updatePrompt";
import { ZenoUpdater, confirmMacUpdate, isLocalBuild } from "./updater";
import { currentLocale, t, type Locale } from "./i18n";
import { parseDesktopTheme, resolveWindowThemeVisuals, type DesktopTheme } from "./theme";
import type { DesktopSettingsPatch, WindowControlAction } from "../preload/index";
import { envCompat } from "./legacy";
import { keepLogo, keptLogo } from "./logo";

let cachedAppMeta: { zenoAppName?: string; zenoLocalBuild?: unknown; zenoUpdateRepo?: string } | null = null;
function readAppPackageMeta(): { zenoAppName?: string; zenoLocalBuild?: unknown; zenoUpdateRepo?: string } {
  if (cachedAppMeta) return cachedAppMeta;
  try {
    cachedAppMeta = JSON.parse(fs.readFileSync(path.join(app.getAppPath(), "package.json"), "utf-8")) ?? {};
  } catch { cachedAppMeta = {}; }
  return cachedAppMeta!;
}

/** `zenoAppName` in the packaged package.json (set via `-c.extraMetadata.zenoAppName=...`) gives a side-by-side
 *  build (e.g. "Zeno Trial") its own userData, desktop-config.json and single-instance lock. */
function sideBySideName(): string | undefined {
  const v = readAppPackageMeta().zenoAppName;
  return typeof v === "string" && v.trim() ? v.trim() : undefined;
}

app.setName(sideBySideName() ?? "Zeno");
if (process.platform === "win32") app.setAppUserModelId("com.jarvis.desktop");
const gotSingleInstanceLock = app.requestSingleInstanceLock();
if (!gotSingleInstanceLock) app.quit();

let mainWindow: BrowserWindow | null = null;
let tray: TrayController | null = null;
let panel: TrayPanel | null = null;
let updateWin: PageWindow | null = null;
let changesWin: ChangesWindow | null = null;
let updatePrompter: UpdatePrompter | null = null;
let attention: AttentionWatcher | null = null;
let webWasRunning = false;
let supervisor: ZenoSupervisor | null = null;
let updater: ZenoUpdater | null = null;
let bridge: SupervisorBridge | null = null;
let workspace: WorkspaceLocation | null = null;
let backendDir = "";
let stopLocaleWatch: (() => void) | null = null;
let dataRootDialogOpen = false;
let desktopConfig: DesktopConfig;
let configFilePath = "";
let hideReleaseTimer: NodeJS.Timeout | null = null;
let boundsSaveTimer: NodeJS.Timeout | null = null;
/** What the console opens once it is loaded; it asks for it with `zeno:take-action`. */
let pendingAction: DesktopAction | null = null;
let consoleReady = false;
/** The console window was closed and not opened again. */
let consoleClosed = false;
let isQuitting = false;
let cleanupStarted = false;

/** Effective UI locale: config/runtime.json `locale` → Chinese owner data → system locale → en (see i18n.ts). */
const uiLocale = (): Locale => currentLocale(workspace?.zenoRoot, app.getLocale());
const tr = (key: string, args?: Record<string, string | number>) => t(uiLocale(), key, args);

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

const activeUpdateVersion = (): string | null => {
  const st = updater?.getState();
  return st?.pending ? st.latestVersion : null;
};

const refreshTray = () => tray?.update({ shortcut: desktopConfig.shortcut, updateVersion: activeUpdateVersion() });

/** The web service came up or went down: what the tray shows is out of date. */
const onServicesChanged = () => {
  const running = supervisor?.getSnapshot().webRunning ?? false;
  if (running !== webWasRunning) {
    attention?.refresh();
    panel?.destroy();
  }
  webWasRunning = running;
};

const getDesktopInfo = () => ({
  version: app.getVersion(),
  platform: process.platform,
  isPackaged: app.isPackaged,
  isFullScreen: Boolean(mainWindow && !mainWindow.isDestroyed() && mainWindow.isFullScreen()),
  shortcut: desktopConfig.shortcut,
  launchAtLogin: desktopConfig.launchAtLogin,
  closeToTray: desktopConfig.closeToTray,
  releaseWindowOnHide: desktopConfig.releaseWindowOnHide,
  autoCheckUpdates: desktopConfig.autoCheckUpdates,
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
  if (typeof patch.autoCheckUpdates === "boolean") {
    desktopConfig.autoCheckUpdates = patch.autoCheckUpdates;
    updater?.setAutoCheck(patch.autoCheckUpdates);
  }
  persistConfig();
  refreshTray();
  return getDesktopInfo();
}

let cachedNotifyIcon: Electron.NativeImage | null | undefined;
function getNotifyIcon(): Electron.NativeImage | undefined {
  if (cachedNotifyIcon !== undefined) return cachedNotifyIcon ?? undefined;
  const iconPath = resolveAssetPath("tray.png", app.isPackaged, process.resourcesPath, __dirname);
  cachedNotifyIcon = fs.existsSync(iconPath) ? nativeImage.createFromPath(iconPath) : null;
  return cachedNotifyIcon ?? undefined;
}

function showNativeNotification(title: string, body: string, subtitle = "", action?: DesktopAction | (() => void)): void {
  if (!Notification.isSupported()) return;
  const note = new Notification({
    title: title || "Zeno",
    subtitle: subtitle || undefined,
    body,
    icon: getNotifyIcon(),
  });
  note.on("click", () => {
    if (typeof action === "function") action();
    else showMainWindow(action);
  });
  note.show();
}

const servicePageUrl = (page: string) =>
  `${envCompat(process.env, "DEV_URL")?.replace(/\/$/, "") || `http://127.0.0.1:${desktopConfig.port}`}/${page}`;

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

/** The console went away: the app stays in the menu bar only, unless the changes are still open and need ⌘Tab. */
function leaveDock(): void {
  if (process.platform === "darwin" && !changesWin?.current()) app.dock?.hide();
}

function hideMainWindow(): void {
  if (!mainWindow || mainWindow.isDestroyed()) return;
  mainWindow.hide();
  leaveDock();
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

function applyWindowTheme(win: BrowserWindow | null): void {
  if (!win || win.isDestroyed()) return;
  const visuals = resolveWindowThemeVisuals(nativeTheme.shouldUseDarkColors);
  win.setBackgroundColor(visuals.backgroundColor);
  if (process.platform === "win32") {
    try { win.setTitleBarOverlay(visuals.titleBarOverlay); } catch { /* ignore */ }
  }
}

function applyWindowThemes(): void {
  applyWindowTheme(mainWindow);
  applyWindowTheme(updateWin?.current() ?? null);
  applyWindowTheme(changesWin?.current() ?? null);
}

function setDesktopTheme(raw: unknown): { ok: boolean; theme: DesktopTheme; isDark: boolean } {
  const mode = parseDesktopTheme(raw);
  if (!mode) return { ok: false, theme: desktopConfig.theme ?? "light", isDark: nativeTheme.shouldUseDarkColors };
  if (desktopConfig.theme !== mode) {
    desktopConfig.theme = mode;
    persistConfig();
  }
  if (nativeTheme.themeSource !== mode) nativeTheme.themeSource = mode;
  applyWindowThemes();
  return { ok: true, theme: mode, isDark: nativeTheme.shouldUseDarkColors };
}

const pageWebPreferences: Electron.WebPreferences =
  { preload: path.join(__dirname, "../preload/index.js"), contextIsolation: true, nodeIntegration: false, sandbox: false };

function allowMicrophone(win: BrowserWindow): void {
  installConsolePermissionHandlers(win.webContents.session, {
    getPort: () => desktopConfig.port,
    devUrl: envCompat(process.env, "DEV_URL"),
    platform: process.platform,
    getMicrophoneStatus: () => (process.platform === "darwin" ? systemPreferences.getMediaAccessStatus("microphone") : "granted"),
    askMicrophoneAccess: () => (process.platform === "darwin" ? systemPreferences.askForMediaAccess("microphone") : Promise.resolve(true)),
  });
}

function createMainWindow(startHidden = false): BrowserWindow {
  const bounds = sanitizeBounds(desktopConfig.windowBounds);
  const iconPath = resolveAssetPath("icon.png", app.isPackaged, process.resourcesPath, __dirname);
  const visuals = resolveWindowThemeVisuals(nativeTheme.shouldUseDarkColors);
  const titlebarOpts: Electron.BrowserWindowConstructorOptions =
    process.platform === "darwin"
      ? { titleBarStyle: "hiddenInset", trafficLightPosition: { x: 15, y: 15 } }
      : process.platform === "win32"
        ? { titleBarStyle: "hidden", titleBarOverlay: visuals.titleBarOverlay }
        : { frame: false };

  const win = new BrowserWindow({
    title: "Zeno",
    width: bounds.width,
    height: bounds.height,
    ...(typeof bounds.x === "number" && typeof bounds.y === "number" ? { x: bounds.x, y: bounds.y } : {}),
    minWidth: 920,
    minHeight: 620,
    ...titlebarOpts,
    backgroundColor: visuals.backgroundColor,
    autoHideMenuBar: process.platform !== "darwin",
    show: false,
    ...(process.platform !== "darwin" && fs.existsSync(iconPath) ? { icon: iconPath } : {}),
    webPreferences: pageWebPreferences,
  });

  if (bounds.isMaximized) win.maximize();
  allowMicrophone(win);
  win.webContents.setWindowOpenHandler(({ url }) =>
    isAllowedInternalUrl(url) ? { action: "allow" } : (void shell.openExternal(url), { action: "deny" }),
  );
  win.webContents.on("will-navigate", (event, url) => {
    if (!isAllowedInternalUrl(url)) { event.preventDefault(); void shell.openExternal(url); }
  });
  [consoleReady, consoleClosed] = [false, false];
  win.webContents.on("did-start-navigation", (details) => { if (details.isMainFrame && !details.isSameDocument) consoleReady = false; });

  win.on("resize", scheduleBoundsSave);
  win.on("move", scheduleBoundsSave);
  win.on("enter-full-screen", () => { if (!win.isDestroyed()) win.webContents.send("zeno:fullscreen", true); });
  win.on("leave-full-screen", () => { if (!win.isDestroyed()) win.webContents.send("zeno:fullscreen", false); });
  win.on("close", (event) => {
    scheduleBoundsSave();
    if (!isQuitting && desktopConfig.closeToTray) { event.preventDefault(); hideMainWindow(); }
  });
  // The console was used: the owner may have dealt with something.
  win.on("blur", () => attention?.refresh());
  win.on("closed", () => {
    if (mainWindow === win) mainWindow = null;
    consoleClosed = true;
    // A hidden panel would keep the app from quitting with its last window.
    if (!desktopConfig.closeToTray) panel?.destroy();
  });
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
  const loc = uiLocale();
  void win.loadURL(buildLoadingDataUrl(loc, tr("loading.title"), tr("loading.subtitle", { port: desktopConfig.port }), nativeTheme.shouldUseDarkColors));
  void supervisor?.waitForWebReady(15_000).then((ready) => {
    if (win.isDestroyed()) return;
    void win.loadURL(
      ready
        ? `http://127.0.0.1:${desktopConfig.port}`
        : buildLoadingDataUrl(uiLocale(), tr("loading.timeout_title"), tr("loading.timeout_body"), nativeTheme.shouldUseDarkColors),
    );
  });
}

/** The chosen logo in the Dock. Only while Zeno runs: the icon of the app itself is part of its signature. */
function applyDockIcon(): void {
  if (process.platform !== "darwin") return;
  const files = keptLogo(app.getPath("userData"));
  app.dock?.setIcon(files ? nativeImage.createFromPath(files.app) : nativeImage.createEmpty());
}

function showMainWindow(action?: DesktopAction): BrowserWindow {
  cancelHideReleaseTimer();
  if (process.platform === "darwin") void app.dock?.show();
  const win = mainWindow && !mainWindow.isDestroyed() ? mainWindow : null;
  if (action && win && consoleReady) win.webContents.send("zeno:action", action);
  else if (action) pendingAction = action;
  if (!win) return createMainWindow(false);
  if (win.isMinimized()) win.restore();
  win.show();
  win.focus();
  return win;
}

function toggleMainWindow(): void {
  if (mainWindow && !mainWindow.isDestroyed() && mainWindow.isVisible() && mainWindow.isFocused()) hideMainWindow();
  else showMainWindow();
}

/** Fetches every channel, then triages. A sync answers when it is done, which can take minutes. */
async function syncAndTriage(): Promise<void> {
  try {
    const res = await net.fetch(`http://127.0.0.1:${desktopConfig.port}/api/sync`, {
      method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ only: "all" }),
    });
    // A channel that failed is not reported here: it raises its own alert.
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
  } catch { showNativeNotification(tr("tray.sync_title"), tr("tray.sync_failed")); }
  supervisor?.triggerPrescreenNow();
}

/** The owner asked for it. The console, which waits for the service, stands in when the window cannot load its page. */
async function openUpdatesWindow(): Promise<void> {
  const status = updater?.getState().status;
  if (status === "idle" || status === "up_to_date" || status === "error") void updater?.checkForUpdates();
  if (!await updateWin?.open() && !isQuitting) showMainWindow("open-updates");
}

let appMenuLocale: Locale | null = null;
let appMenuUpdateVer: string | null = null;

function setupApplicationMenu(): void {
  const locale = uiLocale();
  const upVer = activeUpdateVersion();
  appMenuLocale = locale;
  appMenuUpdateVer = upVer;
  installApplicationMenu({
    appName: app.name,
    locale,
    updateVersion: upVer,
    onOpenSettings: () => showMainWindow("open-settings"),
    onCheckUpdates: () => void openUpdatesWindow(),
  });
}

function resolveLocalFilePath(raw: string): { ok: true; path: string } | { ok: false; error: string } {
  const res = resolveLocalFileCandidate(raw, process.platform);
  if (res.ok) return res;
  if (res.code === "empty") return { ok: false, error: tr("file.empty") };
  if (res.code === "invalid_chars") return { ok: false, error: tr("file.invalid_chars") };
  if (res.code === "not_absolute") return { ok: false, error: tr("file.not_absolute") };
  return { ok: false, error: tr("file.not_found", { path: res.candidate ?? "" }) };
}

function registerIpc(): void {
  ipcMain.handle("zeno:take-action", () => {
    const action = pendingAction;
    [consoleReady, pendingAction] = [true, null];
    return action;
  });
  ipcMain.handle("zeno:set-dismissed-turns", (_e, turns: unknown) => attention?.setDismissed(turns));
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
  ipcMain.handle("zeno:set-logo", (_e, logo: unknown) => {
    if (!keepLogo(app.getPath("userData"), logo)) return { ok: false };
    applyDockIcon();
    tray?.reloadIcon();
    return { ok: true };
  });
  ipcMain.handle("zeno:set-theme", (_e, theme: DesktopTheme) => setDesktopTheme(theme));
  ipcMain.handle("zeno:update-get-state", () => updater?.getState() ?? null);
  ipcMain.handle("zeno:update-check", () => updater ? updater.checkForUpdates() : null);
  ipcMain.handle("zeno:update-download", () => updater ? updater.downloadUpdate() : null);
  ipcMain.handle("zeno:update-install", () => updater ? updater.installUpdate() : { ok: false, error: "updater not ready" });
  ipcMain.handle("zeno:update-open-window", () => { void openUpdatesWindow(); return { ok: true }; });
  ipcMain.handle("zeno:update-close-window", () => { updateWin?.close(); return { ok: true }; });
  ipcMain.handle("zeno:changes-open-window", async (_e, page: unknown) => ({ ok: await changesWin?.open(page) ?? false }));
  ipcMain.handle("zeno:update-skip-version", () => {
    updater?.skipVersion();
    updateWin?.close();
    return { ok: true };
  });
  ipcMain.handle("zeno:update-open-settings", () => {
    updateWin?.close();
    showMainWindow("open-updates");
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
  const shown = tildifyPath(fallback);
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

const runInitRoot = (root: string): Promise<void> =>
  runInitRootCommand({ root, backendDir, codeDir: workspace?.codeDir ?? "", locale: uiLocale() });

function startSupervisor(ws: WorkspaceLocation): void {
  supervisor = new ZenoSupervisor({
    codeDir: ws.codeDir, zenoRoot: ws.zenoRoot, backendDir,
    childPath: buildChildPath(ws.zenoRoot, process.env.PATH), stateDir: desktopConfig.stateDir,
    port: desktopConfig.port, bridgeUrl: bridge!.url, bridgeToken: bridge!.token,
    externalServer: envCompat(process.env, "EXTERNAL_SERVER") === "1", onStatusChange: onServicesChanged, getLocale: uiLocale,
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
  panel?.destroy();
  changesWin?.destroy();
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
  nativeTheme.themeSource = desktopConfig.theme ?? "light";
  nativeTheme.on("updated", applyWindowThemes);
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
  if (!isInitializedDataRoot(workspace.zenoRoot)) await runInitRoot(workspace.zenoRoot);

  bridge = await startBridge({
    getDaemonStatuses: () => supervisor?.getDaemonStatuses() ?? [],
    restartDaemon: (name) => supervisor ? supervisor.restartDaemon(name) : Promise.resolve({ ok: false, error: "supervisor not ready" }),
    onNotify: ({ title, subtitle, body }) => showNativeNotification(title, body, subtitle),
  });

  startSupervisor(workspace);
  updateWin = createPageWindow({
    getUrl: () => servicePageUrl("update.html"),
    getTitle: () => tr("update_win.title"),
    getFrame: () => ({ width: 480, height: 460, minWidth: 420, minHeight: 360, maximizable: false, fullscreenable: false }),
    webPreferences: pageWebPreferences,
    isInternalUrl: isAllowedInternalUrl,
    onClosed: () => updatePrompter?.seen(),
  });
  changesWin = createChangesWindow({
    pageUrl: servicePageUrl,
    getTitle: () => tr("changes_win.title"),
    getBounds: () => sanitizeBounds(desktopConfig.changesBounds),
    saveBounds: (bounds) => {
      desktopConfig.changesBounds = bounds;
      persistConfig();
    },
    webPreferences: pageWebPreferences,
    isInternalUrl: isAllowedInternalUrl,
    onClosed: () => {
      if (!mainWindow || mainWindow.isDestroyed() || !(mainWindow.isVisible() || mainWindow.isMinimized())) leaveDock();
    },
  });
  const appUpdater = new ZenoUpdater({
    currentVersion: app.getVersion(),
    localBuild: isLocalBuild(readAppPackageMeta(), workspace),
    isPackaged: app.isPackaged,
    repo: readAppPackageMeta().zenoUpdateRepo,
    initialAutoCheck: desktopConfig.autoCheckUpdates,
    initialSkippedVersion: desktopConfig.skippedUpdateVersion,
    fetchFn: (input, init) => net.fetch(typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url, init),
    onStateChange: (state) => {
      if (mainWindow && !mainWindow.isDestroyed()) {
        mainWindow.webContents.send("zeno:update-state", state);
      }
      updateWin?.send("zeno:update-state", state);
      if (activeUpdateVersion() !== appMenuUpdateVer) {
        refreshTray();
        setupApplicationMenu();
      }
    },
    onEvent: (event) => void updatePrompter?.handle(event),
    onSkippedVersionChange: (version) => {
      desktopConfig.skippedUpdateVersion = version;
      persistConfig();
    },
    onQuitForInstall: () => {
      isQuitting = true;
      app.quit();
    },
  });
  updater = appUpdater;
  updatePrompter = new UpdatePrompter({
    getState: () => appUpdater.getState(),
    getReminder: () => desktopConfig.updateReminder,
    setReminder: (reminder) => {
      desktopConfig.updateReminder = reminder;
      persistConfig();
    },
    isWindowShown: () => updateWin?.isShown() ?? false,
    openWindow: async () => {
      // The first check can be faster than the service.
      await supervisor?.waitForWebReady(15_000);
      return await updateWin?.open({ focus: false }) ?? false;
    },
    notify: ({ status, latestVersion }) => {
      const key = status === "downloaded" ? "notify.update_ready" : "notify.update";
      showNativeNotification(tr(`${key}_title`), tr(`${key}_body`, { version: latestVersion ?? "" }), undefined, () => void openUpdatesWindow());
    },
  });
  setupApplicationMenu();
  registerIpc();
  if (keptLogo(app.getPath("userData"))) applyDockIcon();

  panel = createTrayPanel({
    getUrl: () => servicePageUrl("tray.html"),
    webPreferences: pageWebPreferences,
    releaseDelayMs: () => desktopConfig.hideReleaseDelayMs,
    isInternalUrl: isAllowedInternalUrl,
    getAttention: () => attention?.current ?? null,
    onVisible: (visible) => attention?.setWatched(visible),
    onRefresh: () => attention?.refresh(),
    onOpen: (action) => showMainWindow(action),
    onWindow: allowMicrophone,
  });
  panel.registerIpc();
  tray = createZenoTray({
    isPackaged: app.isPackaged, resourcesPath: process.resourcesPath, mainDir: __dirname,
    logo: () => keptLogo(app.getPath("userData")),
    initialState: { attention: null, shortcut: desktopConfig.shortcut, updateVersion: activeUpdateVersion() },
    onPanel: (icon) => panel?.toggle(icon),
    onMenu: () => panel?.hide(),
    onOpen: (action) => showMainWindow(action),
    onSyncAndTriage: () => void syncAndTriage(),
    onOpenLogs: () => { if (workspace) void shell.openPath(path.join(workspace.zenoRoot, "state")); },
    onChangeDataRoot: () => void showDataRootDialog(),
    onCheckUpdates: () => void openUpdatesWindow(),
    onQuit: () => { isQuitting = true; app.quit(); },
    getLocale: uiLocale,
  });
  attention = new AttentionWatcher({
    getPort: () => desktopConfig.port,
    dismissedPath: path.join(app.getPath("userData"), "dismissed-turns.json"),
    onChange: (next) => { tray?.update({ attention: next }); panel?.setAttention(next); },
  });
  attention.refresh();
  stopLocaleWatch = watchLocale(workspace.zenoRoot);
  updater.startBackgroundChecks();

  syncLoginItem(desktopConfig.launchAtLogin);
  try { globalShortcut.register(desktopConfig.shortcut, toggleMainWindow); } catch { /* ignore conflict */ }
  powerMonitor.on("resume", () => { supervisor?.onResume(); attention?.refresh(); });

  let openedAsHidden = process.argv.includes("--hidden");
  try { openedAsHidden ||= Boolean(app.getLoginItemSettings().wasOpenedAtLogin); } catch { /* unsupported */ }
  if (openedAsHidden) { if (process.platform === "darwin") app.dock?.hide(); }
  else createMainWindow(false);
  if (!isQuitting) confirmMacUpdate();
}

if (gotSingleInstanceLock) {
  app.on("second-instance", () => showMainWindow());
  app.on("activate", () => showMainWindow());
  app.on("window-all-closed", () => { if (isQuitting || (consoleClosed && !desktopConfig?.closeToTray)) app.quit(); });
  app.on("will-quit", () => globalShortcut.unregisterAll());
  app.on("before-quit", (event) => {
    if (cleanupStarted) return;
    isQuitting = true;
    cleanupStarted = true;
    event.preventDefault();
    cancelHideReleaseTimer();
    if (boundsSaveTimer) { clearTimeout(boundsSaveTimer); boundsSaveTimer = null; }
    updater?.stopBackgroundChecks();
    globalShortcut.unregisterAll();
    attention?.stop();
    updateWin?.destroy();
    changesWin?.destroy();
    panel?.destroy();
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
