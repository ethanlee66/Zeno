#!/usr/bin/env node
// Build, code-sign, and install /Applications/Zeno.app on macOS.
// Usage: node scripts/install-macos.mjs [--switch-from-launchd]
import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { buildBackend, maybeCreateLegacyAliases } from "./build-backend.mjs";
import { buildCalendarHelper, signCalendarHelper } from "./build-calendar-helper.mjs";
import { resolveSigningIdentity } from "./signing.mjs";
import { stageResources } from "./stage-resources.mjs";

const DESKTOP_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const CODE_DIR = path.resolve(DESKTOP_DIR, "..");
const TARGET_APP = "/Applications/Zeno.app";
const LEGACY_APP = "/Applications/Jarvis.app";
const sleepMs = (ms) => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);

function run(cmd, args, opts = {}) {
  const env = { ...(opts.env ?? process.env) };
  delete env.ELECTRON_RUN_AS_NODE;
  const res = spawnSync(cmd, args, { stdio: "inherit", ...opts, env });
  if (res.status !== 0) throw new Error(`Command failed (${res.status}): ${cmd} ${args.join(" ")}`);
}

/** `{ identity, adhoc }`: CSC_NAME, else the best installed certificate, else ad-hoc (`-`). */
function detectSigningIdentity() {
  return resolveSigningIdentity(process.env, () => execFileSync("security", ["find-identity", "-v", "-p", "codesigning"], { encoding: "utf-8" }));
}

function warnAdhoc() {
  console.warn([
    "",
    "WARNING: no code-signing identity found (and CSC_NAME is unset); falling back to ad-hoc signing.",
    "  - macOS ties privacy grants to the signature: the calendar permission may be requested again after each update.",
    "  - Gatekeeper: the app is ad-hoc signed and not notarized. That is fine for this locally built copy;",
    "    do not distribute it. To sign properly, install an Apple Development / Developer ID cert or set CSC_NAME.",
    "",
  ].join("\n"));
}

function findBuiltApp() {
  for (const dir of ["mac-arm64", "mac-universal", "mac"]) {
    const cand = path.join(DESKTOP_DIR, "release", dir, "Zeno.app");
    if (fs.existsSync(cand)) return cand;
  }
  throw new Error(`Built Zeno.app not found under ${path.join(DESKTOP_DIR, "release")}`);
}

function verifyCodesign(appPath, adhoc = false) {
  execFileSync("codesign", ["--verify", "--deep", "--strict", appPath], { stdio: "inherit" });
  const { stdout, stderr } = spawnSync("codesign", ["-dvvv", appPath], { encoding: "utf-8" });
  const info = `${stdout || ""}\n${stderr || ""}`;
  if (!adhoc && info.includes("Signature=adhoc")) throw new Error(`${appPath} is ad-hoc signed; persistent macOS TCC requires a real certificate.`);
  if (!info.includes("Identifier=com.jarvis.desktop")) throw new Error(`${appPath} missing Identifier=com.jarvis.desktop`);
  console.log(`Verified signature for ${appPath}: ${info.split(/\r?\n/).find((l) => l.startsWith("Authority=")) || "signed"}`);
}

function stopRunningZenoApp() {
  spawnSync("osascript", ["-e", 'tell application id "com.jarvis.desktop" to quit'], { stdio: "ignore" });
  const patterns = [`${TARGET_APP}/Contents/MacOS/Zeno`, `${LEGACY_APP}/Contents/MacOS/Jarvis`];
  for (const deadline = Date.now() + 6000; Date.now() < deadline; sleepMs(200)) {
    if (!patterns.some((p) => spawnSync("pgrep", ["-f", p], { stdio: "ignore" }).status === 0)) return;
  }
  for (const p of patterns) spawnSync("pkill", ["-TERM", "-f", p], { stdio: "ignore" });
}

function updateUserDesktopConfig() {
  const supportRoot = path.join(os.homedir(), "Library", "Application Support");
  const supportDir = path.join(supportRoot, "Zeno");
  const cfgPath = path.join(supportDir, "desktop-config.json");
  let existing = {};
  try {
    const readPath = fs.existsSync(cfgPath) ? cfgPath : path.join(supportRoot, "Jarvis", "desktop-config.json");
    const parsed = fs.existsSync(readPath) ? JSON.parse(fs.readFileSync(readPath, "utf-8")) : null;
    if (parsed && typeof parsed === "object") existing = parsed;
  } catch { /* fallback to defaults */ }
  const next = {
    port: 3721, shortcut: "CommandOrControl+Shift+J", launchAtLogin: true,
    closeToTray: true, releaseWindowOnHide: true, hideReleaseDelayMs: 300000,
    ...existing, codeDir: CODE_DIR,
  };
  fs.mkdirSync(supportDir, { recursive: true });
  const tmp = `${cfgPath}.${process.pid}.tmp`;
  fs.writeFileSync(tmp, `${JSON.stringify(next, null, 2)}\n`, "utf-8");
  fs.renameSync(tmp, cfgPath);
  console.log(`Updated desktop config: ${cfgPath}`);
}

if (process.platform !== "darwin") throw new Error("install-macos.mjs only runs on macOS");
const switchFromLaunchd = process.argv.includes("--switch-from-launchd");

console.log("1/5 Building native Rust backend, web console & Pi worker...");
const backendStatus = buildBackend(CODE_DIR);
if (backendStatus !== 0) throw new Error(`Backend build failed (${backendStatus})`);
maybeCreateLegacyAliases(CODE_DIR);
run("pnpm", ["--dir", path.join(CODE_DIR, "web"), "build"]);
// Fast Brain chat worker (pi-worker/dist is gitignored; stageResources copies it into the app).
run("pnpm", ["--dir", path.join(CODE_DIR, "pi-worker"), "install", "--frozen-lockfile"]);
run("pnpm", ["--dir", path.join(CODE_DIR, "pi-worker"), "build"]);

console.log("2/5 Compiling desktop main/preload & calendar helper...");
run(path.join(DESKTOP_DIR, "node_modules", ".bin", "tsc"), ["-p", "tsconfig.json"], { cwd: DESKTOP_DIR });
buildCalendarHelper();

console.log("3/5 Packaging & signing Zeno.app...");
const { identity, adhoc } = detectSigningIdentity();
if (adhoc) warnAdhoc(); else console.log(`Using signing identity: ${identity}`);
signCalendarHelper(identity);
stageResources();
const isPrivateCheckout = fs.existsSync(path.join(CODE_DIR, "backend", "src", "vault"));
const extraBuilderArgs = isPrivateCheckout ? ["-c.extraMetadata.zenoEdition=private"] : [];
if (adhoc) {
  // electron-builder skips signing; the whole bundle is then ad-hoc signed in one pass.
  const env = { ...process.env, CSC_IDENTITY_AUTO_DISCOVERY: "false" };
  delete env.CSC_NAME;
  run(path.join(DESKTOP_DIR, "node_modules", ".bin", "electron-builder"), ["--mac", "dir", "-c.mac.identity=null", ...extraBuilderArgs], { cwd: DESKTOP_DIR, env });
  run("codesign", ["--force", "--deep", "-s", "-", findBuiltApp()]);
} else {
  // A secure timestamp only matters for distribution, and costs a request to Apple per signed file.
  run(path.join(DESKTOP_DIR, "node_modules", ".bin", "electron-builder"), ["--mac", "dir", "-c.mac.timestamp=none", ...extraBuilderArgs], {
    cwd: DESKTOP_DIR,
    env: { ...process.env, CSC_NAME: identity, CSC_IDENTITY_AUTO_DISCOVERY: "true" },
  });
}
const builtApp = findBuiltApp();
verifyCodesign(builtApp, adhoc);

console.log(`4/5 Stopping previous Zeno/Jarvis app${switchFromLaunchd ? " & unloading launchd plists" : ""}...`);
stopRunningZenoApp();
const uninstallScript = path.join(CODE_DIR, "scripts", "uninstall_launchd.sh");
if (switchFromLaunchd && fs.existsSync(uninstallScript)) {
  run("bash", [uninstallScript], { cwd: CODE_DIR });
  sleepMs(800);
}

console.log(`5/5 Installing ${TARGET_APP}...`);
fs.rmSync(TARGET_APP, { recursive: true, force: true });
if (fs.existsSync(LEGACY_APP)) {
  fs.rmSync(LEGACY_APP, { recursive: true, force: true });
  console.log(`Removed legacy ${LEGACY_APP}`);
}
run("ditto", [builtApp, TARGET_APP]);
verifyCodesign(TARGET_APP, adhoc);
spawnSync("/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister", ["-u", builtApp], { stdio: "ignore" });
fs.rmSync(path.dirname(builtApp), { recursive: true, force: true });
console.log(`Cleaned staging bundle: ${path.dirname(builtApp)}`);
updateUserDesktopConfig();

if (switchFromLaunchd) {
  console.log(`Launching ${TARGET_APP}...`);
  run("open", [TARGET_APP]);
} else {
  console.log(`\nInstalled ${TARGET_APP}.\nNext steps:\n  1. If switching from launchd: bash ${uninstallScript}\n  2. Launch desktop app: open ${TARGET_APP}\n`);
}
