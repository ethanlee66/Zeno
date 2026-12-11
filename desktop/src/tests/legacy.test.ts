import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import { envCompat } from "../main/legacy";
import { resolveWorkspace } from "../main/paths";

// Pre-rename deployments keep working (docs/MIGRATING.md).
describe("legacy name compatibility", () => {
  it("prefers ZENO_* and falls back to JARVIS_*", () => {
    assert.equal(envCompat({ JARVIS_ROOT: "/legacy" }, "ROOT"), "/legacy");
    assert.equal(envCompat({ JARVIS_ROOT: "/legacy", ZENO_ROOT: "/new" }, "ROOT"), "/new");
    assert.equal(envCompat({}, "ROOT"), undefined);
  });

  it("resolves the workspace from legacy JARVIS_CODE_DIR / JARVIS_ROOT", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "zeno-desktop-legacy-"));
    try {
      fs.mkdirSync(path.join(tmp, "backend"), { recursive: true });
      fs.writeFileSync(path.join(tmp, "backend", "Cargo.toml"), "");
      const data = path.join(tmp, "data");
      const ws = resolveWorkspace({ env: { JARVIS_CODE_DIR: tmp, JARVIS_ROOT: data }, isPackaged: true, mainDir: "/nonexistent", homeDir: tmp });
      assert.deepEqual(ws, { codeDir: path.resolve(tmp), zenoRoot: path.resolve(data), rootSource: "env" });
    } finally { fs.rmSync(tmp, { recursive: true, force: true }); }
  });
});
