import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import { RELEASE_BINARIES, stageResources } from "./stage-resources.mjs";

describe("stage-resources", () => {
  it("stages release binaries, optional macOS calendar helper, and web/dist", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "zeno-stage-"));
    try {
      const backendDir = path.join(tmp, "backend-release");
      const webDist = path.join(tmp, "web-dist");
      const stageDir = path.join(tmp, "staged");
      const calendarBin = path.join(tmp, "zeno-calendar");
      fs.mkdirSync(backendDir, { recursive: true });
      fs.mkdirSync(path.join(webDist, "assets"), { recursive: true });
      for (const name of RELEASE_BINARIES) fs.writeFileSync(path.join(backendDir, name), "#!/bin/sh\n");
      fs.writeFileSync(path.join(webDist, "index.html"), "<!doctype html>\n");
      fs.writeFileSync(path.join(webDist, "assets", "app.js"), "console.log('ok');\n");
      fs.writeFileSync(calendarBin, "#!/bin/sh\n");

      const workerPath = path.join(tmp, "worker.mjs");
      fs.writeFileSync(workerPath, "// pi");
      const mac = stageResources({ platform: "darwin", backendDir, webDist, stageDir, calendarBin, workerPath });
      assert.equal(mac.stagedBins.includes("zeno-calendar"), true);
      assert.equal(fs.existsSync(path.join(stageDir, "bin", "zeno-server")), true);
      assert.equal(fs.existsSync(path.join(stageDir, "bin", "zeno-calendar")), true);
      assert.equal(fs.existsSync(path.join(stageDir, "web", "dist", "index.html")), true);
      assert.equal(fs.existsSync(path.join(stageDir, "web", "dist", "assets", "app.js")), true);

      const linux = stageResources({ platform: "linux", backendDir, webDist, stageDir, calendarBin, workerPath });
      assert.equal(linux.stagedBins.includes("zeno-calendar"), false);
      assert.equal(fs.existsSync(path.join(stageDir, "bin", "zeno-calendar")), false);
      assert.equal(fs.existsSync(path.join(stageDir, "bin", "zeno-server")), true);
      for (const name of RELEASE_BINARIES) fs.writeFileSync(path.join(backendDir, name + ".exe"), "win");
      const win = stageResources({ platform: "win32", backendDir, webDist, stageDir, workerPath });
      assert.equal(fs.readFileSync(path.join(win.outBin, "zeno-pi-worker.mjs"), "utf8"), "// pi");
      assert.ok(fs.existsSync(path.join(win.outBin, "zeno-server.exe")));
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });

  it("stages the speech helper on macOS only, and only when it was built", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "zeno-stage-"));
    try {
      const [backendDir, webDist, stageDir] = ["backend-release", "web-dist", "staged"].map((d) => path.join(tmp, d));
      const [speechBin, workerPath] = ["zeno-speech", "worker.mjs"].map((f) => path.join(tmp, f));
      fs.mkdirSync(backendDir);
      fs.mkdirSync(webDist);
      for (const name of RELEASE_BINARIES) fs.writeFileSync(path.join(backendDir, name), "#!/bin/sh\n");
      fs.writeFileSync(path.join(webDist, "index.html"), "<!doctype html>\n");
      fs.writeFileSync(workerPath, "// pi");
      const stage = (platform) => stageResources({ platform, backendDir, webDist, stageDir, speechBin, workerPath }).stagedBins.includes("zeno-speech");
      const staged = path.join(stageDir, "bin", "zeno-speech");

      assert.equal(stage("darwin"), false);
      fs.writeFileSync(speechBin, "#!/bin/sh\n");
      assert.equal(stage("darwin"), true);
      // Windows keeps no executable bit.
      if (process.platform !== "win32") assert.equal(fs.statSync(staged).mode & 0o777, 0o755);
      assert.equal(stage("linux"), false);
      assert.equal(fs.existsSync(staged), false);
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });
});
