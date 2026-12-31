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

/** Prefer the full Windows PowerShell 5.1 binary path so spawning does not depend on PATH. */
export function resolveWindowsPowerShell(
  env: NodeJS.ProcessEnv = process.env,
  existsSync: (p: string) => boolean = fs.existsSync,
): string {
  const root = (env.SystemRoot || env.WINDIR || "").trim();
  if (!root) return "powershell.exe";
  const candidate = path.win32.join(root, "System32", "WindowsPowerShell", "v1.0", "powershell.exe");
  return existsSync(candidate) ? candidate : "powershell.exe";
}

/** Persistent log outside the temporary update directory so failed installs leave a trace after cleanup. */
export function resolveWindowsUpdateLogPath(
  env: NodeJS.ProcessEnv = process.env,
  fallbackTmpDir = "",
): string {
  const localAppData = (env.LOCALAPPDATA || "").trim();
  if (localAppData) return path.win32.join(localAppData, "Zeno", "update-install.log");
  const temp = (env.TEMP || env.TMP || fallbackTmpDir || "").trim();
  return temp ? path.win32.join(temp, "zeno-update-install.log") : "zeno-update-install.log";
}

export function buildWindowsUpdateSpawnArgs(opts: {
  scriptPath: string;
  oldPid: number;
  installerPath: string;
  targetExe: string;
  workDir: string;
  logPath: string;
}): string[] {
  const trimTrailingSlash = (p: string) => (p.length > 3 ? p.replace(/[\\/]+$/, "") : p);
  return [
    "-NoProfile",
    "-NonInteractive",
    "-WindowStyle",
    "Hidden",
    "-ExecutionPolicy",
    "Bypass",
    "-File",
    opts.scriptPath,
    "-OldPid",
    String(opts.oldPid),
    "-Installer",
    opts.installerPath,
    "-TargetExe",
    opts.targetExe,
    "-WorkDir",
    trimTrailingSlash(opts.workDir),
    "-LogPath",
    opts.logPath,
  ];
}

/** PowerShell 5.1-compatible script that waits for all processes under the install folder to exit, runs the NSIS
 *  upgrade silently with matching scope and `/D=` target, falls back to the interactive installer on failure, and
 *  relaunches the app. Kept pure ASCII so Windows PowerShell's default script encoding parses it without a BOM. */
export function buildWindowsUpdateScript(): string {
  return [
    "param(",
    "  [int]$OldPid,",
    "  [string]$Installer,",
    "  [string]$TargetExe,",
    "  [string]$WorkDir,",
    "  [string]$LogPath",
    ")",
    "$ErrorActionPreference = 'Continue'",
    "$TempDir = [System.IO.Path]::GetTempPath()",
    "try { Set-Location -LiteralPath $TempDir } catch {}",
    "$InstallDir = Split-Path -Parent $TargetExe",
    "$InstallDirArg = if ($InstallDir.Length -gt 3) { $InstallDir.TrimEnd('\\') } else { $InstallDir }",
    "$InstallPrefix = if ($InstallDir.EndsWith('\\')) { $InstallDir } else { $InstallDir + '\\' }",
    "",
    "function Write-Log([string]$msg) {",
    "  if (-not $LogPath) { return }",
    "  try {",
    "    $dir = Split-Path -Parent $LogPath",
    "    if ($dir -and -not (Test-Path -LiteralPath $dir)) {",
    "      New-Item -ItemType Directory -Path $dir -Force | Out-Null",
    "    }",
    "    Add-Content -LiteralPath $LogPath -Value \"[$(Get-Date -Format 'yyyy-MM-ddTHH:mm:ss.fffK')] $msg\" -Encoding UTF8",
    "  } catch {}",
    "}",
    "",
    "function Get-ExeStamp([string]$exe) {",
    "  if (-not $exe -or -not (Test-Path -LiteralPath $exe)) { return '' }",
    "  try {",
    "    $item = Get-Item -LiteralPath $exe -ErrorAction Stop",
    "    return \"$($item.Length):$($item.LastWriteTimeUtc.Ticks):$($item.VersionInfo.ProductVersion)\"",
    "  } catch {",
    "    return ''",
    "  }",
    "}",
    "",
    "function Get-InstallDirProcesses {",
    "  try {",
    "    return @(Get-CimInstance -ClassName Win32_Process -ErrorAction Stop | Where-Object {",
    "      $_.ProcessId -ne $PID -and $_.ExecutablePath -and $_.ExecutablePath.StartsWith($InstallPrefix, [System.StringComparison]::OrdinalIgnoreCase)",
    "    } | ForEach-Object { @{ Id = [int]$_.ProcessId; Name = [string]$_.Name } })",
    "  } catch {",
    "    try {",
    "      return @(Get-Process -ErrorAction SilentlyContinue | Where-Object {",
    "        $_.Id -ne $PID -and $_.Path -and $_.Path.StartsWith($InstallPrefix, [System.StringComparison]::OrdinalIgnoreCase)",
    "      } | ForEach-Object { @{ Id = [int]$_.Id; Name = [string]$_.ProcessName } })",
    "    } catch {",
    "      return @()",
    "    }",
    "  }",
    "}",
    "",
    "function Get-InstallScope([string]$dir) {",
    "  $norm = if ($dir.Length -gt 3) { $dir.TrimEnd('\\') } else { $dir }",
    "  $prefix = if ($norm.EndsWith('\\')) { $norm } else { $norm + '\\' }",
    "  foreach ($entry in @(",
    "    @{ Path = 'HKLM:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*'; Scope = '/allusers' },",
    "    @{ Path = 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*'; Scope = '/currentuser' }",
    "  )) {",
    "    try {",
    "      $hit = Get-ItemProperty -Path $entry.Path -ErrorAction SilentlyContinue | Where-Object {",
    "        ($_.InstallLocation -is [string] -and $_.InstallLocation.TrimEnd('\\').Equals($norm, [System.StringComparison]::OrdinalIgnoreCase)) -or",
    "        ($_.UninstallString -is [string] -and $_.UninstallString.IndexOf($prefix, [System.StringComparison]::OrdinalIgnoreCase) -ge 0)",
    "      } | Select-Object -First 1",
    "      if ($hit) { return $entry.Scope }",
    "    } catch {}",
    "  }",
    "  foreach ($pf in @($env:ProgramFiles, ${env:ProgramFiles(x86)})) {",
    "    if ($pf -and $norm.StartsWith($pf.TrimEnd('\\') + '\\', [System.StringComparison]::OrdinalIgnoreCase)) {",
    "      return '/allusers'",
    "    }",
    "  }",
    "  return '/currentuser'",
    "}",
    "",
    "function Launch-App([string]$exe) {",
    "  if (-not $exe -or -not (Test-Path -LiteralPath $exe)) { return $false }",
    "  try {",
    "    $wd = Split-Path -Parent $exe",
    "    Start-Process -FilePath $exe -WorkingDirectory $wd | Out-Null",
    "    return $true",
    "  } catch {",
    "    Write-Log \"failed to launch ${exe}: $($_.Exception.Message)\"",
    "    return $false",
    "  }",
    "}",
    "",
    "$beforeStamp = Get-ExeStamp $TargetExe",
    "Write-Log \"start oldPid=$OldPid installDir=$InstallDirArg installer=$Installer before=$beforeStamp\"",
    "try { Wait-Process -Id $OldPid -Timeout 20 -ErrorAction SilentlyContinue } catch {}",
    "",
    "$waitDeadline = (Get-Date).AddSeconds(6)",
    "while ((Get-Date) -lt $waitDeadline) {",
    "  if ((Get-InstallDirProcesses).Count -eq 0) { break }",
    "  Start-Sleep -Milliseconds 250",
    "}",
    "$lingering = Get-InstallDirProcesses",
    "if ($lingering.Count -gt 0) {",
    "  Write-Log ('stopping lingering processes: ' + (($lingering | ForEach-Object { \"$($_.Name):$($_.Id)\" }) -join ', '))",
    "  foreach ($p in $lingering) {",
    "    try { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue } catch {}",
    "  }",
    "  $killDeadline = (Get-Date).AddSeconds(4)",
    "  while ((Get-Date) -lt $killDeadline) {",
    "    if ((Get-InstallDirProcesses).Count -eq 0) { break }",
    "    Start-Sleep -Milliseconds 250",
    "  }",
    "}",
    "Start-Sleep -Milliseconds 300",
    "",
    "$scopeArg = Get-InstallScope $InstallDirArg",
    "$commonArgs = \"--updated $scopeArg /D=$InstallDirArg\"",
    "$silentArgs = \"/S $commonArgs\"",
    "Write-Log \"running silent installer args=$silentArgs\"",
    "",
    "$silentOk = $false",
    "try {",
    "  $proc = Start-Process -FilePath $Installer -ArgumentList $silentArgs -WorkingDirectory $TempDir -Wait -PassThru -ErrorAction Stop",
    "  $exitCode = if ($null -ne $proc) { $proc.ExitCode } else { -1 }",
    "  $afterStamp = Get-ExeStamp $TargetExe",
    "  Write-Log \"silent installer exitCode=$exitCode after=$afterStamp\"",
    "  if ($exitCode -eq 0 -and $afterStamp -and $afterStamp -ne $beforeStamp) {",
    "    $silentOk = $true",
    "  }",
    "} catch {",
    "  Write-Log \"silent installer threw: $($_.Exception.Message)\"",
    "}",
    "",
    "if ($silentOk) {",
    "  $launched = Launch-App $TargetExe",
    "  Write-Log \"relaunch target=$TargetExe launched=$launched\"",
    "} else {",
    "  Write-Log \"falling back to interactive installer args=$commonArgs\"",
    "  $interactiveOk = $false",
    "  try {",
    "    $uiProc = Start-Process -FilePath $Installer -ArgumentList $commonArgs -WorkingDirectory $TempDir -Wait -PassThru -ErrorAction Stop",
    "    $uiExit = if ($null -ne $uiProc) { $uiProc.ExitCode } else { -1 }",
    "    $afterUiStamp = Get-ExeStamp $TargetExe",
    "    Write-Log \"interactive installer exitCode=$uiExit after=$afterUiStamp\"",
    "    $interactiveOk = ($uiExit -eq 0 -and $afterUiStamp -and $afterUiStamp -ne $beforeStamp)",
    "  } catch {",
    "    Write-Log \"interactive installer threw: $($_.Exception.Message)\"",
    "  }",
    "  if (-not $interactiveOk) {",
    "    $launched = Launch-App $TargetExe",
    "    Write-Log \"fallback relaunch target=$TargetExe launched=$launched\"",
    "  }",
    "}",
    "",
    "try { Remove-Item -LiteralPath $WorkDir -Recurse -Force -ErrorAction SilentlyContinue } catch {}",
    "",
  ].join("\r\n");
}
