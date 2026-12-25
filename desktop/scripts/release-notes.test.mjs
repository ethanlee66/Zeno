import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";
import { computeAndroidVersionCode, stampMobileVersion } from "../../mobile/scripts/stamp-version.mjs";
import { buildReleaseNotes, extractChangelogSection } from "../../scripts/release_notes.mjs";

const CODE_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..");

describe("release_notes", () => {
  it("extracts an exact version section from CHANGELOG.md", () => {
    const sample = [
      "# Changelog",
      "",
      "## [Unreleased]",
      "",
      "## [0.1.9] - 2026-12-20",
      "",
      "### Added",
      "- Built-in updater",
      "",
      "## [0.1.8] - 2026-12-20",
      "",
      "### Changed",
      "- Unified trace",
    ].join("\n");
    assert.equal(extractChangelogSection(sample, "0.1.9"), "### Added\n- Built-in updater");
    assert.equal(extractChangelogSection(sample, "v0.1.8"), "### Changed\n- Unified trace");
    assert.equal(extractChangelogSection(sample, "9.9.9"), "");
  });

  it("renders v0.1.9 release notes from the real CHANGELOG.md", () => {
    const changelogText = fs.readFileSync(path.join(CODE_DIR, "CHANGELOG.md"), "utf-8");
    const notes = buildReleaseNotes({ version: "0.1.9", tag: "v0.1.9", changelogText });
    assert.match(notes, /^## Zeno v0\.1\.9\n/);
    assert.match(notes, /Built-in cross-platform desktop self-updater/);
    assert.match(notes, /On-demand inline reply drafting in Todo workbench/);
    assert.match(notes, /### Downloads \/ 下载说明/);
    assert.match(notes, /\*\*macOS Intel \(`x64`\)\*\* \| `Zeno-\*-mac-x64\.dmg`/);
    assert.doesNotMatch(notes, /Android Companion APK/);
  });

  it("includes Android APK download row and install instructions when androidApk is passed", () => {
    const notes = buildReleaseNotes({
      version: "0.7.1",
      tag: "v0.7.1",
      changelogText: "",
      androidApk: "Zeno-0.7.1-android-arm64.apk",
    });
    assert.match(notes, /\*\*Android 13\+ \(`arm64-v8a`\)\*\* \| `Zeno-0\.7\.1-android-arm64\.apk`/);
    assert.match(notes, /### Android Companion APK \/ 安卓伴侣客户端说明/);
  });

  it("computes strictly monotonic Android versionCode from SemVer", () => {
    const ordered = [
      computeAndroidVersionCode("0.7.0"),
      computeAndroidVersionCode("0.7.1-alpha.1"),
      computeAndroidVersionCode("0.7.1-beta.1"),
      computeAndroidVersionCode("0.7.1-rc.1"),
      computeAndroidVersionCode("0.7.1-rc.2"),
      computeAndroidVersionCode("0.7.1"),
      computeAndroidVersionCode("0.8.0"),
      computeAndroidVersionCode("v1.0.0"),
    ];
    for (let i = 1; i < ordered.length; i++) {
      assert.ok(ordered[i] > ordered[i - 1], `expected ${ordered[i]} > ${ordered[i - 1]}`);
    }
    assert.ok(ordered[0] > 2, "must exceed legacy hardcoded versionCode 2");
    assert.throws(() => computeAndroidVersionCode("not-a-version"));
  });

  it("stamps mobile package.json and app.json in place", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "zeno-mobile-stamp-"));
    try {
      fs.writeFileSync(path.join(tmp, "package.json"), JSON.stringify({ name: "zeno-mobile", version: "0.1.0" }, null, 2));
      fs.writeFileSync(
        path.join(tmp, "app.json"),
        JSON.stringify({ expo: { name: "Zeno", version: "0.1.0", android: { package: "dev.zeno.mobile", versionCode: 2 } } }, null, 2),
      );
      const res = stampMobileVersion("v0.7.1", tmp);
      assert.deepEqual(res, { version: "0.7.1", versionCode: 70199 });
      const pkg = JSON.parse(fs.readFileSync(path.join(tmp, "package.json"), "utf8"));
      const app = JSON.parse(fs.readFileSync(path.join(tmp, "app.json"), "utf8"));
      assert.equal(pkg.version, "0.7.1");
      assert.equal(app.expo.version, "0.7.1");
      assert.equal(app.expo.android.versionCode, 70199);
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });
});
