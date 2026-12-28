import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import { DEFAULT_DESKTOP_CONFIG, loadDesktopConfig, saveDesktopConfig } from "../main/config";
import { REMIND_AFTER_MS, UpdatePrompter, type UpdateReminder } from "../main/updatePrompt";
import { isVersionSkipped, ZenoUpdater, type UpdateState } from "../main/updater";

/** A real updater and prompter, wired as in the app, against a release feed the test controls. */
function rig(opts: { skipped?: string; reminder?: UpdateReminder; windowWorks?: boolean } = {}) {
  const world = {
    now: 1_000_000_000, latest: "0.11.0", online: true, windowShown: false,
    skipped: opts.skipped, reminder: opts.reminder, states: [] as UpdateState[], seenByOwner: [] as string[],
  };
  const windowWorks = opts.windowWorks ?? true;
  const pending: Promise<void>[] = [];
  const gates: { check?: Promise<void>; download?: Promise<void> } = {};
  const updater: ZenoUpdater = new ZenoUpdater({
    currentVersion: "0.10.1", localBuild: false, isPackaged: true, platform: "win32", arch: "x64", execPath: "C:\\Zeno.exe", env: {},
    repo: "example-org/zeno", initialAutoCheck: false, initialSkippedVersion: world.skipped,
    fetchFn: async (input) => {
      if (!String(input).endsWith("/releases/latest")) {
        await gates.download;
        return new Response("gone", { status: 404 });
      }
      await gates.check;
      if (!world.online) throw new Error("offline");
      const name = `Zeno-${world.latest}-win-x64.exe`;
      return new Response(JSON.stringify({
        tag_name: `v${world.latest}`,
        assets: [{ name, size: 1, browser_download_url: `https://example.test/${name}`, digest: `sha256:${"a".repeat(64)}` }],
      }));
    },
    onStateChange: (state) => world.states.push(state),
    onEvent: (event) => pending.push(prompter.handle(event)),
    onSkippedVersionChange: (version) => { world.skipped = version; },
    onQuitForInstall: () => {},
  });
  const prompter: UpdatePrompter = new UpdatePrompter({
    now: () => world.now,
    getState: () => updater.getState(),
    getReminder: () => world.reminder,
    setReminder: (reminder) => { world.reminder = reminder; },
    isWindowShown: () => world.windowShown,
    openWindow: async () => {
      if (windowWorks) { world.windowShown = true; world.seenByOwner.push("window"); }
      return windowWorks;
    },
    notify: () => world.seenByOwner.push("notification"),
  });
  const check = async (silent: boolean) => {
    const state = await updater.checkForUpdates({ silent });
    await Promise.all(pending.splice(0));
    return state;
  };
  return {
    world, updater, prompter,
    inBackground: () => check(true),
    byOwner: () => check(false),
    /** Such requests wait until the returned function is called. */
    hold: (kind: "check" | "download") => {
      let open = () => {};
      gates[kind] = new Promise((resolve) => { open = resolve; });
      return () => { delete gates[kind]; open(); };
    },
  };
}

describe("what an update shows the owner", () => {
  it("a version found in the background brings up the window and no notification", async () => {
    const { world, inBackground } = rig();
    await inBackground();
    assert.deepEqual(world.seenByOwner, ["window"]);
  });

  it("a notification stands in for a window that cannot be shown", async () => {
    const { world, inBackground } = rig({ windowWorks: false });
    await inBackground();
    assert.deepEqual(world.seenByOwner, ["notification"]);
  });

  it("a check the owner asked for brings up nothing more", async () => {
    const { world, byOwner } = rig();
    assert.equal((await byOwner()).status, "available");
    assert.deepEqual(world.seenByOwner, []);
  });

  it("reminds a day after the window was last in front of the owner, and at once of a higher version", async () => {
    const { world, prompter, inBackground } = rig();
    await inBackground();
    world.now += REMIND_AFTER_MS;
    world.windowShown = false;
    prompter.seen();

    world.now += REMIND_AFTER_MS - 1;
    await inBackground();
    assert.equal(world.seenByOwner.length, 1, "too early");
    world.now += 1;
    await inBackground();
    assert.equal(world.seenByOwner.length, 2);

    world.windowShown = false;
    world.latest = "0.11.1";
    await inBackground();
    assert.equal(world.seenByOwner.length, 3);
  });

  it("an open window is left alone", async () => {
    const { world, inBackground } = rig();
    world.windowShown = true;
    await inBackground();
    assert.deepEqual(world.seenByOwner, []);
  });

  it("a finished download is reported once more, unless the window is open", async () => {
    const { world, inBackground, updater } = rig();
    await inBackground();
    const downloaded = { ...updater.getState(), status: "downloaded" as const };
    const opened: string[] = [];
    const after = (shown: boolean) => new UpdatePrompter({
      getState: () => downloaded, getReminder: () => world.reminder, setReminder: () => {}, isWindowShown: () => shown,
      openWindow: async () => { opened.push("window"); return true; }, notify: () => assert.fail("the window came up"),
    });
    await after(true).handle({ type: "downloaded" });
    assert.deepEqual(opened, []);
    await after(false).handle({ type: "downloaded" });
    assert.deepEqual(opened, ["window"]);
  });

  it("a skipped version is known but not pending, until a higher one or a download", async () => {
    const { world, updater, inBackground } = rig();
    await inBackground();
    world.windowShown = false;
    updater.skipVersion();
    assert.equal(world.skipped, "0.11.0");
    assert.equal(world.states.at(-1)?.pending, false, "the badge goes at once");

    world.now += 2 * REMIND_AFTER_MS;
    const again = await inBackground();
    assert.deepEqual([again.status, again.pending, world.seenByOwner.length], ["available", false, 1]);

    await updater.downloadUpdate();
    assert.deepEqual([world.skipped, updater.getState().pending], [undefined, true], "downloading takes the skip back");

    updater.skipVersion();
    world.latest = "0.12.0";
    assert.equal((await inBackground()).pending, true);
    assert.equal(world.seenByOwner.length, 2);
  });
});

describe("checks that fail or overlap", () => {
  it("a background check offline changes nothing and shows nothing", async () => {
    const { world, inBackground } = rig();
    await inBackground();
    world.online = false;
    const before = world.states.length;
    const after = await inBackground();
    assert.deepEqual([after.status, after.pending, after.latestVersion, after.error], ["available", true, "0.11.0", null]);
    assert.equal(world.states.length, before);
  });

  it("a check of the owner that fails says so and keeps the known version", async () => {
    const { world, byOwner } = rig();
    world.online = false;
    const unknown = await byOwner();
    assert.deepEqual([unknown.status, unknown.error], ["error", "offline"]);
    world.online = true;
    await byOwner();
    world.online = false;
    const known = await byOwner();
    assert.deepEqual([known.status, known.pending, known.error], ["available", true, "offline"]);
  });

  it("the owner asking during a background check sees it run, and its failure", async () => {
    const { world, updater, inBackground, byOwner, hold } = rig();
    world.online = false;
    const release = hold("check");
    const background = inBackground();
    assert.equal(updater.getState().status, "idle");
    const asked = byOwner();
    assert.equal(updater.getState().status, "checking");
    release();
    await background;
    assert.deepEqual([(await asked).status, (await asked).error], ["error", "offline"]);
  });

  it("a background check that ends during a download leaves the download alone", async () => {
    const { updater, inBackground, hold } = rig();
    await inBackground();
    const [answerCheck, answerDownload] = [hold("check"), hold("download")];
    const background = inBackground();
    const download = updater.downloadUpdate();
    answerCheck();
    assert.equal((await background).status, "downloading");
    answerDownload();
    assert.match((await download).error ?? "", /HTTP 404/);
  });
});

describe("update settings", () => {
  it("skipping a version covers the ones before it only", () => {
    assert.equal(isVersionSkipped("0.12.0", "v0.12.0"), true);
    assert.equal(isVersionSkipped("0.11.9", "0.12.0"), true);
    assert.equal(isVersionSkipped("0.12.1", "0.12.0"), false);
    assert.equal(isVersionSkipped("1.0.0", "1.0.0-rc.1"), false);
    assert.equal(isVersionSkipped("0.12.0", "garbage"), false);
    assert.equal(isVersionSkipped("0.12.0", undefined), false);
  });

  it("skip and reminder survive a restart, a damaged reminder is dropped", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "zeno-cfg-update-"));
    try {
      const file = path.join(dir, "desktop-config.json");
      const updateReminder = { version: "0.12.0", at: 5 };
      saveDesktopConfig(file, { ...DEFAULT_DESKTOP_CONFIG, skippedUpdateVersion: "0.12.0", updateReminder });
      const loaded = loadDesktopConfig(file);
      assert.deepEqual([loaded.skippedUpdateVersion, loaded.updateReminder], ["0.12.0", updateReminder]);
      fs.writeFileSync(file, JSON.stringify({ updateReminder: { version: "0.12.0", at: "x" } }));
      assert.equal(loadDesktopConfig(file).updateReminder, undefined);
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});
