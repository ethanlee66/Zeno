#!/usr/bin/env node
// Release build of the Rust backend. Private checkouts build with the optional private features whose sources
// they carry (e.g. `--features wechat-vault` for the local WeChat snapshot); public exports build without.
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { RELEASE_BINARIES } from "./stage-resources.mjs";

const CODE_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..");

function privateOptionalTargets(codeDir) {
  const features = new Set();
  const extraBins = [];
  if (fs.existsSync(path.join(codeDir, "backend", "src", "vault"))) features.add("wechat-vault");
  try {
    const toml = fs.readFileSync(path.join(codeDir, "backend", "Cargo.toml"), "utf-8");
    const re = /\[\[bin\]\]\s*\nname\s*=\s*"([^"]+)"\s*\nrequired-features\s*=\s*\[([^\]]+)\]/g;
    for (const m of toml.matchAll(re)) {
      const binName = m[1];
      if (!fs.existsSync(path.join(codeDir, "backend", "src", "bin", `${binName}.rs`))) continue;
      extraBins.push(binName);
      for (const f of m[2].matchAll(/"([^"]+)"/g)) features.add(f[1]);
    }
  } catch { /* ignore */ }
  return { features: [...features], extraBins };
}

/** The binaries this checkout builds: the ones packaged in the app, then those of its private features. */
function backendBuildArgs(codeDir = CODE_DIR, manifestPath = path.join(codeDir, "backend", "Cargo.toml")) {
  const args = ["build", "--locked", "--release", "--manifest-path", manifestPath];
  const { features, extraBins } = privateOptionalTargets(codeDir);
  for (const bin of [...RELEASE_BINARIES, ...extraBins]) args.push("--bin", bin);
  if (features.length) args.push("--features", features.join(","));
  return args;
}

/** cargo exits with this code when the code does not compile. */
const CARGO_FAILED = 101;

/**
 * Builds the release binaries into `backend/target/release` and returns cargo's exit code. On a Mac with the `rcargo`
 * wrapper installed the compiling happens on its remote Mac and only the binaries come back; `rcargo` itself uses the
 * local cargo when no remote answers. `ZENO_BUILD_LOCAL=1` always compiles here.
 */
export function buildBackend(codeDir = CODE_DIR, { env = process.env, platform = process.platform, spawn = spawnSync } = {}) {
  const remote = platform === "darwin" && env.ZENO_BUILD_LOCAL !== "1" && spawn("rcargo", ["--help"], { stdio: "ignore", env }).status === 0;
  if (remote) {
    // rcargo copies the directory it runs in, and the backend embeds files from outside backend/ (prompts, templates).
    const args = backendBuildArgs(codeDir, "backend/Cargo.toml");
    const bins = args.filter((_, i) => args[i - 1] === "--bin");
    const pulls = bins.flatMap((bin) => ["--pull", `backend/target/release/${bin}`]);
    // rcargo turns incremental compilation on, which would optimise a release build less.
    const { status } = spawn("rcargo", [...pulls, ...args], { cwd: codeDir, stdio: "inherit", env: { ...env, RCARGO_INCREMENTAL: "0" } });
    if (status === 0 || status === CARGO_FAILED) return status;
    console.warn(`Remote build did not finish (exit ${status}); building on this Mac instead.`);
  }
  return spawn("cargo", backendBuildArgs(codeDir), { stdio: "inherit", env }).status ?? 1;
}

// Compat for deployments from before the rename (docs/MIGRATING.md): external MCP clients, launchd plists and scripts
// may still point at the former binary names. Opt-in via config/runtime.json `"legacy_aliases": true` or
// ZENO_LEGACY_ALIASES=1; each alias is a symlink to the new binary, replacing a stale pre-rename build output.
const LEGACY_BIN_PREFIX = "jarvis-";
export const ALIASED_BINARIES = ["sync", "status", "domains", "mcp", "runtime", "event-router"];

export function legacyAliasesEnabled(codeDir = CODE_DIR, env = process.env) {
  if (env.ZENO_LEGACY_ALIASES === "1") return true;
  try {
    const root = env.ZENO_ROOT?.trim() || codeDir;
    return JSON.parse(fs.readFileSync(path.join(root, "config", "runtime.json"), "utf-8"))?.legacy_aliases === true;
  } catch { return false; }
}

export function createLegacyAliases(codeDir = CODE_DIR, releaseDir = path.join(codeDir, "backend", "target", "release")) {
  if (process.platform === "win32") return [];
  const made = [];
  for (const name of ALIASED_BINARIES) {
    const target = `zeno-${name}`;
    if (!fs.existsSync(path.join(releaseDir, target))) continue;
    const alias = path.join(releaseDir, `${LEGACY_BIN_PREFIX}${name}`);
    fs.rmSync(alias, { force: true });
    fs.symlinkSync(target, alias);
    made.push(alias);
  }
  return made;
}

/** After a successful build: create the legacy aliases when enabled. */
export function maybeCreateLegacyAliases(codeDir = CODE_DIR) {
  if (!legacyAliasesEnabled(codeDir)) return;
  const made = createLegacyAliases(codeDir);
  if (made.length) console.log(`Legacy binary aliases: ${made.map((p) => path.basename(p)).join(", ")}`);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const status = buildBackend();
  if (status === 0) maybeCreateLegacyAliases();
  process.exit(status);
}
