import { execFile, spawn, type SpawnOptions } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { promisify } from "node:util";
import {
  buildWindowsUpdateScript,
  buildWindowsUpdateSpawnArgs,
  cleanReleaseNotesBody,
  compareSemver,
  detectInstallSupport,
  extractAssetExpectedSha256,
  isVersionSkipped,
  parseSemver,
  parseSha256Sums,
  resolveMacAppBundlePath,
  resolveWindowsPowerShell,
  resolveWindowsUpdateLogPath,
  selectPlatformAsset,
  type GithubReleaseAsset,
  type GithubReleasePayload,
  type UpdateEvent,
  type UpdateState,
} from "./updaterRules";

export * from "./updaterRules";

const execFileAsync = promisify(execFile);
const STARTUP_CHECK_DELAY_MS = 8_000;
const PERIODIC_CHECK_INTERVAL_MS = 6 * 60 * 60 * 1_000;

/** Only the instance that acquired the lock and finished bootstrap can release the backup. */
export function confirmMacUpdate(): void {
  if (process.platform !== "darwin") return;
  const arg = process.argv.find((value) => /^--zeno-update=\.zeno-update\.[a-zA-Z0-9]{6}$/.test(value));
  if (!arg) return;
  const bundle = resolveMacAppBundlePath(process.execPath);
  if (!bundle) return;
  const directory = arg.slice("--zeno-update=".length);
  try {
    fs.writeFileSync(path.join(path.dirname(bundle), directory, "ready"), "", { flag: "wx" });
  } catch { /* The helper keeps the backup if it cannot confirm startup. */ }
}

function spawnDetached(command: string, args: string[], options: SpawnOptions): Promise<void> {
  return new Promise((resolve, reject) => {
    const child = spawn(command, args, options);
    let settled = false;
    child.once("error", (err) => {
      if (settled) return;
      settled = true;
      reject(err);
    });
    child.once("spawn", () => {
      if (settled) return;
      settled = true;
      child.unref();
      resolve();
    });
  });
}

export interface ZenoUpdaterOptions {
  currentVersion: string;
  /** See `isLocalBuild`. */
  localBuild: boolean;
  isPackaged: boolean;
  platform?: NodeJS.Platform;
  arch?: string;
  execPath?: string;
  env?: NodeJS.ProcessEnv;
  repo?: string;
  initialAutoCheck: boolean;
  initialSkippedVersion?: string;
  fetchFn?: typeof fetch;
  onStateChange?: (state: UpdateState) => void;
  onEvent?: (event: UpdateEvent) => void;
  onSkippedVersionChange?: (version: string | undefined) => void;
  onQuitForInstall: () => void;
}

interface StagedPayload {
  version: string;
  workDir: string;
  payloadPath: string;
  targetPath: string;
}

export class ZenoUpdater {
  private readonly opts: Required<Pick<ZenoUpdaterOptions, "currentVersion" | "localBuild" | "isPackaged">> & {
    platform: NodeJS.Platform;
    arch: string;
    execPath: string;
    env: NodeJS.ProcessEnv;
    repo: string;
    fetchFn: typeof fetch;
    onStateChange?: (state: UpdateState) => void;
    onEvent?: (event: UpdateEvent) => void;
    onSkippedVersionChange?: (version: string | undefined) => void;
    onQuitForInstall: () => void;
  };
  private state: Omit<UpdateState, "pending">;
  private skippedVersion: string | undefined;
  private latestAsset: GithubReleaseAsset | null = null;
  private sumsAsset: GithubReleaseAsset | null = null;
  private staged: StagedPayload | null = null;
  private startupTimer: NodeJS.Timeout | null = null;
  private periodicTimer: NodeJS.Timeout | null = null;
  private check: { silent: boolean; done: Promise<UpdateState> } | null = null;
  private downloadAbort: AbortController | null = null;

  constructor(options: ZenoUpdaterOptions) {
    const platform = options.platform ?? process.platform;
    const arch = options.arch ?? process.arch;
    const execPath = options.execPath ?? process.execPath;
    const env = options.env ?? process.env;
    const repo = (env.ZENO_UPDATE_REPO?.trim() || options.repo || "").trim();
    this.opts = {
      currentVersion: options.currentVersion,
      localBuild: options.localBuild,
      isPackaged: options.isPackaged,
      platform,
      arch,
      execPath,
      env,
      repo,
      fetchFn: options.fetchFn ?? globalThis.fetch,
      onStateChange: options.onStateChange,
      onEvent: options.onEvent,
      onSkippedVersionChange: options.onSkippedVersionChange,
      onQuitForInstall: options.onQuitForInstall,
    };
    this.skippedVersion = options.initialSkippedVersion;
    const support = detectInstallSupport({
      isPackaged: options.isPackaged,
      localBuild: options.localBuild,
      platform,
      execPath,
      env,
    });
    this.state = {
      status: "idle",
      currentVersion: options.currentVersion,
      autoCheck: options.initialAutoCheck,
      latestVersion: null,
      releaseTag: null,
      releaseUrl: null,
      releaseNotes: null,
      publishedAt: null,
      assetName: null,
      assetSize: null,
      downloadedBytes: 0,
      totalBytes: 0,
      lastCheckedAt: null,
      installSupported: support.supported,
      installDisabledReason: support.reason,
      error: null,
    };
  }

  getState(): UpdateState {
    const { status, latestVersion } = this.state;
    const newer = status === "available" || status === "downloading" || status === "downloaded" || status === "installing";
    return { ...this.state, pending: newer && latestVersion !== null && !isVersionSkipped(latestVersion, this.skippedVersion) };
  }

  /** Until a higher version is out, or the owner downloads this one after all. */
  skipVersion(): void {
    if (this.state.status === "available" && this.state.latestVersion) this.setSkippedVersion(this.state.latestVersion);
  }

  private setSkippedVersion(version: string | undefined): void {
    if (this.skippedVersion === version) return;
    this.skippedVersion = version;
    this.opts.onSkippedVersionChange?.(version);
    this.opts.onStateChange?.(this.getState());
  }

  private isBusy(): boolean {
    return this.state.status === "downloading" || this.state.status === "installing";
  }

  startBackgroundChecks(): void {
    this.stopBackgroundChecks();
    if (!this.state.autoCheck || !this.opts.isPackaged || !this.opts.repo) return;
    this.startupTimer = setTimeout(() => {
      this.startupTimer = null;
      void this.checkForUpdates({ silent: true });
    }, STARTUP_CHECK_DELAY_MS);
    this.startupTimer.unref?.();
    this.periodicTimer = setInterval(() => {
      if (this.state.autoCheck) void this.checkForUpdates({ silent: true });
    }, PERIODIC_CHECK_INTERVAL_MS);
    this.periodicTimer.unref?.();
  }

  stopBackgroundChecks(): void {
    if (this.startupTimer) { clearTimeout(this.startupTimer); this.startupTimer = null; }
    if (this.periodicTimer) { clearInterval(this.periodicTimer); this.periodicTimer = null; }
  }

  setAutoCheck(enabled: boolean): UpdateState {
    this.patchState({ autoCheck: enabled });
    if (enabled) this.startBackgroundChecks();
    else this.stopBackgroundChecks();
    return this.getState();
  }

  dispose(): void {
    this.stopBackgroundChecks();
    this.downloadAbort?.abort();
    this.cleanupStaged();
  }

  private patchState(patch: Partial<Omit<UpdateState, "pending">>): void {
    this.state = { ...this.state, ...patch };
    this.opts.onStateChange?.(this.getState());
  }

  private cleanupStaged(): void {
    if (!this.staged) return;
    try { fs.rmSync(this.staged.workDir, { recursive: true, force: true }); } catch { /* ignore */ }
    this.staged = null;
  }

  /** `silent`: nobody asked for it. It neither shows that it runs nor that it failed. */
  async checkForUpdates({ silent = false }: { silent?: boolean } = {}): Promise<UpdateState> {
    if (this.isBusy()) return this.getState();
    if (this.check) {
      if (!silent && this.check.silent) {
        this.check.silent = false;
        this.showChecking();
      }
      return this.check.done;
    }
    const known = this.state.status;
    const check = { silent, done: Promise.resolve(this.getState()) };
    this.check = check;
    if (!silent) this.showChecking();
    check.done = this.runCheck(check, known).finally(() => { this.check = null; });
    return check.done;
  }

  private showChecking(): void {
    this.patchState(this.staged ? { error: null } : { status: "checking", error: null });
  }

  /** `known` is the status before the check: a failure does not forget a newer version. */
  private async runCheck(check: { silent: boolean }, known: UpdateState["status"]): Promise<UpdateState> {
    try {
      if (!this.opts.repo) throw new Error("Release repository is not configured for this local build (set ZENO_UPDATE_REPO).");
      const apiUrl = `https://api.github.com/repos/${this.opts.repo}/releases/latest`;
      const res = await this.opts.fetchFn(apiUrl, {
        headers: {
          Accept: "application/vnd.github+json",
          "User-Agent": `Zeno-Desktop/${this.opts.currentVersion}`,
          "X-GitHub-Api-Version": "2022-11-28",
        },
        signal: AbortSignal.timeout(15_000),
      });
      if (!res.ok) throw new Error(`GitHub Releases HTTP ${res.status}`);
      const release = (await res.json()) as GithubReleasePayload;
      // The owner started a download of what was known before.
      if (this.isBusy()) return this.getState();
      const tag = String(release.tag_name ?? "").trim();
      const latestVersion = tag.replace(/^v/i, "");
      if (!parseSemver(latestVersion)) throw new Error(`Invalid release version tag: ${tag || "(empty)"}`);

      const nowIso = new Date().toISOString();
      const cmp = compareSemver(latestVersion, this.opts.currentVersion);
      const assets = Array.isArray(release.assets) ? release.assets : [];
      const baseSupport = detectInstallSupport({
        isPackaged: this.opts.isPackaged,
        localBuild: this.opts.localBuild,
        platform: this.opts.platform,
        execPath: this.opts.execPath,
        env: this.opts.env,
      });
      const picked = selectPlatformAsset(assets, this.opts.platform, this.opts.arch, this.opts.env);
      const installSupported = baseSupport.supported && Boolean(picked.asset);
      const installDisabledReason = baseSupport.reason ?? picked.unsupportedReason;

      if (cmp <= 0) {
        this.cleanupStaged();
        this.latestAsset = null;
        this.sumsAsset = null;
        this.patchState({
          status: "up_to_date",
          latestVersion,
          releaseTag: tag,
          releaseUrl: release.html_url || `https://github.com/${this.opts.repo}/releases`,
          releaseNotes: cleanReleaseNotesBody(release.body),
          publishedAt: release.published_at ?? null,
          assetName: null,
          assetSize: null,
          downloadedBytes: 0,
          totalBytes: 0,
          lastCheckedAt: nowIso,
          installSupported,
          installDisabledReason,
          error: null,
        });
        return this.getState();
      }

      if (this.staged && this.staged.version !== latestVersion) this.cleanupStaged();
      this.latestAsset = picked.asset;
      this.sumsAsset = assets.find((a) => a.name === "SHA256SUMS.txt") ?? null;
      const alreadyStaged = this.staged?.version === latestVersion;

      this.patchState({
        status: alreadyStaged ? "downloaded" : "available",
        latestVersion,
        releaseTag: tag,
        releaseUrl: release.html_url || `https://github.com/${this.opts.repo}/releases/tag/${tag}`,
        releaseNotes: cleanReleaseNotesBody(release.body),
        publishedAt: release.published_at ?? null,
        assetName: picked.asset?.name ?? null,
        assetSize: picked.asset?.size ?? null,
        downloadedBytes: alreadyStaged ? (picked.asset?.size ?? this.state.downloadedBytes) : 0,
        totalBytes: picked.asset?.size ?? 0,
        lastCheckedAt: nowIso,
        installSupported,
        installDisabledReason,
        error: null,
      });

      this.opts.onEvent?.({ type: "found", origin: check.silent ? "background" : "owner" });
      return this.getState();
    } catch (err) {
      if (check.silent || this.isBusy()) return this.getState();
      this.patchState({
        status: this.staged ? "downloaded" : known === "available" ? known : "error",
        error: err instanceof Error ? err.message : String(err),
        lastCheckedAt: new Date().toISOString(),
      });
      return this.getState();
    }
  }

  async downloadUpdate(): Promise<UpdateState> {
    if (this.state.status !== "available") return this.getState();
    this.setSkippedVersion(undefined);
    const asset = this.latestAsset;
    const targetVersion = this.state.latestVersion;
    const support = detectInstallSupport({
      isPackaged: this.opts.isPackaged,
      localBuild: this.opts.localBuild,
      platform: this.opts.platform,
      execPath: this.opts.execPath,
      env: this.opts.env,
    });
    if (!support.supported || !support.targetPath || !asset || !targetVersion) {
      this.patchState({
        installSupported: false,
        installDisabledReason: support.reason ?? this.state.installDisabledReason ?? "unsupported_arch",
        error: "Automatic in-place update is not available for this installation.",
      });
      return this.getState();
    }

    this.cleanupStaged();
    const workDir = fs.mkdtempSync(path.join(os.tmpdir(), "zeno-update-"));
    const abort = new AbortController();
    this.downloadAbort = abort;
    this.patchState({ status: "downloading", downloadedBytes: 0, totalBytes: asset.size || 0, error: null });

    try {
      let sumsMap: Map<string, string> | null = null;
      if (this.sumsAsset) {
        const sumsRes = await this.opts.fetchFn(this.sumsAsset.browser_download_url, {
          headers: { "User-Agent": `Zeno-Desktop/${this.opts.currentVersion}` },
          signal: abort.signal,
        });
        if (!sumsRes.ok) throw new Error(`Failed to fetch SHA256SUMS.txt (HTTP ${sumsRes.status})`);
        sumsMap = parseSha256Sums(await sumsRes.text());
      }
      const expectedSha256 = extractAssetExpectedSha256(asset, sumsMap);
      if (!expectedSha256) throw new Error(`Missing SHA-256 checksum for ${asset.name}`);

      const assetPath = path.join(workDir, path.basename(asset.name));
      const res = await this.opts.fetchFn(asset.browser_download_url, {
        headers: { "User-Agent": `Zeno-Desktop/${this.opts.currentVersion}` },
        signal: abort.signal,
      });
      if (!res.ok || !res.body) throw new Error(`Download failed (HTTP ${res.status})`);

      const contentLen = Number(res.headers.get("content-length") || 0) || asset.size || 0;
      const hash = crypto.createHash("sha256");
      const out = fs.createWriteStream(assetPath);
      let downloaded = 0;
      let lastEmit = 0;

      const reader = res.body.getReader();
      try {
        for (;;) {
          const { done, value } = await reader.read();
          if (done) break;
          if (value && value.byteLength > 0) {
            const chunk = Buffer.from(value.buffer, value.byteOffset, value.byteLength);
            hash.update(chunk);
            downloaded += chunk.length;
            if (!out.write(chunk)) {
              await new Promise<void>((resolve, reject) => {
                out.once("drain", resolve);
                out.once("error", reject);
              });
            }
            const now = Date.now();
            if (now - lastEmit >= 80) {
              lastEmit = now;
              this.patchState({ downloadedBytes: downloaded, totalBytes: Math.max(contentLen, downloaded) });
            }
          }
        }
      } finally {
        await new Promise<void>((resolve, reject) => {
          out.end(() => resolve());
          out.once("error", reject);
        });
      }

      const actualSha256 = hash.digest("hex").toLowerCase();
      if (actualSha256 !== expectedSha256) {
        throw new Error(`SHA-256 verification failed for ${asset.name} (expected ${expectedSha256.slice(0, 12)}…, got ${actualSha256.slice(0, 12)}…)`);
      }

      const payloadPath = await this.prepareDownloadedPayload(assetPath, workDir);
      this.staged = { version: targetVersion, workDir, payloadPath, targetPath: support.targetPath };
      this.patchState({ status: "downloaded", downloadedBytes: downloaded, totalBytes: downloaded, error: null });
      this.opts.onEvent?.({ type: "downloaded" });
      return this.getState();
    } catch (err) {
      try { fs.rmSync(workDir, { recursive: true, force: true }); } catch { /* ignore */ }
      this.patchState({ status: "available", downloadedBytes: 0, error: err instanceof Error ? err.message : String(err) });
      return this.getState();
    } finally {
      if (this.downloadAbort === abort) this.downloadAbort = null;
    }
  }

  private async prepareDownloadedPayload(assetPath: string, workDir: string): Promise<string> {
    if (this.opts.platform === "darwin") {
      const extractDir = path.join(workDir, "extracted");
      fs.mkdirSync(extractDir, { recursive: true });
      if (assetPath.toLowerCase().endsWith(".zip")) {
        await execFileAsync("ditto", ["-x", "-k", assetPath, extractDir]);
      } else if (assetPath.toLowerCase().endsWith(".dmg")) {
        const mountDir = path.join(workDir, "mnt");
        fs.mkdirSync(mountDir, { recursive: true });
        await execFileAsync("hdiutil", ["attach", "-nobrowse", "-readonly", "-mountpoint", mountDir, assetPath]);
        try {
          const appEntry = fs.readdirSync(mountDir).find((n) => n.toLowerCase().endsWith(".app"));
          if (!appEntry) throw new Error("No .app bundle found inside mounted DMG");
          await execFileAsync("ditto", [path.join(mountDir, appEntry), path.join(extractDir, appEntry)]);
        } finally {
          await execFileAsync("hdiutil", ["detach", mountDir, "-force"]).catch(() => {});
        }
      } else {
        throw new Error(`Unsupported macOS archive format: ${path.basename(assetPath)}`);
      }

      const appName = fs.readdirSync(extractDir).find((n) => n.toLowerCase().endsWith(".app"));
      if (!appName) throw new Error("Extracted update archive did not contain Zeno.app");
      const stagedApp = path.join(extractDir, appName);
      await execFileAsync("xattr", ["-cr", stagedApp]).catch(() => {});
      await execFileAsync("codesign", ["--verify", "--deep", "--strict", stagedApp]);
      try { fs.unlinkSync(assetPath); } catch { /* free archive space once extracted */ }
      return stagedApp;
    }
    if (this.opts.platform === "linux") {
      fs.chmodSync(assetPath, 0o755);
      return assetPath;
    }
    return assetPath;
  }

  async installUpdate(): Promise<{ ok: boolean; error?: string }> {
    if (!this.staged || this.state.status !== "downloaded") {
      return { ok: false, error: "Update package has not been downloaded yet." };
    }
    const { workDir, payloadPath, targetPath } = this.staged;
    if (!fs.existsSync(payloadPath)) {
      this.cleanupStaged();
      this.patchState({ status: "available", downloadedBytes: 0, error: "Staged update package is missing; please download again." });
      return { ok: false, error: "Staged update package is missing." };
    }

    this.patchState({ status: "installing", error: null });
    try {
      if (this.opts.platform === "darwin") {
        const scriptPath = path.join(workDir, "apply-update.sh");
        const script = fs.readFileSync(path.join(__dirname, "../../scripts/apply-mac-update.sh"));
        fs.writeFileSync(scriptPath, script, { mode: 0o700 });
        const logDir = path.join(os.homedir(), "Library", "Logs", "Zeno");
        fs.mkdirSync(logDir, { recursive: true });
        const log = fs.openSync(path.join(logDir, "update-install.log"), "a", 0o600);
        try {
          await spawnDetached("/bin/sh", [scriptPath, String(process.pid), payloadPath, targetPath], {
            cwd: os.tmpdir(),
            detached: true,
            stdio: ["ignore", log, log],
          });
        } finally {
          fs.closeSync(log);
        }
      } else if (this.opts.platform === "linux") {
        const scriptPath = path.join(workDir, "apply-update.sh");
        fs.writeFileSync(scriptPath, [
          "#!/bin/sh",
          'OLD_PID="$1"; STAGED_BIN="$2"; TARGET_BIN="$3"; WORK_DIR="$4"',
          'i=0; while kill -0 "$OLD_PID" 2>/dev/null && [ "$i" -lt 100 ]; do sleep 0.2; i=$((i + 1)); done',
          'NEW_TMP="${TARGET_BIN}.new.$$"',
          'if cp -f "$STAGED_BIN" "$NEW_TMP" && chmod 755 "$NEW_TMP" && mv -f "$NEW_TMP" "$TARGET_BIN"; then',
          '  rm -rf "$WORK_DIR"; "$TARGET_BIN" >/dev/null 2>&1 & exit 0',
          "fi",
          'rm -f "$NEW_TMP"; exit 1',
          "",
        ].join("\n"), { mode: 0o755 });
        await spawnDetached("/bin/sh", [scriptPath, String(process.pid), payloadPath, targetPath, workDir], {
          cwd: os.tmpdir(),
          detached: true,
          stdio: "ignore",
        });
      } else if (this.opts.platform === "win32") {
        const scriptPath = path.join(workDir, "apply-update.ps1");
        fs.writeFileSync(scriptPath, buildWindowsUpdateScript(), "utf-8");
        const powershellPath = resolveWindowsPowerShell(this.opts.env);
        const logPath = resolveWindowsUpdateLogPath(this.opts.env, os.tmpdir());
        const args = buildWindowsUpdateSpawnArgs({
          scriptPath,
          oldPid: process.pid,
          installerPath: payloadPath,
          targetExe: targetPath,
          workDir,
          logPath,
        });
        await spawnDetached(powershellPath, args, {
          cwd: os.tmpdir(),
          detached: true,
          stdio: "ignore",
          windowsHide: true,
        });
      } else {
        throw new Error(`Unsupported platform: ${this.opts.platform}`);
      }
      this.staged = null;
      this.opts.onQuitForInstall();
      return { ok: true };
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      this.patchState({ status: "downloaded", error: msg });
      return { ok: false, error: msg };
    }
  }
}
