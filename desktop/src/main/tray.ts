import fs from "node:fs";
import { Menu, Tray, nativeImage, type MenuItemConstructorOptions } from "electron";
import type { DesktopConfig } from "./config";
import { t, type Locale } from "./i18n";
import { resolveAssetPath } from "./paths";
import type { SupervisorStatusSnapshot } from "./supervisor";

export interface TrayController {
  update: (snapshot: SupervisorStatusSnapshot, config: DesktopConfig, updateVersion?: string | null) => void;
  destroy: () => void;
}

export interface CreateTrayOptions {
  isPackaged: boolean; resourcesPath: string; mainDir: string;
  initialConfig: DesktopConfig; initialSnapshot: SupervisorStatusSnapshot;
  initialUpdateVersion?: string | null;
  onShowWindow: () => void; onTriggerPrescreen: () => void; onTriggerReminders?: () => void;
  onRestartFeishu: () => Promise<void>; onToggleLaunchAtLogin: (next: boolean) => void;
  onToggleReleaseOnHide: (next: boolean) => void; onOpenLogs: () => void;
  onOpenWorkspace: () => void; onChangeDataRoot?: () => void; onCheckUpdates?: () => void;
  onQuit: () => void; onNotify: (title: string, body: string) => void;
  /** Re-read on every menu rebuild, so a locale change applies on the next status update / refresh. */
  getLocale?: () => Locale;
}

async function triggerSyncApi(port: number): Promise<boolean> {
  try {
    const res = await fetch(`http://127.0.0.1:${port}/api/sync`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ only: "all" }),
      signal: AbortSignal.timeout(10_000),
    });
    return res.ok;
  } catch { return false; }
}

function loadTrayIcon(isPackaged: boolean, resourcesPath: string, mainDir: string): Electron.NativeImage {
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

export interface TrayMenuHandlers {
  onShowWindow: () => void; onSyncAll: () => void; onTriggerPrescreen: () => void; onTriggerReminders?: () => void;
  onRestartFeishu: () => void; onToggleLaunchAtLogin: (next: boolean) => void; onToggleReleaseOnHide: (next: boolean) => void;
  onOpenLogs: () => void; onOpenWorkspace: () => void; onChangeDataRoot?: () => void; onCheckUpdates?: () => void; onQuit: () => void;
}

/** Pure tray menu template (no Electron calls) so labels can be tested per locale. */
export function buildTrayTemplate(
  locale: Locale, snap: SupervisorStatusSnapshot, cfg: DesktopConfig, h: TrayMenuHandlers,
  isMac = process.platform === "darwin", updateVersion: string | null = null,
): MenuItemConstructorOptions[] {
  const sep: MenuItemConstructorOptions = { type: "separator" };
  const colon = locale === "en" ? ": " : "：";
  const statusRow = (title: string, running: boolean, pid: string | number | null, idle: string): MenuItemConstructorOptions => ({
    label: `${title}${colon}${running ? `${t(locale, "tray.running")}${pid ? ` (PID ${pid})` : ""}` : idle}`,
    enabled: false,
  });
  const updateLabel = updateVersion
    ? t(locale, "tray.update_available", { version: updateVersion })
    : t(locale, "tray.check_updates");
  return [
    { label: t(locale, "tray.open"), accelerator: isMac ? "Command+Shift+J" : "Control+Shift+J", click: () => h.onShowWindow() },
    sep,
    { label: t(locale, "tray.services"), enabled: false },
    statusRow(t(locale, "tray.web"), snap.webRunning, snap.webPid, t(locale, "tray.web_idle")),
    ...snap.daemons.map((d) => statusRow(d.title, d.running, d.pid, t(locale, "tray.daemon_idle"))),
    sep,
    { label: t(locale, "tray.sync_all"), click: () => h.onSyncAll() },
    { label: t(locale, "tray.prescreen"), click: () => h.onTriggerPrescreen() },
    ...(h.onTriggerReminders ? [{ label: t(locale, "tray.reminders"), click: () => h.onTriggerReminders?.() }] : []),
    { label: t(locale, "tray.restart_feishu"), click: () => h.onRestartFeishu() },
    sep,
    { label: t(locale, "tray.launch_at_login"), type: "checkbox", checked: cfg.launchAtLogin, click: (i) => h.onToggleLaunchAtLogin(i.checked) },
    { label: t(locale, "tray.release_on_hide"), type: "checkbox", checked: cfg.releaseWindowOnHide, click: (i) => h.onToggleReleaseOnHide(i.checked) },
    sep,
    { label: t(locale, "tray.open_logs"), click: () => h.onOpenLogs() },
    { label: t(locale, "tray.open_workspace"), click: () => h.onOpenWorkspace() },
    ...(h.onChangeDataRoot ? [{ label: t(locale, "tray.data_folder"), click: () => h.onChangeDataRoot?.() }] : []),
    ...(h.onCheckUpdates ? [{ label: updateLabel, click: () => h.onCheckUpdates?.() }] : []),
    sep,
    { label: t(locale, "tray.quit"), click: () => h.onQuit() },
  ];
}

export function createZenoTray(opts: CreateTrayOptions): TrayController {
  const isMac = process.platform === "darwin";
  const tray = new Tray(loadTrayIcon(opts.isPackaged, opts.resourcesPath, opts.mainDir));
  if (isMac) tray.on("double-click", () => opts.onShowWindow());
  else tray.on("click", () => opts.onShowWindow());

  let snap = opts.initialSnapshot;
  let cfg = opts.initialConfig;
  let updateVer = opts.initialUpdateVersion ?? null;
  const rebuildMenu = () => {
    const locale = opts.getLocale?.() ?? "zh-CN";
    tray.setToolTip(t(locale, "tray.tooltip"));
    tray.setContextMenu(Menu.buildFromTemplate(buildTrayTemplate(locale, snap, cfg, {
      onShowWindow: opts.onShowWindow,
      onSyncAll: () => void triggerSyncApi(cfg.port).then((ok) => {
        if (!ok) opts.onNotify(t(locale, "tray.sync_title"), t(locale, "tray.sync_failed"));
      }),
      onTriggerPrescreen: opts.onTriggerPrescreen,
      onTriggerReminders: opts.onTriggerReminders,
      onRestartFeishu: () => void opts.onRestartFeishu(),
      onToggleLaunchAtLogin: opts.onToggleLaunchAtLogin,
      onToggleReleaseOnHide: opts.onToggleReleaseOnHide,
      onOpenLogs: opts.onOpenLogs, onOpenWorkspace: opts.onOpenWorkspace,
      onChangeDataRoot: opts.onChangeDataRoot, onCheckUpdates: opts.onCheckUpdates, onQuit: opts.onQuit,
    }, isMac, updateVer)));
  };

  rebuildMenu();
  return {
    update: (nextSnap, nextCfg, nextUpdateVer) => {
      snap = nextSnap;
      cfg = nextCfg;
      if (nextUpdateVer !== undefined) updateVer = nextUpdateVer;
      rebuildMenu();
    },
    destroy: () => tray.destroy(),
  };
}
