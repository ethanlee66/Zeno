import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";

// Run the shipped helper with real directory moves and a stand-in for Launch Services.
for (const scenario of ["busy", "copy", "verify", "launch", "early-exit", "ready"]) {
  test(`macOS update: ${scenario}`, { skip: process.platform === "win32" }, (t) => {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), "mac update "));
    t.after(() => fs.rmSync(root, { recursive: true, force: true }));
    const work = fs.mkdtempSync(path.join(root, "zeno-update-"));
    const script = path.join(work, "apply-update.sh");
    fs.copyFileSync(new URL("./apply-mac-update.sh", import.meta.url), script);
    const target = path.join(root, "Test Zeno.app");
    const staged = path.join(work, "Zeno.app");
    for (const dir of [target, staged]) {
      fs.mkdirSync(dir);
      fs.writeFileSync(path.join(dir, "version"), dir === target ? "old" : "new");
    }
    function stub(name, body) {
      fs.writeFileSync(path.join(root, name), `#!/bin/sh\n${body}\n`, { mode: 0o755 });
    }
    if (scenario === "busy") stub("sleep", "exit 0");
    stub("ditto", 'cp -R "$1" "$2" && [ "$scenario" != copy ]');
    stub("codesign", '[ "$scenario" != verify ]');
    stub("open", `
      if [ "$1" != -n ]; then cat "$1/version" > reopened; exit; fi
      [ "$scenario" != launch ] || exit 1
      [ "$scenario" != early-exit ] || exit 0
      touch "\${5#--zeno-update=}/ready"
      exec sleep 5
    `);
    const pid = scenario === "busy" ? process.pid : 99999999;
    const result = spawnSync("/bin/sh", [script, String(pid), staged, target], {
      cwd: root, encoding: "utf8", timeout: 10000, env: { ...process.env, PATH: root + ":" + process.env.PATH, scenario },
    });
    const success = scenario === "ready";
    assert.equal(result.status, success ? 0 : 1, result.stdout + result.stderr);
    assert.equal(fs.readFileSync(path.join(target, "version"), "utf8"), success ? "new" : "old");
    const reopened = path.join(root, "reopened");
    if (success || scenario === "busy") assert.equal(fs.existsSync(reopened), false);
    else assert.equal(fs.readFileSync(reopened, "utf8"), "old");
    assert.equal(fs.existsSync(work), false);
    assert.equal(fs.readdirSync(root).some((file) => file.startsWith(".zeno-update.")), false);
  });
}
