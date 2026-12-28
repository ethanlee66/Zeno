import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import { DEFAULT_DESKTOP_CONFIG, loadDesktopConfig, saveDesktopConfig } from "../main/config";
import {
  isVersionSkipped,
  normalizeUpdateVersion,
  shouldAutoOpenUpdateWindow,
  updatePromptKey,
} from "../main/updatePromptRules";
import type { UpdateState } from "../main/updaterRules";

function makeState(overrides: Partial<UpdateState> = {}): UpdateState {
  return {
    status: "idle",
    currentVersion: "0.10.1",
    autoCheck: true,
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
    installSupported: true,
    installDisabledReason: null,
    error: null,
    ...overrides,
  };
}

describe("standalone update window prompt rules", () => {
  it("normalizes versions and suppresses skipped or older versions while re-prompting on higher versions", () => {
    assert.equal(normalizeUpdateVersion(" v0.12.0 "), "0.12.0");
    assert.equal(normalizeUpdateVersion(""), null);

    assert.equal(isVersionSkipped("0.12.0", "v0.12.0"), true);
    assert.equal(isVersionSkipped("0.11.9", "0.12.0"), true);
    assert.equal(isVersionSkipped("0.12.1", "0.12.0"), false);
    assert.equal(isVersionSkipped("1.0.0", "1.0.0-rc.1"), false);
    assert.equal(isVersionSkipped("custom-a", "custom-a"), true);
    assert.equal(isVersionSkipped("custom-b", "custom-a"), false);
  });

  it("auto-opens on available and downloaded once per key, respects skipped version, and ignores downloading", () => {
    const avail = makeState({ status: "available", latestVersion: "0.12.0" });
    const downloading = makeState({ status: "downloading", latestVersion: "0.12.0", downloadedBytes: 10, totalBytes: 100 });
    const downloaded = makeState({ status: "downloaded", latestVersion: "0.12.0" });

    assert.equal(updatePromptKey(avail), "available:0.12.0");
    assert.equal(updatePromptKey(downloading), null);
    assert.equal(updatePromptKey(downloaded), "downloaded:0.12.0");

    assert.equal(shouldAutoOpenUpdateWindow(avail, undefined, null), true);
    assert.equal(shouldAutoOpenUpdateWindow(avail, undefined, "available:0.12.0"), false);
    assert.equal(shouldAutoOpenUpdateWindow(avail, "0.12.0", null), false);
    assert.equal(shouldAutoOpenUpdateWindow(makeState({ status: "available", latestVersion: "0.12.1" }), "0.12.0", "available:0.12.0"), true);

    assert.equal(shouldAutoOpenUpdateWindow(downloading, undefined, null), false);
    // Downloaded pops even if available was skipped or prompted earlier
    assert.equal(shouldAutoOpenUpdateWindow(downloaded, "0.12.0", "available:0.12.0"), true);
    assert.equal(shouldAutoOpenUpdateWindow(downloaded, "0.12.0", "downloaded:0.12.0"), false);
  });

  it("persists skippedUpdateVersion in DesktopConfig", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "zeno-cfg-update-"));
    try {
      const cfgPath = path.join(dir, "desktop-config.json");
      saveDesktopConfig(cfgPath, { ...DEFAULT_DESKTOP_CONFIG, skippedUpdateVersion: "0.12.0" });
      const loaded = loadDesktopConfig(cfgPath);
      assert.equal(loaded.skippedUpdateVersion, "0.12.0");
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});
