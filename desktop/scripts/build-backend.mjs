#!/usr/bin/env node
// Release build of the Rust backend. Private checkouts that still carry the optional local WeChat
// snapshot sources build with `--features wechat-vault`; public exports build without.
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const CODE_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..");

export function backendBuildArgs(codeDir = CODE_DIR) {
  const args = ["build", "--locked", "--release", "--manifest-path", path.join(codeDir, "backend", "Cargo.toml")];
  if (fs.existsSync(path.join(codeDir, "backend", "src", "vault"))) args.push("--features", "wechat-vault");
  return args;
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
  const res = spawnSync("cargo", backendBuildArgs(), { stdio: "inherit" });
  if (res.status === 0) maybeCreateLegacyAliases();
  process.exit(res.status ?? 1);
}
