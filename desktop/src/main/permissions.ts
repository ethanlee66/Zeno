import type { Session } from "electron";

export type MacMediaStatus = "not-determined" | "granted" | "denied" | "restricted" | "unknown";

const SAFE_CONSOLE_PERMISSIONS = new Set([
  "clipboard-read",
  "clipboard-sanitized-write",
  "notifications",
]);

/** Only the local Zeno console origin (or explicit DEV_URL) may request browser permissions. */
export function isAllowedConsoleOrigin(rawUrl: string, port: number, devUrl?: string): boolean {
  if (!rawUrl) return false;
  try {
    const u = new URL(rawUrl);
    if (devUrl) {
      try {
        if (u.origin === new URL(devUrl).origin) return true;
      } catch { /* ignore invalid devUrl */ }
    }
    return (
      u.protocol === "http:"
      && (u.hostname === "127.0.0.1" || u.hostname === "localhost")
      && u.port === String(port)
    );
  } catch {
    return false;
  }
}

export function isAudioOnlyMediaRequest(
  mediaTypes?: ReadonlyArray<string>,
  mediaType?: string,
): boolean {
  if (typeof mediaType === "string" && mediaType && mediaType !== "audio") {
    return false;
  }
  if (Array.isArray(mediaTypes) && mediaTypes.length > 0) {
    return mediaTypes.every((t) => t === "audio");
  }
  return true;
}

export function shouldAllowConsolePermission(opts: {
  permission: string;
  requestingUrl: string;
  port: number;
  devUrl?: string;
  mediaTypes?: ReadonlyArray<string>;
  mediaType?: string;
}): boolean {
  if (!isAllowedConsoleOrigin(opts.requestingUrl, opts.port, opts.devUrl)) {
    return false;
  }
  if (opts.permission === "media") {
    return isAudioOnlyMediaRequest(opts.mediaTypes, opts.mediaType);
  }
  return SAFE_CONSOLE_PERMISSIONS.has(opts.permission);
}

export interface ConsolePermissionHost {
  getPort: () => number;
  devUrl?: string;
  platform: NodeJS.Platform;
  getMicrophoneStatus?: () => MacMediaStatus;
  askMicrophoneAccess?: () => Promise<boolean>;
}

/** Installs permission check and request handlers on the console session, allowing local microphone access only. */
export function installConsolePermissionHandlers(
  sess: Pick<Session, "setPermissionCheckHandler" | "setPermissionRequestHandler">,
  host: ConsolePermissionHost,
): void {
  sess.setPermissionCheckHandler((webContents, permission, requestingOrigin, details) => {
    const origin = requestingOrigin || details?.securityOrigin || webContents?.getURL() || "";
    const allowed = shouldAllowConsolePermission({
      permission,
      requestingUrl: origin,
      port: host.getPort(),
      devUrl: host.devUrl,
      mediaType: details?.mediaType,
    });
    if (!allowed) return false;
    if (permission === "media" && host.platform === "darwin" && host.getMicrophoneStatus) {
      const status = host.getMicrophoneStatus();
      if (status === "denied" || status === "restricted") return false;
    }
    return true;
  });

  sess.setPermissionRequestHandler((webContents, permission, callback, details) => {
    const url = details?.requestingUrl || webContents.getURL() || "";
    const allowed = shouldAllowConsolePermission({
      permission,
      requestingUrl: url,
      port: host.getPort(),
      devUrl: host.devUrl,
      mediaTypes: (details as { mediaTypes?: ReadonlyArray<string> } | undefined)?.mediaTypes,
    });
    if (!allowed) {
      callback(false);
      return;
    }
    if (permission === "media" && host.platform === "darwin") {
      const status = host.getMicrophoneStatus?.() ?? "unknown";
      if (status === "granted") {
        callback(true);
        return;
      }
      if (status === "denied" || status === "restricted") {
        callback(false);
        return;
      }
      if (host.askMicrophoneAccess) {
        void host.askMicrophoneAccess().then(
          (granted) => callback(Boolean(granted)),
          () => callback(false),
        );
        return;
      }
    }
    callback(true);
  });
}
