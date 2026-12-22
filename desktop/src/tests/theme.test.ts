import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import { DEFAULT_DESKTOP_CONFIG, loadDesktopConfig, saveDesktopConfig } from "../main/config";
import { buildLoadingDataUrl } from "../main/menu";
import { parseDesktopTheme, resolveWindowThemeVisuals, TITLE_BAR_OVERLAY_HEIGHT } from "../main/theme";

function withTempDir(fn: (dir: string) => void): void {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "zeno-theme-"));
  try { fn(dir); } finally { fs.rmSync(dir, { recursive: true, force: true }); }
}

describe("desktop theme & Windows titleBarOverlay", () => {
  it("parses valid desktop theme modes and rejects invalid inputs", () => {
    assert.equal(parseDesktopTheme("light"), "light");
    assert.equal(parseDesktopTheme("dark"), "dark");
    assert.equal(parseDesktopTheme("system"), "system");
    assert.equal(parseDesktopTheme(" dark "), "dark");
    for (const bad of ["", "auto", "high-contrast", null, undefined, 123, {}]) {
      assert.equal(parseDesktopTheme(bad), null);
    }
  });

  it("uses transparent titleBarOverlay and theme-matched symbol/background colors", () => {
    const light = resolveWindowThemeVisuals(false);
    assert.equal(light.backgroundColor, "#f2f2f5");
    assert.equal(light.titleBarOverlay.color, "rgba(255, 255, 255, 0)");
    assert.equal(light.titleBarOverlay.symbolColor, "#52525b");
    assert.equal(light.titleBarOverlay.height, TITLE_BAR_OVERLAY_HEIGHT);

    const dark = resolveWindowThemeVisuals(true);
    assert.equal(dark.backgroundColor, "#0f1014");
    assert.equal(dark.titleBarOverlay.color, "rgba(0, 0, 0, 0)");
    assert.equal(dark.titleBarOverlay.symbolColor, "#c1c5d4");
    assert.equal(dark.titleBarOverlay.height, TITLE_BAR_OVERLAY_HEIGHT);
  });

  it("persists valid theme in desktop-config.json and ignores invalid values", () => {
    withTempDir((dir) => {
      const cfgPath = path.join(dir, "desktop-config.json");
      assert.equal(loadDesktopConfig(cfgPath).theme, undefined);

      saveDesktopConfig(cfgPath, { ...DEFAULT_DESKTOP_CONFIG, theme: "dark" });
      assert.equal(loadDesktopConfig(cfgPath).theme, "dark");

      fs.writeFileSync(cfgPath, JSON.stringify({ theme: "invalid" }), "utf-8");
      assert.equal(loadDesktopConfig(cfgPath).theme, undefined);
    });
  });

  it("renders light and dark loading pages", () => {
    const lightHtml = decodeURIComponent(buildLoadingDataUrl("en", "Starting", "Please wait", false));
    assert.ok(lightHtml.includes("background:#f2f2f5"));
    assert.ok(lightHtml.includes("color:#17171a"));

    const darkHtml = decodeURIComponent(buildLoadingDataUrl("zh-CN", "启动中", "请稍候", true));
    assert.ok(darkHtml.includes("background:#0f1014"));
    assert.ok(darkHtml.includes("color:#f2f3f7"));
  });
});
