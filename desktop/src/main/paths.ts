import { execFile } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { envCompat, LEGACY_CODE_DIR_NAME } from "./legacy";

/** Where the data root came from: `env` / `config` were chosen explicitly, `legacy` = single-dir owner setup, `default` = ~/ZenoData. */
export type DataRootSource = "env" | "config" | "legacy" | "default";
export interface WorkspaceLocation { codeDir: string; zenoRoot: string; rootSource: DataRootSource; bundled?: boolean }
export interface ResolveDataRootOptions { env?: NodeJS.ProcessEnv; codeDir: string; configuredRoot?: string; homeDir?: string }
export interface RuntimeSettings { extraPath: string[]; locale: string }
export interface ResolveWorkspaceOptions {
  env?: NodeJS.ProcessEnv; isPackaged: boolean; mainDir: string;
  resourcesPath?: string; platform?: NodeJS.Platform;
  configuredCodeDir?: string; configuredRoot?: string; homeDir?: string;
}

const STANDARD_PATHS: Record<string, string[]> = {
  darwin: ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"],
  linux: ["~/.local/bin", "~/.cargo/bin", "~/.local/share/pnpm", "~/.volta/bin", "/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"],
  win32: [
    "~/.local/bin", "~/.cargo/bin", "~/.volta/bin", "~/.opencode/bin", "~/.bun/bin",
    "~/scoop/shims", "~/AppData/Roaming/npm", "~/AppData/Local/pnpm",
    "~/AppData/Local/agy/bin", "~/AppData/Local/Microsoft/WinGet/Links",
  ],
};

export const BACKEND_BINARIES = ["zeno-server", "zeno-event-router", "zeno-sync", "zeno-mcp"] as const;

export function isValidWorkspaceDir(dir: string | undefined | null): boolean {
  if (!dir?.trim()) return false;
  try { return fs.existsSync(path.join(dir.trim(), "backend", "Cargo.toml")); } catch { return false; }
}

export function expandTilde(rawPath: string, homeDir = os.homedir()): string {
  const p = rawPath.trim();
  if (p === "~") return homeDir;
  return p.startsWith("~/") || p.startsWith("~\\") ? path.join(homeDir, p.slice(2)) : p;
}

/** Standalone packaged app bundle: `<resourcesPath>/bin/*` + `<resourcesPath>/web/dist/index.html`. */
export function isValidBundledResources(dir: string | undefined | null, platform: NodeJS.Platform = process.platform): boolean {
  if (!dir?.trim()) return false;
  const root = dir.trim();
  const suffix = platform === "win32" ? ".exe" : "";
  try {
    return fs.existsSync(path.join(root, "web", "dist", "index.html"))
      && BACKEND_BINARIES.every((name) => isExecutableFile(path.join(root, "bin", name + suffix), platform));
  } catch { return false; }
}

export function resolveWorkspace(opts: ResolveWorkspaceOptions): WorkspaceLocation | null {
  const env = opts.env ?? process.env;
  const homeDir = opts.homeDir ?? os.homedir();
  const platform = opts.platform ?? process.platform;
  const envCodeDir = envCompat(env, "CODE_DIR");
  if (isValidWorkspaceDir(envCodeDir)) {
    const codeDir = path.resolve(envCodeDir!.trim());
    return { codeDir, ...resolveDataRoot({ env, codeDir, configuredRoot: opts.configuredRoot, homeDir }) };
  }
  if (!opts.isPackaged) {
    const devDir = path.resolve(opts.mainDir, "../../..");
    if (isValidWorkspaceDir(devDir)) {
      return { codeDir: devDir, ...resolveDataRoot({ env, codeDir: devDir, configuredRoot: opts.configuredRoot, homeDir }) };
    }
  } else if (isValidBundledResources(opts.resourcesPath, platform)) {
    const codeDir = path.resolve(opts.resourcesPath!.trim());
    return { codeDir, bundled: true, ...resolveDataRoot({ env, codeDir, configuredRoot: opts.configuredRoot, homeDir }) };
  }
  const matched = [
    opts.configuredCodeDir,
    path.join(homeDir, "zeno"),
    path.join(homeDir, LEGACY_CODE_DIR_NAME),
  ].find((c) => isValidWorkspaceDir(c));
  if (!matched) return null;
  const codeDir = path.resolve(matched.trim());
  return { codeDir, ...resolveDataRoot({ env, codeDir, configuredRoot: opts.configuredRoot, homeDir }) };
}

export const DEFAULT_DATA_ROOT_NAME = "ZenoData";
export const defaultDataRoot = (homeDir = os.homedir()): string => path.join(homeDir, DEFAULT_DATA_ROOT_NAME);
export const isExplicitDataRoot = (source: DataRootSource): boolean => source === "env" || source === "config";

/** `dir` holds owner domain config (`config/domains.json`): marks a legacy code dir that doubles as the data root. */
export function hasDataRootConfig(dir: string): boolean {
  try { return fs.existsSync(path.join(dir, "config", "domains.json")); } catch { return false; }
}

/**
 * Markers of an initialized data root. A single-space root runs on the built-in default domain and may never get
 * `config/domains.json`, so the `CLAUDE.local.md` starter (seeded by every `zeno-runtime init-root`) counts too.
 * `config/brain.json` alone does not: init-root is idempotent, so a root missing its starter files just gets them.
 */
const DATA_ROOT_MARKERS = [["config", "domains.json"], ["CLAUDE.local.md"]] as const;

/** A data root is initialized (adopt it, skip `zeno-runtime init-root`) once any of `DATA_ROOT_MARKERS` exists. */
export function isInitializedDataRoot(dir: string): boolean {
  try { return DATA_ROOT_MARKERS.some((rel) => fs.existsSync(path.join(dir, ...rel))); } catch { return false; }
}

/** env ZENO_ROOT (or its legacy alias, see legacy.ts) → desktop-config `dataRoot` → code dir holding config/domains.json (legacy) → ~/ZenoData. */
export function resolveDataRoot(opts: ResolveDataRootOptions): { zenoRoot: string; rootSource: DataRootSource } {
  const env = opts.env ?? process.env;
  const homeDir = opts.homeDir ?? os.homedir();
  const fromEnv = envCompat(env, "ROOT");
  if (fromEnv) return { zenoRoot: path.resolve(expandTilde(fromEnv, homeDir)), rootSource: "env" };
  const configured = (opts.configuredRoot || "").trim();
  if (configured) return { zenoRoot: path.resolve(expandTilde(configured, homeDir)), rootSource: "config" };
  if (hasDataRootConfig(opts.codeDir)) return { zenoRoot: path.resolve(opts.codeDir), rootSource: "legacy" };
  return { zenoRoot: defaultDataRoot(homeDir), rootSource: "default" };
}

/**
 * First launch with no explicit root (`rootSource === "default"`): an existing ~/ZenoData that is already initialized
 * (see `isInitializedDataRoot`) is adopted silently (returned, to be saved as `dataRoot`); null means ask the owner.
 */
export function adoptExistingDefaultRoot(ws: { zenoRoot: string; rootSource: DataRootSource }): string | null {
  return ws.rootSource === "default" && isInitializedDataRoot(ws.zenoRoot) ? path.resolve(ws.zenoRoot) : null;
}

/** realpath of the deepest existing ancestor + the not-yet-created tail (so /tmp vs /private/tmp compare equal). */
function realOrResolved(p: string): string {
  let head = path.resolve(p);
  const tail: string[] = [];
  for (;;) {
    try { return path.join(fs.realpathSync(head), ...tail); } catch { /* not created yet */ }
    const parent = path.dirname(head);
    if (parent === head) return path.resolve(p);
    tail.unshift(path.basename(head));
    head = parent;
  }
}

/** A chosen data root may not be the code dir (or inside it) unless it already holds owner data (config/domains.json). */
export function checkDataRootChoice(chosen: string, codeDir: string): "ok" | "inside_code_dir" {
  const rel = path.relative(realOrResolved(codeDir), realOrResolved(chosen));
  const inside = rel === "" || (!rel.startsWith("..") && !path.isAbsolute(rel));
  return inside && !hasDataRootConfig(chosen) ? "inside_code_dir" : "ok";
}

export function readRuntimeJson(zenoRoot: string, homeDir = os.homedir()): RuntimeSettings {
  try {
    const file = path.join(zenoRoot, "config", "runtime.json");
    if (!fs.existsSync(file)) return { extraPath: [], locale: "" };
    const parsed = JSON.parse(fs.readFileSync(file, "utf-8"));
    const raw = parsed && typeof parsed === "object" ? parsed.extra_path : null;
    const list = Array.isArray(raw) ? raw : typeof raw === "string" ? [raw] : [];
    const locale = parsed && typeof parsed === "object" && typeof parsed.locale === "string" ? parsed.locale.trim() : "";
    return { extraPath: list.map((x: unknown) => String(x || "").trim()).filter(Boolean).map((x) => expandTilde(x, homeDir)), locale };
  } catch {
    return { extraPath: [], locale: "" };
  }
}

export function buildChildPath(
  zenoRoot: string, existingPath: string | undefined,
  platform: NodeJS.Platform = process.platform, homeDir = os.homedir(),
): string {
  const delim = platform === "win32" ? ";" : ":";
  const segments = [
    ...readRuntimeJson(zenoRoot, homeDir).extraPath,
    ...(STANDARD_PATHS[platform] ?? STANDARD_PATHS.linux).map((p) => expandTilde(p, homeDir)),
    ...(existingPath || "").split(delim).map((p) => p.trim()).filter(Boolean),
  ];
  const seen = new Set<string>();
  return segments.filter((s) => {
    const k = platform === "win32" ? s.toLowerCase() : s;
    return seen.has(k) ? false : (seen.add(k), true);
  }).join(delim);
}

function isExecutableFile(filePath: string, platform: NodeJS.Platform): boolean {
  try {
    if (!fs.statSync(filePath).isFile()) return false;
    if (platform !== "win32") fs.accessSync(filePath, fs.constants.X_OK);
    return true;
  } catch { return false; }
}

export function resolveBackendDir(
  codeDir: string, configuredDir?: string,
  platform: NodeJS.Platform = process.platform, env: NodeJS.ProcessEnv = process.env,
  resourcesPath?: string,
): string | null {
  const suffix = platform === "win32" ? ".exe" : "";
  for (const candidate of [
    envCompat(env, "BACKEND_DIR"),
    configuredDir,
    path.join(codeDir, "bin"),
    path.join(codeDir, "backend", "target", "release"),
    resourcesPath ? path.join(resourcesPath, "bin") : undefined,
  ]) {
    if (!candidate?.trim()) continue;
    const dir = path.resolve(expandTilde(candidate));
    if (BACKEND_BINARIES.every((name) => isExecutableFile(path.join(dir, name + suffix), platform))) return dir;
  }
  return null;
}

export const resolveAssetPath = (filename: string, isPackaged: boolean, resourcesPath: string, mainDir: string): string =>
  isPackaged ? path.join(resourcesPath, "assets", filename) : path.resolve(mainDir, "../../build", filename);

export type LocalFileErrorCode = "empty" | "invalid_chars" | "not_absolute" | "not_found";

export function resolveLocalFileCandidate(
  raw: string,
  platform: NodeJS.Platform = process.platform,
  homeDir = os.homedir(),
): { ok: true; path: string } | { ok: false; code: LocalFileErrorCode; candidate?: string } {
  let text = String(raw ?? "").trim();
  if (text.startsWith("<") && text.endsWith(">") && text.length >= 2) text = text.slice(1, -1);
  if (!text) return { ok: false, code: "empty" };
  if (/[\0\r\n]/.test(text)) return { ok: false, code: "invalid_chars" };
  let decoded = text;
  if (/^file:\/\//i.test(text)) {
    let rest = text.slice(7);
    if (/^localhost\//i.test(rest)) rest = rest.slice(9);
    try { decoded = decodeURIComponent(rest); } catch { decoded = rest; }
    if (platform === "win32" && /^\/[A-Za-z]:/.test(decoded)) decoded = decoded.slice(1);
  } else if (text.startsWith("~/") || text.startsWith("~\\")) {
    decoded = expandTilde(text, homeDir);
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
  if (!path.isAbsolute(candidates[0])) return { ok: false, code: "not_absolute" };
  for (const cand of candidates) {
    if (path.isAbsolute(cand) && fs.existsSync(cand)) return { ok: true, path: cand };
  }
  return { ok: false, code: "not_found", candidate: candidates[candidates.length - 1] };
}

export function tildifyPath(p: string, platform: NodeJS.Platform = process.platform, homeDir = os.homedir()): string {
  if (platform === "win32") return p;
  if (p === homeDir) return "~";
  return p.startsWith(homeDir + path.sep) ? `~${p.slice(homeDir.length)}` : p;
}

/** Best effort `zeno-runtime init-root` (idempotent skeleton + managed CLAUDE.md); output goes to state/init-root.log. */
export function runInitRootCommand(opts: { root: string; backendDir: string; codeDir: string; locale: string }): Promise<void> {
  const { root, backendDir, codeDir, locale } = opts;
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
    execFile(bin, ["init-root", "--root", root, "--locale", locale], {
      cwd: root, timeout: 60_000, windowsHide: true,
      env: { ...process.env, PATH: buildChildPath(root, process.env.PATH), ZENO_ROOT: root, ...(codeDir ? { ZENO_CODE_DIR: codeDir } : {}) },
    }, (err, stdout, stderr) => {
      if (err) log(`init-root failed: ${err.message}${stderr ? `\n${stderr.trim()}` : ""}`);
      else log(`init-root ok: ${stdout.trim()}`);
      resolve();
    });
  });
}
