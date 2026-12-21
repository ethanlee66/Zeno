import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import { loadDesktopConfig, saveDesktopConfig } from "../main/config";
import { adoptExistingDefaultRoot, BACKEND_BINARIES, checkDataRootChoice, isExplicitDataRoot, isInitializedDataRoot, isValidBundledResources, resolveBackendDir, resolveDataRoot, resolveWorkspace } from "../main/paths";
import { buildChildEnv } from "../main/supervisor";

function withTempDir(fn: (dir: string) => void): void {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "zeno-desktop-dataroot-"));
  try { fn(dir); } finally { fs.rmSync(dir, { recursive: true, force: true }); }
}

/** Fake checkout (backend/Cargo.toml) under `<tmp>/code`, fake home under `<tmp>/home`; never the real HOME. */
function fixture(tmp: string, opts: { ownerData?: boolean } = {}): { code: string; home: string } {
  const code = path.join(tmp, "code");
  const home = path.join(tmp, "home");
  fs.mkdirSync(path.join(code, "backend"), { recursive: true });
  fs.writeFileSync(path.join(code, "backend", "Cargo.toml"), "");
  fs.mkdirSync(home, { recursive: true });
  if (opts.ownerData) {
    fs.mkdirSync(path.join(code, "config"), { recursive: true });
    fs.writeFileSync(path.join(code, "config", "domains.json"), "{}");
  }
  return { code, home };
}

const resolveWith = (code: string, home: string, env: NodeJS.ProcessEnv, configuredRoot?: string) =>
  resolveWorkspace({ env: { ZENO_CODE_DIR: code, ...env }, isPackaged: true, mainDir: "/nonexistent", homeDir: home, configuredRoot });

describe("desktop data root", () => {
  it("resolves env → configured dataRoot → legacy code dir → ~/ZenoData", () => {
    withTempDir((tmp) => {
      const { code, home } = fixture(tmp, { ownerData: true });
      const cfgRoot = path.join(tmp, "cfg-root");
      assert.deepEqual(resolveWith(code, home, { ZENO_ROOT: "~/env-root" }, cfgRoot),
        { codeDir: code, zenoRoot: path.join(home, "env-root"), rootSource: "env" });
      assert.deepEqual(resolveWith(code, home, { JARVIS_ROOT: path.join(tmp, "legacy-env") }, cfgRoot)?.rootSource, "env");
      assert.deepEqual(resolveWith(code, home, {}, cfgRoot), { codeDir: code, zenoRoot: cfgRoot, rootSource: "config" });
      assert.deepEqual(resolveWith(code, home, {}, "~/Data"), { codeDir: code, zenoRoot: path.join(home, "Data"), rootSource: "config" });
      // Legacy single-dir owner setup: the code dir already holds config/domains.json.
      assert.deepEqual(resolveWith(code, home, {}), { codeDir: code, zenoRoot: code, rootSource: "legacy" });
      fs.rmSync(path.join(code, "config"), { recursive: true });
      assert.deepEqual(resolveWith(code, home, {}), { codeDir: code, zenoRoot: path.join(home, "ZenoData"), rootSource: "default" });
      assert.deepEqual(resolveDataRoot({ env: {}, codeDir: code, configuredRoot: "  ", homeDir: home }).rootSource, "default");
      assert.deepEqual(["env", "config", "legacy", "default"].map((s) => isExplicitDataRoot(s as "env")), [true, true, false, false]);
    });
  });

  it("adopts an existing ~/ZenoData with config/domains.json on first launch instead of asking", () => {
    withTempDir((tmp) => {
      const { code, home } = fixture(tmp);
      const ws = resolveWith(code, home, {})!;
      assert.equal(ws.rootSource, "default");
      // Empty or missing ~/ZenoData: ask.
      assert.equal(adoptExistingDefaultRoot(ws), null);
      fs.mkdirSync(path.join(home, "ZenoData", "config"), { recursive: true });
      assert.equal(adoptExistingDefaultRoot(ws), null);
      // Initialized ~/ZenoData: reuse silently.
      fs.writeFileSync(path.join(home, "ZenoData", "config", "domains.json"), "{}");
      assert.equal(adoptExistingDefaultRoot(resolveWith(code, home, {})!), path.join(home, "ZenoData"));
      // Explicit or legacy roots are never replaced.
      for (const rootSource of ["env", "config", "legacy"] as const) {
        assert.equal(adoptExistingDefaultRoot({ zenoRoot: path.join(home, "ZenoData"), rootSource }), null);
      }
    });
  });

  it("adopts a single-space ~/ZenoData that never got config/domains.json", () => {
    withTempDir((tmp) => {
      const { code, home } = fixture(tmp);
      const data = path.join(home, "ZenoData");
      fs.mkdirSync(path.join(data, "config"), { recursive: true });
      assert.equal(isInitializedDataRoot(data), false);
      // Seeded by every `zeno-runtime init-root`.
      fs.writeFileSync(path.join(data, "CLAUDE.local.md"), "");
      assert.equal(isInitializedDataRoot(data), true);
      assert.equal(adoptExistingDefaultRoot(resolveWith(code, home, {})!), data);
      // The AI engine config alone does not count: init-root (idempotent) still seeds the starter files.
      fs.rmSync(path.join(data, "CLAUDE.local.md"));
      fs.writeFileSync(path.join(data, "config", "brain.json"), "{}");
      assert.equal(isInitializedDataRoot(data), false);
      assert.equal(isInitializedDataRoot(path.join(tmp, "missing")), false);
    });
  });

  it("keeps the legacy code-dir checks strict on config/domains.json", () => {
    withTempDir((tmp) => {
      const { code, home } = fixture(tmp);
      fs.mkdirSync(path.join(code, "config"), { recursive: true });
      fs.writeFileSync(path.join(code, "CLAUDE.local.md"), "");
      fs.writeFileSync(path.join(code, "config", "brain.json"), "{}");
      // A checkout with contributor files is not a legacy data root, and still may not be chosen as one.
      assert.equal(resolveWith(code, home, {})?.rootSource, "default");
      assert.equal(checkDataRootChoice(code, code), "inside_code_dir");
    });
  });

  it("migrates the legacy jarvisRoot config key to dataRoot", () => {
    withTempDir((tmp) => {
      const cfgPath = path.join(tmp, "desktop-config.json");
      fs.writeFileSync(cfgPath, JSON.stringify({ jarvisRoot: " /old/root ", port: 4000 }));
      const cfg = loadDesktopConfig(cfgPath);
      assert.deepEqual([cfg.dataRoot, cfg.port], ["/old/root", 4000]);
      saveDesktopConfig(cfgPath, cfg);
      const saved = JSON.parse(fs.readFileSync(cfgPath, "utf-8"));
      assert.deepEqual([saved.dataRoot, "jarvisRoot" in saved], ["/old/root", false]);
      fs.writeFileSync(cfgPath, JSON.stringify({ jarvisRoot: "/old", dataRoot: "/new" }));
      assert.equal(loadDesktopConfig(cfgPath).dataRoot, "/new");
    });
  });

  it("rejects a data root inside the code dir unless it already holds owner data", () => {
    withTempDir((tmp) => {
      const { code } = fixture(tmp);
      assert.equal(checkDataRootChoice(code, code), "inside_code_dir");
      assert.equal(checkDataRootChoice(path.join(code, "data", "new"), code), "inside_code_dir");
      assert.equal(checkDataRootChoice(path.join(tmp, "code-data"), code), "ok");
      assert.equal(checkDataRootChoice(path.join(tmp, "elsewhere"), code), "ok");
      fs.mkdirSync(path.join(code, "config"), { recursive: true });
      fs.writeFileSync(path.join(code, "config", "domains.json"), "{}");
      assert.equal(checkDataRootChoice(code, code), "ok");
    });
  });

  it("passes code dir, data root and calendar helper to services", () => {
    withTempDir((tmp) => {
      const { code } = fixture(tmp);
      const base = { codeDir: code, zenoRoot: path.join(tmp, "data"), childPath: "/usr/bin", bridgeUrl: "http://127.0.0.1:1", bridgeToken: "t" };
      const env = buildChildEnv(base, { ZENO_CODE_DIR: "/stale", CLAUDECODE: "1", HOME: "/h" });
      assert.deepEqual([env.ZENO_CODE_DIR, env.ZENO_ROOT, env.PATH, env.HOME], [code, path.join(tmp, "data"), "/usr/bin", "/h"]);
      assert.equal(env.CLAUDECODE, undefined);
      assert.equal(env.ZENO_CALENDAR_BIN, undefined);
      const bin = path.join(code, "desktop", "native", "bin", "zeno-calendar");
      fs.mkdirSync(path.dirname(bin), { recursive: true });
      fs.writeFileSync(bin, "");
      assert.equal(buildChildEnv(base, {}).ZENO_CALENDAR_BIN, bin);
      assert.equal(buildChildEnv(base, { ZENO_STATE_DIR: "/inherited" }).ZENO_STATE_DIR, "/inherited");
      assert.equal(buildChildEnv({ ...base, stateDir: "/trial-state" }, {}).ZENO_STATE_DIR, "/trial-state");
    });
  });

  it("runs standalone from bundled resources when packaged without a source checkout", () => {
    withTempDir((tmp) => {
      const resources = path.join(tmp, "resources");
      const home = path.join(tmp, "home");
      fs.mkdirSync(path.join(resources, "bin"), { recursive: true });
      fs.mkdirSync(path.join(resources, "web", "dist"), { recursive: true });
      fs.mkdirSync(home, { recursive: true });
      assert.equal(isValidBundledResources(resources), false);
      fs.writeFileSync(path.join(resources, "web", "dist", "index.html"), "<!doctype html>\n");
      const ext = process.platform === "win32" ? ".exe" : "";
      for (const name of BACKEND_BINARIES) {
        const p = path.join(resources, "bin", name + ext);
        fs.writeFileSync(p, "#!/bin/sh\n");
        if (process.platform !== "win32") fs.chmodSync(p, 0o755);
      }
      assert.equal(isValidBundledResources(resources), true);
      const ws = resolveWorkspace({ env: {}, isPackaged: true, mainDir: "/nonexistent", resourcesPath: resources, homeDir: home });
      assert.deepEqual(ws, { codeDir: resources, bundled: true, zenoRoot: path.join(home, "ZenoData"), rootSource: "default" });
      assert.equal(resolveBackendDir(ws!.codeDir, undefined, process.platform, {}, resources), path.join(resources, "bin"));
      // Explicit ZENO_CODE_DIR still overrides bundled resources for debugging.
      const { code } = fixture(tmp);
      const overridden = resolveWorkspace({ env: { ZENO_CODE_DIR: code }, isPackaged: true, mainDir: "/nonexistent", resourcesPath: resources, homeDir: home });
      assert.equal(overridden?.codeDir, code);
      assert.equal(overridden?.bundled, undefined);
    });
  });
});
