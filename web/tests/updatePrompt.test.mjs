import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const {
  formatUpdateBytes,
  getSidebarUpdateMeta,
  getUpdateDownloadProgress,
} = await load("src/utils/updatePrompt.ts");

const { default: zhShell } = await load("src/i18n/zh-CN/shell.ts");
const { default: enShell } = await load("src/i18n/en/shell.ts");
const { generalSettingsTabRequest } = await load("src/configBus.ts");
const { getUpdateWindowState, setUpdateWindowState } = await load("src/update/store.ts");

function makeState(overrides = {}) {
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
    pending: false,
    ...overrides,
  };
}

test("download progress and byte formatting handle totalBytes, assetSize fallback, and unknown totals", () => {
  assert.deepEqual(
    getUpdateDownloadProgress({ downloadedBytes: 25 * 1024 * 1024, totalBytes: 100 * 1024 * 1024, assetSize: null }),
    { percent: 25, downloadedBytes: 25 * 1024 * 1024, totalBytes: 100 * 1024 * 1024 },
  );
  assert.deepEqual(
    getUpdateDownloadProgress({ downloadedBytes: 500, totalBytes: 0, assetSize: 1000 }),
    { percent: 50, downloadedBytes: 500, totalBytes: 1000 },
  );
  assert.deepEqual(
    getUpdateDownloadProgress({ downloadedBytes: 2048, totalBytes: 0, assetSize: null }),
    { percent: null, downloadedBytes: 2048, totalBytes: 0 },
  );
  assert.equal(formatUpdateBytes(0), "0 MB");
  assert.equal(formatUpdateBytes(512 * 1024), "512 KB");
  assert.equal(formatUpdateBytes(12.5 * 1024 * 1024), "12.5 MB");
});

test("getSidebarUpdateMeta follows pending, not the status", () => {
  assert.equal(getSidebarUpdateMeta(null, zhShell.update), null);
  // A skipped version stays known, but must not ask for attention.
  for (const status of ["available", "downloaded"]) {
    assert.equal(getSidebarUpdateMeta(makeState({ status, latestVersion: "0.12.0" }), zhShell.update), null, `status=${status}`);
  }
});

test("getSidebarUpdateMeta produces localized badges and tooltips for pending updates", () => {
  const pending = (overrides) => makeState({ pending: true, latestVersion: "0.12.0", ...overrides });

  const zhAvail = getSidebarUpdateMeta(pending({ status: "available" }), zhShell.update);
  assert.equal(zhAvail.badge, zhShell.update.sidebarBadgeAvailable);
  assert.match(zhAvail.tooltip, /v0\.12\.0/);
  assert.equal(zhAvail.pulsing, false);
  // A failed download goes back to available with an error: the badge stays.
  assert.deepEqual(getSidebarUpdateMeta(pending({ status: "available", error: "boom" }), zhShell.update), zhAvail);

  const enDl = getSidebarUpdateMeta(pending({ status: "downloading", downloadedBytes: 42, totalBytes: 100 }), enShell.update);
  assert.equal(enDl.badge, "42%");
  assert.match(enDl.tooltip, /v0\.12\.0.*42%/);
  assert.equal(enDl.pulsing, true);

  const enReady = getSidebarUpdateMeta(pending({ status: "downloaded" }), enShell.update);
  assert.equal(enReady.badge, enShell.update.sidebarBadgeDownloaded);
  assert.match(enReady.tooltip, /v0\.12\.0/);
  assert.equal(enReady.pulsing, false);
  assert.deepEqual(getSidebarUpdateMeta(pending({ status: "installing" }), enShell.update), enReady);
});

test("zh-CN and en shell.update i18n keys and value types stay in parity", () => {
  const zhKeys = Object.keys(zhShell.update).sort();
  const enKeys = Object.keys(enShell.update).sort();
  assert.deepEqual(enKeys, zhKeys);
  for (const key of zhKeys) {
    assert.equal(typeof enShell.update[key], typeof zhShell.update[key], `type mismatch for shell.update.${key}`);
  }
});

test("update window store broadcasts latest state cleanly", () => {
  const s = makeState({ status: "available", latestVersion: "0.12.0" });
  setUpdateWindowState(s);
  assert.equal(getUpdateWindowState()?.latestVersion, "0.12.0");
  setUpdateWindowState(null);
  assert.equal(getUpdateWindowState(), null);
});

test("generalSettingsTabRequest peekPending is idempotent across repeated reads until consumed", () => {
  generalSettingsTabRequest.emit("data");
  assert.equal(generalSettingsTabRequest.peekPending(), "data");
  assert.equal(generalSettingsTabRequest.peekPending(), "data");
  assert.equal(generalSettingsTabRequest.consumePending(), "data");
  assert.equal(generalSettingsTabRequest.peekPending(), null);
});
