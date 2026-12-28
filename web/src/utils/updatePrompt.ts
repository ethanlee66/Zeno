import type { Messages } from "../i18n";
import type { ZenoUpdateState } from "../types";

export function normalizeUpdateVersion(raw: string | null | undefined): string | null {
  const clean = String(raw ?? "").trim().replace(/^v/i, "");
  return clean || null;
}

/** True when a desktop update requires user attention (sidebar badge/dot & settings attention indicator). */
export function hasPendingUpdate(state: ZenoUpdateState | null | undefined): boolean {
  return state?.status === "available" || state?.status === "downloading" || state?.status === "downloaded";
}

export function getUpdateDownloadProgress(
  state: Pick<ZenoUpdateState, "downloadedBytes" | "totalBytes" | "assetSize"> | null | undefined,
): { percent: number | null; downloadedBytes: number; totalBytes: number } {
  if (!state) return { percent: null, downloadedBytes: 0, totalBytes: 0 };
  const totalBytes = state.totalBytes > 0 ? state.totalBytes : (state.assetSize ?? 0);
  const downloadedBytes = Math.max(0, state.downloadedBytes || 0);
  const percent = totalBytes > 0 ? Math.min(100, Math.round((downloadedBytes / totalBytes) * 100)) : null;
  return { percent, downloadedBytes, totalBytes };
}

export function formatUpdateBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 MB";
  if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function getSidebarUpdateMeta(
  state: ZenoUpdateState | null | undefined,
  copy: Messages["shell"]["update"],
): { badge: string; tooltip: string; pulsing: boolean } | null {
  if (!state || !hasPendingUpdate(state)) return null;
  const ver = normalizeUpdateVersion(state.latestVersion);
  if (state.status === "downloading") {
    const { percent } = getUpdateDownloadProgress(state);
    return {
      badge: percent !== null ? `${percent}%` : copy.sidebarBadgeDownloading,
      tooltip: copy.sidebarTipDownloading(ver, percent),
      pulsing: true,
    };
  }
  if (state.status === "downloaded") {
    return {
      badge: copy.sidebarBadgeDownloaded,
      tooltip: copy.sidebarTipDownloaded(ver),
      pulsing: false,
    };
  }
  return {
    badge: copy.sidebarBadgeAvailable,
    tooltip: copy.sidebarTipAvailable(ver),
    pulsing: false,
  };
}
