import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import { currentLocale, parseLocale, resolveDesktopLocale, t } from "../main/i18n";
import { readRuntimeJson } from "../main/paths";
import { ZenoSupervisor } from "../main/supervisor";
import { buildTrayTemplate, type TrayMenuHandlers } from "../main/tray";

function withTempDir(fn: (dir: string) => void): void {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "zeno-i18n-"));
  try { fn(dir); } finally { fs.rmSync(dir, { recursive: true, force: true }); }
}
function write(root: string, rel: string, text: string): void {
  fs.mkdirSync(path.dirname(path.join(root, rel)), { recursive: true });
  fs.writeFileSync(path.join(root, rel), text);
}

describe("desktop i18n", () => {
  it("parses locale spellings", () => {
    for (const raw of ["zh-CN", "zh_CN.UTF-8", "zh-Hans", "zh"]) assert.equal(parseLocale(raw), "zh-CN", raw);
    for (const raw of ["en", "en-US", "en_GB"]) assert.equal(parseLocale(raw), "en", raw);
    for (const raw of ["", "fr", null, undefined, 42]) assert.equal(parseLocale(raw), null);
  });

  it("resolves config → data → system → default", () => {
    withTempDir((root) => {
      assert.deepEqual(resolveDesktopLocale(root, ""), { locale: "en", source: "default" });
      assert.deepEqual(resolveDesktopLocale(null, "zh-CN"), { locale: "zh-CN", source: "system" });
      assert.deepEqual(resolveDesktopLocale(root, "en-US"), { locale: "en", source: "system" });
      // Template headings / notes in Chinese are not owner data.
      write(root, "todos/personal.md", "# 个人 待办\n\n> 域隔离：仅存放\n\n## 🔴 待处理\n- [ ] `P1` Buy milk\n");
      assert.deepEqual(resolveDesktopLocale(root, "en-US"), { locale: "en", source: "system" });
      write(root, "todos/personal.md", "# Personal\n- [ ] `P1` 买牛奶\n");
      assert.deepEqual(resolveDesktopLocale(root, "en-US"), { locale: "zh-CN", source: "data" });
      // Legacy briefs/ files are no longer a signal.
      fs.rmSync(path.join(root, "todos"), { recursive: true });
      write(root, "briefs/2026-12-01.md", "# 简报\n");
      assert.deepEqual(resolveDesktopLocale(root, ""), { locale: "en", source: "default" });
      write(root, "todos/personal.md", "# Personal\n- [ ] `P1` 买牛奶\n");
      write(root, "config/runtime.json", JSON.stringify({ locale: "en", extra_path: ["/x"] }));
      assert.deepEqual(resolveDesktopLocale(root, "zh-CN"), { locale: "en", source: "config" });
      assert.equal(readRuntimeJson(root).locale, "en");
      write(root, "config/runtime.json", JSON.stringify({ locale: "klingon" }));
      assert.deepEqual(resolveDesktopLocale(root, ""), { locale: "zh-CN", source: "data" });
    });
  });

  it("currentLocale picks up runtime.json changes immediately", () => {
    withTempDir((root) => {
      write(root, "config/runtime.json", JSON.stringify({ locale: "zh-CN" }));
      assert.equal(currentLocale(root, "en-US", 1_000), "zh-CN");
      write(root, "config/runtime.json", JSON.stringify({ locale: "en", pad: "changed size" }));
      assert.equal(currentLocale(root, "en-US", 1_001), "en");
    });
  });

  it("translates with args and never throws", () => {
    assert.equal(t("en", "file.not_found", { path: "/a" }), "File not found: /a");
    assert.equal(t("zh-CN", "file.not_found", { path: "/a" }), "文件不存在：/a");
    assert.equal(t("en", "no.such.key"), "no.such.key");
    assert.equal(t("en", "loading.subtitle"), "Waiting for the local service (127.0.0.1:{port})");
  });

  it("builds tray menu labels in the selected locale", () => {
    const noop = () => {};
    const h: TrayMenuHandlers = {
      onShowWindow: noop, onSyncAll: noop, onTriggerPrescreen: noop, onRestartFeishu: noop,
      onToggleLaunchAtLogin: noop, onToggleReleaseOnHide: noop, onOpenLogs: noop, onOpenWorkspace: noop, onChangeDataRoot: noop, onQuit: noop,
    };
    const snap = { webRunning: true, webPid: 42, webLastExit: null, daemons: [] };
    const cfg = { launchAtLogin: false, releaseWindowOnHide: true } as Parameters<typeof buildTrayTemplate>[2];
    const labels = (loc: "en" | "zh-CN") => buildTrayTemplate(loc, snap, cfg, h, true).map((i) => i.label).filter(Boolean);
    assert.ok(labels("en").includes("Open Zeno console") && labels("en").includes("Web console: Running (PID 42)") && labels("en").includes("Quit Zeno"));
    assert.ok(labels("zh-CN").includes("打开 Zeno 控制台") && labels("zh-CN").includes("Web 控制台：运行中 (PID 42)"));
    assert.ok(!labels("en").some((l) => /[一-鿿]/.test(String(l))));
    assert.ok(labels("en").includes("Data folder…") && labels("en").includes("Reveal data folder") && labels("zh-CN").includes("数据目录…"));
  });

  it("supervisor daemon titles follow the locale", async () => {
    let locale: "en" | "zh-CN" = "en";
    const sup = new ZenoSupervisor({
      codeDir: "/nonexistent", zenoRoot: "/nonexistent", backendDir: "/nonexistent", childPath: "",
      port: 1, bridgeUrl: "", bridgeToken: "", getLocale: () => locale,
    });
    assert.equal(sup.getDaemonStatuses().find((d) => d.key === "feishu_events")?.title, "Feishu WebSocket event stream");
    assert.equal((await sup.restartDaemon("prescreen")).error, "Only feishu-events and wecom-events can be restarted");
    locale = "zh-CN";
    assert.equal(sup.getDaemonStatuses().find((d) => d.key === "feishu_events")?.title, "飞书 WebSocket 事件流");
  });
});
