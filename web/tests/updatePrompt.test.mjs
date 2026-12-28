import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const {
  formatUpdateBytes,
  getSidebarUpdateMeta,
  getUpdateDownloadProgress,
  hasPendingUpdate,
  normalizeUpdateVersion,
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
    ...overrides,
  };
}

test("hasPendingUpdate matches only available, downloading, and downloaded", () => {
  assert.equal(hasPendingUpdate(null), false);
  assert.equal(hasPendingUpdate(undefined), false);
  for (const status of ["idle", "checking", "up_to_date", "installing", "error"]) {
    assert.equal(hasPendingUpdate(makeState({ status })), false, `status=${status}`);
  }
  for (const status of ["available", "downloading", "downloaded"]) {
    assert.equal(hasPendingUpdate(makeState({ status, latestVersion: "0.11.0" })), true, `status=${status}`);
  }
});

test("normalizeUpdateVersion strips leading v prefix and whitespace", () => {
  assert.equal(normalizeUpdateVersion(" v0.11.0 "), "0.11.0");
  assert.equal(normalizeUpdateVersion("V1.2.3-rc.1"), "1.2.3-rc.1");
  assert.equal(normalizeUpdateVersion("   "), null);
  assert.equal(normalizeUpdateVersion(null), null);
});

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

test("getSidebarUpdateMeta produces localized badges and tooltips for all active states", () => {
  assert.equal(getSidebarUpdateMeta(makeState({ status: "up_to_date" }), zhShell.update), null);

  const zhAvail = getSidebarUpdateMeta(makeState({ status: "available", latestVersion: "0.12.0" }), zhShell.update);
  assert.equal(zhAvail.badge, zhShell.update.sidebarBadgeAvailable);
  assert.match(zhAvail.tooltip, /v0\.12\.0/);
  assert.equal(zhAvail.pulsing, false);

  const enDl = getSidebarUpdateMeta(
    makeState({ status: "downloading", latestVersion: "0.12.0", downloadedBytes: 42, totalBytes: 100 }),
    enShell.update,
  );
  assert.equal(enDl.badge, "42%");
  assert.match(enDl.tooltip, /v0\.12\.0.*42%/);
  assert.equal(enDl.pulsing, true);

  const enReady = getSidebarUpdateMeta(makeState({ status: "downloaded", latestVersion: "0.12.0" }), enShell.update);
  assert.equal(enReady.badge, enShell.update.sidebarBadgeDownloaded);
  assert.match(enReady.tooltip, /v0\.12\.0/);
  assert.equal(enReady.pulsing, false);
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
