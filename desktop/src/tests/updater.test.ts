import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import {
  cleanReleaseNotesBody,
  compareSemver,
  detectInstallSupport,
  extractAssetExpectedSha256,
  parseSemver,
  parseSha256Sums,
  resolveMacAppBundlePath,
  selectPlatformAsset,
  ZenoUpdater,
  type GithubReleaseAsset,
} from "../main/updater";

describe("desktop updater", () => {
  it("parses and compares semver strings accurately", () => {
    assert.deepEqual(parseSemver("v0.1.9"), { major: 0, minor: 1, patch: 9, prerelease: [] });
    assert.deepEqual(parseSemver("0.2.0-rc.1+build7"), { major: 0, minor: 2, patch: 0, prerelease: ["rc", "1"] });
    assert.equal(parseSemver("not-a-version"), null);

    assert.equal(compareSemver("0.1.9", "0.1.8"), 1);
    assert.equal(compareSemver("v0.1.10", "0.1.9"), 1);
    assert.equal(compareSemver("0.1.9", "v0.1.9"), 0);
    assert.equal(compareSemver("0.1.9-rc.1", "0.1.9"), -1);
    assert.equal(compareSemver("0.1.9-rc.2", "0.1.9-rc.1"), 1);
    assert.equal(compareSemver("0.2.0-alpha.1", "0.1.9"), 1);
  });

  it("parses SHA256SUMS.txt and resolves expected asset digests", () => {
    const hashA = "a".repeat(64);
    const hashB = "b".repeat(64);
    const hashC = "c".repeat(64);
    const sums = parseSha256Sums([
      `${hashA}  Zeno-0.1.9-mac-arm64.zip`,
      `${hashB.toUpperCase()} *release-assets/Zeno-0.1.9-win-x64.exe`,
      "",
    ].join("\n"));
    assert.equal(sums.get("Zeno-0.1.9-mac-arm64.zip"), hashA);
    assert.equal(sums.get("Zeno-0.1.9-win-x64.exe"), hashB);

    const assetWithSums: GithubReleaseAsset = {
      name: "Zeno-0.1.9-mac-arm64.zip",
      size: 100,
      browser_download_url: "https://example.com/a.zip",
      digest: `sha256:${hashC}`,
    };
    assert.equal(extractAssetExpectedSha256(assetWithSums, sums), hashA);

    const assetDigestOnly: GithubReleaseAsset = {
      name: "Zeno-0.1.9-linux-x86_64.AppImage",
      size: 100,
      browser_download_url: "https://example.com/a.AppImage",
      digest: `sha256:${hashC}`,
    };
    assert.equal(extractAssetExpectedSha256(assetDigestOnly, sums), hashC);
  });

  it("selects the right platform asset across macOS, Windows, and Linux", () => {
    const assets: GithubReleaseAsset[] = [
      { name: "SHA256SUMS.txt", size: 512, browser_download_url: "https://example.com/sums" },
      { name: "Zeno-0.1.9-mac-arm64.dmg", size: 150_000_000, browser_download_url: "https://example.com/mac.dmg" },
      { name: "Zeno-0.1.9-mac-arm64.zip", size: 145_000_000, browser_download_url: "https://example.com/mac.zip" },
      { name: "Zeno-0.1.9-mac-x64.dmg", size: 152_000_000, browser_download_url: "https://example.com/mac-x64.dmg" },
      { name: "Zeno-0.1.9-mac-x64.zip", size: 147_000_000, browser_download_url: "https://example.com/mac-x64.zip" },
      { name: "Zeno-0.1.9-android-arm64.apk", size: 30_000_000, browser_download_url: "https://example.com/app.apk" },
      { name: "Zeno-0.1.9-win-x64.exe", size: 140_000_000, browser_download_url: "https://example.com/win.exe" },
      { name: "Zeno-0.1.9-linux-x86_64.AppImage", size: 155_000_000, browser_download_url: "https://example.com/lin.AppImage" },
      { name: "Zeno-0.1.9-linux-amd64.deb", size: 126_000_000, browser_download_url: "https://example.com/lin.deb" },
    ];

    // macOS prefers .zip over .dmg when both exist, and falls back to .dmg when .zip is absent.
    assert.equal(selectPlatformAsset(assets, "darwin", "arm64", {}).asset?.name, "Zeno-0.1.9-mac-arm64.zip");
    assert.equal(
      selectPlatformAsset(assets.filter((a) => !a.name.endsWith(".zip")), "darwin", "arm64", {}).asset?.name,
      "Zeno-0.1.9-mac-arm64.dmg",
    );
    assert.equal(selectPlatformAsset(assets, "darwin", "x64", {}).asset?.name, "Zeno-0.1.9-mac-x64.zip");
    assert.equal(
      selectPlatformAsset(assets.filter((a) => !a.name.endsWith(".zip")), "darwin", "x64", {}).asset?.name,
      "Zeno-0.1.9-mac-x64.dmg",
    );
    assert.equal(selectPlatformAsset(assets, "win32", "x64", {}).asset?.name, "Zeno-0.1.9-win-x64.exe");
    assert.equal(
      selectPlatformAsset(assets, "linux", "x64", { APPIMAGE: "/opt/Zeno.AppImage" }).asset?.name,
      "Zeno-0.1.9-linux-x86_64.AppImage",
    );
    assert.deepEqual(selectPlatformAsset(assets, "linux", "x64", {}), {
      asset: null,
      unsupportedReason: "external_package",
    });
  });

  it("detects install support and safety guards (dev, private build, DMG volume, permissions)", () => {
    assert.equal(
      resolveMacAppBundlePath("/Applications/Zeno.app/Contents/MacOS/Zeno"),
      "/Applications/Zeno.app",
    );
    assert.equal(
      detectInstallSupport({
        isPackaged: false, edition: "public", platform: "darwin",
        execPath: "/Applications/Zeno.app/Contents/MacOS/Zeno",
      }).reason,
      "dev_mode",
    );
    assert.equal(
      detectInstallSupport({
        isPackaged: true, edition: "private", platform: "darwin",
        execPath: "/Applications/Zeno.app/Contents/MacOS/Zeno",
      }).reason,
      "private_build",
    );
    assert.equal(
      detectInstallSupport({
        isPackaged: true, edition: "public", platform: "darwin",
        execPath: "/Volumes/Zeno 0.1.9/Zeno.app/Contents/MacOS/Zeno",
      }).reason,
      "readonly_volume",
    );
    assert.deepEqual(
      detectInstallSupport({
        isPackaged: true, edition: "public", platform: "darwin",
        execPath: "/Applications/Zeno.app/Contents/MacOS/Zeno",
        isWritable: () => true,
      }),
      { supported: true, reason: null, targetPath: "/Applications/Zeno.app" },
    );
  });

  it("strips download boilerplate from release notes body", () => {
    const raw = [
      "## Zeno v0.1.9",
      "",
      "### Added",
      "- Built-in self-updater",
      "",
      "---",
      "",
      "### Downloads / 下载说明",
      "| Platform | Desktop App |",
    ].join("\n");
    assert.equal(cleanReleaseNotesBody(raw), "### Added\n- Built-in self-updater");
  });

  it("checks, downloads, and verifies SHA-256 (rejecting tampered payloads)", async () => {
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "zeno-updater-test-"));
    try {
      const appImgPath = path.join(tmpDir, "Zeno.AppImage");
      fs.writeFileSync(appImgPath, "old-binary");

      const payloadBytes = Buffer.from("verified-zeno-appimage-v0.1.10-payload", "utf-8");
      const validSha = crypto.createHash("sha256").update(payloadBytes).digest("hex");
      let serveTampered = false;
      const notified: string[] = [];

      const fakeFetch: typeof fetch = async (input) => {
        const url = String(input);
        if (url.endsWith("/releases/latest")) {
          return new Response(JSON.stringify({
            tag_name: "v0.1.10",
            html_url: "https://github.com/example-org/zeno/releases/tag/v0.1.10",
            body: "## Zeno v0.1.10\n\n### Added\n- Faster sync\n\n---\n\n### Downloads / 下载说明\ntable",
            published_at: "2026-12-20T12:00:00Z",
            assets: [
              { name: "SHA256SUMS.txt", size: 96, browser_download_url: "https://example.test/SHA256SUMS.txt" },
              {
                name: "Zeno-0.1.10-linux-x86_64.AppImage",
                size: payloadBytes.length,
                browser_download_url: "https://example.test/Zeno-0.1.10-linux-x86_64.AppImage",
              },
            ],
          }), { status: 200, headers: { "content-type": "application/json" } });
        }
        if (url.endsWith("/SHA256SUMS.txt")) {
          return new Response(`${validSha}  Zeno-0.1.10-linux-x86_64.AppImage\n`, { status: 200 });
        }
        if (url.endsWith(".AppImage")) {
          const body = serveTampered ? Buffer.from("tampered-payload") : payloadBytes;
          return new Response(body, {
            status: 200,
            headers: { "content-length": String(body.length) },
          });
        }
        return new Response("not found", { status: 404 });
      };

      const updater = new ZenoUpdater({
        currentVersion: "0.1.9",
        edition: "public",
        isPackaged: true,
        platform: "linux",
        arch: "x64",
        execPath: appImgPath,
        env: { APPIMAGE: appImgPath },
        repo: "example-org/zeno",
        initialAutoCheck: false,
        fetchFn: fakeFetch,
        onNewVersionNotify: (v) => notified.push(v),
        onQuitForInstall: () => {},
      });

      const checked = await updater.checkForUpdates();
      assert.equal(checked.status, "available");
      assert.equal(checked.latestVersion, "0.1.10");
      assert.equal(checked.installSupported, true);
      assert.equal(checked.releaseNotes, "### Added\n- Faster sync");
      assert.deepEqual(notified, ["0.1.10"]);

      // Tampered download must be rejected by SHA-256 verification.
      serveTampered = true;
      const failed = await updater.downloadUpdate();
      assert.equal(failed.status, "error");
      assert.match(failed.error ?? "", /SHA-256 verification failed/);

      // Authentic download passes verification and transitions to "downloaded".
      serveTampered = false;
      const downloaded = await updater.downloadUpdate();
      assert.equal(downloaded.status, "downloaded");
      assert.equal(downloaded.downloadedBytes, payloadBytes.length);

      updater.dispose();
    } finally {
      fs.rmSync(tmpDir, { recursive: true, force: true });
    }
  });
});
