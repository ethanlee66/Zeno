import fs from "node:fs";
import path from "node:path";

export type UpdateStatus =
  | "idle"
  | "checking"
  | "available"
  | "up_to_date"
  | "downloading"
  | "downloaded"
  | "installing"
  | "error";

export type UpdateDisabledReason =
  | "dev_mode"
  | "local_build"
  | "readonly_volume"
  | "unwritable_dir"
  | "external_package"
  | "unsupported_arch";

/** What the updater tells apart from its state, for deciding whether to disturb the owner. */
export type UpdateEvent =
  | { type: "found"; origin: "background" | "owner" }
  | { type: "downloaded" };

export interface UpdateState {
  /** `error`: a check the owner asked for failed and no newer version is known. A known one keeps its status. */
  status: UpdateStatus;
  /** A newer version is known and the owner has not skipped it. */
  pending: boolean;
  currentVersion: string;
  autoCheck: boolean;
  latestVersion: string | null;
  releaseTag: string | null;
  releaseUrl: string | null;
  releaseNotes: string | null;
  publishedAt: string | null;
  assetName: string | null;
  assetSize: number | null;
  downloadedBytes: number;
  totalBytes: number;
  lastCheckedAt: string | null;
  installSupported: boolean;
  installDisabledReason: UpdateDisabledReason | null;
  /** The last thing the owner asked for failed; comes with any status. */
  error: string | null;
}

export interface GithubReleaseAsset {
  name: string;
  size: number;
  browser_download_url: string;
  digest?: string | null;
}

export interface GithubReleasePayload {
  tag_name: string;
  html_url: string;
  body?: string | null;
  published_at?: string | null;
  draft?: boolean;
  prerelease?: boolean;
  assets?: GithubReleaseAsset[];
}

export interface ParsedSemver {
  major: number;
  minor: number;
  patch: number;
  prerelease: string[];
}

export function parseSemver(raw: string): ParsedSemver | null {
  const clean = String(raw ?? "").trim().replace(/^v/i, "");
  const m = clean.match(/^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$/);
  if (!m) return null;
  return {
    major: Number(m[1]),
    minor: Number(m[2]),
    patch: Number(m[3]),
    prerelease: m[4] ? m[4].split(".") : [],
  };
}

export function compareSemver(aRaw: string, bRaw: string): -1 | 0 | 1 {
  const a = parseSemver(aRaw);
  const b = parseSemver(bRaw);
  if (!a || !b) return 0;
  if (a.major !== b.major) return a.major > b.major ? 1 : -1;
  if (a.minor !== b.minor) return a.minor > b.minor ? 1 : -1;
  if (a.patch !== b.patch) return a.patch > b.patch ? 1 : -1;
  if (a.prerelease.length === 0 && b.prerelease.length === 0) return 0;
  if (a.prerelease.length === 0) return 1;
  if (b.prerelease.length === 0) return -1;
  const len = Math.max(a.prerelease.length, b.prerelease.length);
  for (let i = 0; i < len; i++) {
    const pa = a.prerelease[i];
    const pb = b.prerelease[i];
    if (pa === undefined) return -1;
    if (pb === undefined) return 1;
    if (pa === pb) continue;
    const na = /^\d+$/.test(pa) ? Number(pa) : null;
    const nb = /^\d+$/.test(pb) ? Number(pb) : null;
    if (na !== null && nb !== null) return na > nb ? 1 : -1;
    if (na !== null) return -1;
    if (nb !== null) return 1;
    return pa > pb ? 1 : -1;
  }
  return 0;
}

/** Skipping a version also skips the ones before it. */
export function isVersionSkipped(latest: string, skipped: string | null | undefined): boolean {
  return Boolean(skipped && parseSemver(latest) && parseSemver(skipped) && compareSemver(latest, skipped) <= 0);
}

export function parseSha256Sums(content: string): Map<string, string> {
  const out = new Map<string, string>();
  for (const rawLine of String(content ?? "").split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line) continue;
    const m = line.match(/^([a-fA-F0-9]{64})\s+\*?(.+?)$/);
    if (!m) continue;
    const hash = m[1].toLowerCase();
    const filename = path.posix.basename(m[2].trim().replace(/\\/g, "/"));
    if (filename) out.set(filename, hash);
  }
  return out;
}

export function extractAssetExpectedSha256(
  asset: GithubReleaseAsset,
  sumsMap: Map<string, string> | null,
): string | null {
  const fromSums = sumsMap?.get(asset.name);
  if (fromSums && /^[a-f0-9]{64}$/.test(fromSums)) return fromSums;
  const digest = typeof asset.digest === "string" ? asset.digest.trim().toLowerCase() : "";
  const m = digest.match(/^sha256:([a-f0-9]{64})$/);
  return m ? m[1] : null;
}

/** Resolve the `.app` bundle directory from a macOS packaged executable (`.../Zeno.app/Contents/MacOS/Zeno`). */
export function resolveMacAppBundlePath(execPath: string): string | null {
  const raw = String(execPath ?? "").trim().replace(/\\/g, "/");
  if (!raw.startsWith("/")) return null;
  const normalized = path.posix.normalize(raw);
  const parts = normalized.split("/");
  for (let i = parts.length - 1; i >= 1; i--) {
    if (parts[i].toLowerCase().endsWith(".app")) {
      return parts.slice(0, i + 1).join("/") || null;
    }
  }
  return null;
}

/** Whether this app was built on this computer, so that no downloaded release may take its place: `install-macos.mjs`
 *  writes `zenoLocalBuild` into its package.json, and an app that runs the backend of a checkout has no `bundled` one. */
export function isLocalBuild(
  meta: { zenoLocalBuild?: unknown }, workspace: { bundled?: boolean } | null | undefined,
): boolean {
  const isMarked = Boolean(meta.zenoLocalBuild) && meta.zenoLocalBuild !== "false";
  return isMarked || Boolean(workspace && !workspace.bundled);
}

export interface InstallSupportOptions {
  isPackaged: boolean;
  localBuild: boolean;
  platform: NodeJS.Platform;
  execPath: string;
  env?: NodeJS.ProcessEnv;
  isWritable?: (targetPath: string) => boolean;
}

function defaultIsWritable(targetPath: string): boolean {
  try {
    fs.accessSync(targetPath, fs.constants.W_OK);
    return true;
  } catch {
    return false;
  }
}

export function detectInstallSupport(opts: InstallSupportOptions): {
  supported: boolean;
  reason: UpdateDisabledReason | null;
  targetPath: string | null;
} {
  const env = opts.env ?? process.env;
  const isWritable = opts.isWritable ?? defaultIsWritable;
  if (!opts.isPackaged) return { supported: false, reason: "dev_mode", targetPath: null };
  if (opts.localBuild) return { supported: false, reason: "local_build", targetPath: null };
  if (opts.platform === "darwin") {
    const bundlePath = resolveMacAppBundlePath(opts.execPath);
    if (!bundlePath) return { supported: false, reason: "unwritable_dir", targetPath: null };
    if (bundlePath.startsWith("/Volumes/")) return { supported: false, reason: "readonly_volume", targetPath: bundlePath };
    if (!isWritable(path.posix.dirname(bundlePath)) || !isWritable(bundlePath)) {
      return { supported: false, reason: "unwritable_dir", targetPath: bundlePath };
    }
    return { supported: true, reason: null, targetPath: bundlePath };
  }
  if (opts.platform === "win32") return { supported: true, reason: null, targetPath: opts.execPath };
  if (opts.platform === "linux") {
    const appImage = env.APPIMAGE?.trim();
    if (!appImage) return { supported: false, reason: "external_package", targetPath: null };
    const resolved = path.resolve(appImage);
    if (!isWritable(path.dirname(resolved))) return { supported: false, reason: "unwritable_dir", targetPath: resolved };
    return { supported: true, reason: null, targetPath: resolved };
  }
  return { supported: false, reason: "unsupported_arch", targetPath: null };
}

export function selectPlatformAsset(
  assets: GithubReleaseAsset[],
  platform: NodeJS.Platform,
  arch: string,
  env: NodeJS.ProcessEnv = process.env,
): { asset: GithubReleaseAsset | null; unsupportedReason: UpdateDisabledReason | null } {
  const desktopAssets = assets.filter((a) => /^Zeno-/i.test(a.name));
  if (platform === "darwin") {
    const archTokens = arch === "arm64"
      ? ["-mac-arm64.", "-mac-universal."]
      : arch === "x64"
        ? ["-mac-x64.", "-mac-universal."]
        : [];
    for (const token of archTokens) {
      const zip = desktopAssets.find((a) => a.name.includes(token) && a.name.endsWith(".zip"));
      if (zip) return { asset: zip, unsupportedReason: null };
      const dmg = desktopAssets.find((a) => a.name.includes(token) && a.name.endsWith(".dmg"));
      if (dmg) return { asset: dmg, unsupportedReason: null };
    }
    return { asset: null, unsupportedReason: "unsupported_arch" };
  }
  if (platform === "win32") {
    const token = arch === "arm64" ? "-win-arm64.exe" : arch === "x64" ? "-win-x64.exe" : "";
    const exe = token ? desktopAssets.find((a) => a.name.endsWith(token)) ?? null : null;
    return { asset: exe, unsupportedReason: exe ? null : "unsupported_arch" };
  }
  if (platform === "linux") {
    if (!env.APPIMAGE?.trim()) return { asset: null, unsupportedReason: "external_package" };
    const tokens = arch === "x64"
      ? ["-linux-x86_64.AppImage", "-linux-x64.AppImage"]
      : arch === "arm64"
        ? ["-linux-arm64.AppImage", "-linux-aarch64.AppImage"]
        : [];
    const found = desktopAssets.find((a) => tokens.some((tk) => a.name.endsWith(tk))) ?? null;
    return { asset: found, unsupportedReason: found ? null : "unsupported_arch" };
  }
  return { asset: null, unsupportedReason: "unsupported_arch" };
}

/** Strip the trailing `--- \n ### Downloads / 下载说明` boilerplate from GitHub Release body for concise inline display. */
export function cleanReleaseNotesBody(rawBody: string | null | undefined): string | null {
  const text = String(rawBody ?? "").replace(/\r\n/g, "\n").trim();
  if (!text) return null;
  const splitIdx = text.search(/\n---\s*\n+###\s+Downloads\b/i);
  const trimmed = (splitIdx >= 0 ? text.slice(0, splitIdx) : text)
    .replace(/^##\s+Zeno\s+v?[0-9A-Za-z.-]+\s*\n+/i, "")
    .trim();
  return trimmed || text;
}
