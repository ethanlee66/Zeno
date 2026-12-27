import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import { startBridge } from "../main/bridge";
import { loadDesktopConfig, saveDesktopConfig } from "../main/config";
import { BACKEND_BINARIES, buildChildPath, readRuntimeJson, resolveBackendDir, resolveWorkspace } from "../main/paths";
import {
  botConfigSignature, buildChildEnv, FEISHU_BOT_CONFIG_INVALID_EXIT, getCatchupSlotKey, isRemindersDue,
  matchRhythmSlot, readBotEnabled, readPrescreenEnabled, readSchedulesConfig, readWecomStreamEnabled, runDueRhythms,
  errorLine, shouldRestartFeishuBot, wecomStreamSignature, ZenoSupervisor, type DaemonStatusItem, type RhythmKind, type RhythmMode,
} from "../main/supervisor";
import { changeTickDueAt, PathWatchers, readWechatWatchFiles, tickArgs, TickScheduler, type TickMode, type Timers } from "../main/tick";

const dec = (day: number, h: number, m: number, s = 0) => new Date(2026, 11, day, h, m, s);

function withTempDir(prefix: string, fn: (dir: string) => void): void {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
  try { fn(dir); } finally { fs.rmSync(dir, { recursive: true, force: true }); }
}

let writes = 0;
/** Every write gets its own modification time: two within one tick of the Windows file clock look like the same file. */
function writeJson(filePath: string, data: unknown): void {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  fs.writeFileSync(filePath, JSON.stringify(data));
  const time = new Date(Date.now() + ++writes);
  fs.utimesSync(filePath, time, time);
}

async function reqJson(url: string, method: "GET" | "POST", headers: Record<string, string>, body?: unknown) {
  const res = await fetch(url, {
    method,
    headers: { ...headers, ...(body !== undefined ? { "Content-Type": "application/json" } : {}) },
    ...(body !== undefined ? { body: JSON.stringify(body) } : {}),
  });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null };
}

describe("desktop paths & config", () => {
  it("resolves workspace and expands runtime.json extra_path", () => {
    withTempDir("zeno-desktop-paths-", (tmp) => {
      fs.mkdirSync(path.join(tmp, "backend"), { recursive: true });
      fs.writeFileSync(path.join(tmp, "backend", "Cargo.toml"), "[package]\n");
      writeJson(path.join(tmp, "config", "runtime.json"), { extra_path: ["~/custom-bin", "/opt/tools/bin"] });
      assert.deepEqual(resolveWorkspace({ env: { ZENO_CODE_DIR: tmp }, isPackaged: true, mainDir: "/nonexistent", homeDir: tmp }), { codeDir: path.resolve(tmp), zenoRoot: path.join(tmp, "ZenoData"), rootSource: "default" });
      assert.deepEqual(readRuntimeJson(tmp, tmp).extraPath, [path.join(tmp, "custom-bin"), "/opt/tools/bin"]);
      const platform = process.platform === "win32" ? "win32" : "linux";
      const delim = platform === "win32" ? ";" : ":";
      const parts = buildChildPath(tmp, ["/usr/bin", "/opt/tools/bin"].join(delim), platform, tmp).split(delim);
      assert.deepEqual([parts[0], parts[1], parts.filter((p) => p === "/opt/tools/bin").length], [path.join(tmp, "custom-bin"), "/opt/tools/bin", 1]);
      assert.ok(parts.includes(path.join(tmp, ".local", "bin")) && parts.includes("/usr/bin") && !parts.some((p) => p.startsWith("~")));
    });
  });

  it("saves and loads desktop config atomically", () => {
    withTempDir("zeno-desktop-cfg-", (tmp) => {
      const cfgPath = path.join(tmp, "desktop-config.json");
      const defaults = loadDesktopConfig(cfgPath);
      assert.deepEqual([defaults.port, defaults.launchAtLogin], [3721, true]);
      saveDesktopConfig(cfgPath, { ...defaults, codeDir: tmp, port: 4000, launchAtLogin: false });
      const reloaded = loadDesktopConfig(cfgPath);
      assert.deepEqual([reloaded.codeDir, reloaded.port, reloaded.launchAtLogin], [tmp, 4000, false]);
    });
  });

  it("requires all native backend binaries and honors an explicit directory", () => {
    withTempDir("zeno-desktop-native-", (tmp) => {
      const binDir = path.join(tmp, "backend", "target", "release");
      const ext = process.platform === "win32" ? ".exe" : "";
      fs.mkdirSync(binDir, { recursive: true });
      assert.equal(resolveBackendDir(tmp, undefined, process.platform, {}), null);
      for (const name of BACKEND_BINARIES) {
        const bin = path.join(binDir, name + ext);
        fs.writeFileSync(bin, "native fixture");
        fs.chmodSync(bin, 0o755);
      }
      assert.equal(resolveBackendDir(tmp, undefined, process.platform, {}), binDir);
      assert.equal(resolveBackendDir("/missing", binDir, process.platform, {}), binDir);
      fs.unlinkSync(path.join(binDir, "zeno-sync" + ext));
      assert.equal(resolveBackendDir(tmp, undefined, process.platform, {}), null);
    });
  });

  it("deduplicates Windows mixed-case Path and strips mixed-case agent env vars", () => {
    const env = buildChildEnv(
      { codeDir: "/code", zenoRoot: "/data", childPath: "/custom;/sys", bridgeUrl: "http://127.0.0.1:9", bridgeToken: "tok" },
      { Path: "C:\\Windows\\System32", Agy_Session: "1", KEEP_PROXY: "http://127.0.0.1:7897" },
    );
    assert.equal(env.Path, undefined);
    assert.equal(env.PATH, "/custom;/sys");
    assert.equal(env.Agy_Session, undefined);
    assert.equal(env.KEEP_PROXY, "http://127.0.0.1:7897");
  });
});

describe("desktop supervisor bridge", () => {
  it("enforces bearer auth and serves daemon & notify endpoints", async () => {
    const notifications: Array<{ title: string; subtitle: string; body: string }> = [];
    const restarted: string[] = [];
    const mockDaemons: DaemonStatusItem[] = [{
      key: "feishu_events", label: "desktop.feishu-events", title: "飞书 WebSocket 事件流",
      loaded: true, running: true, pid: "4321", last_exit: null, managed_by: "desktop",
    }];
    const bridge = await startBridge({
      getDaemonStatuses: () => mockDaemons,
      restartDaemon: async (name) => { restarted.push(name); return { ok: true, label: `desktop.${name}` }; },
      onNotify: (n) => notifications.push(n),
    });
    try {
      const auth = { Authorization: `Bearer ${bridge.token}` };
      assert.equal((await reqJson(`${bridge.url}/daemons`, "GET", {})).status, 401);
      assert.deepEqual(await reqJson(`${bridge.url}/daemons`, "GET", auth), { status: 200, json: mockDaemons });
      const refused = await reqJson(`${bridge.url}/daemons/restart`, "POST", auth, { name: "prescreen" });
      assert.deepEqual([refused.status, refused.json.error], [400, "只能重启：feishu-events / wecom-events"]);
      assert.equal((await reqJson(`${bridge.url}/daemons/restart`, "POST", auth, { name: "feishu-events" })).status, 200);
      assert.deepEqual(restarted, ["feishu-events"]);
      const note = { title: "Zeno", subtitle: "测试", body: "一切正常" };
      assert.equal((await reqJson(`${bridge.url}/notify`, "POST", auth, note)).status, 200);
      assert.deepEqual(notifications, [note]);
    } finally { await bridge.close(); }
  });
});

describe("desktop supervisor schedule helpers", () => {
  it("matches weekday catchup slots only at 12:30 and 18:30", () => {
    assert.deepEqual(
      [dec(4, 12, 30), dec(4, 18, 30), dec(4, 12, 31), dec(5, 12, 30), dec(6, 18, 30)].map(getCatchupSlotKey),
      ["2026-12-04-12:30", "2026-12-04-18:30", null, null, null],
    );
  });

  it("runs new-message triage unless the config turns it off", () => {
    withTempDir("zeno-desktop-ev-", (tmp) => {
      const eventsFile = path.join(tmp, "config", "events.json");
      assert.equal(readPrescreenEnabled(tmp), true);
      writeJson(eventsFile, { triage_prescreen: { interval_minutes: 60 } });
      assert.equal(readPrescreenEnabled(tmp), true);
      writeJson(eventsFile, { triage_prescreen: { enabled: false } });
      assert.equal(readPrescreenEnabled(tmp), false);
    });
  });

  it("reads reminder schedules, ignores legacy brief keys and matches 2m reminders & rhythm slots", () => {
    withTempDir("zeno-desktop-sched-", (tmp) => {
      const def = readSchedulesConfig(tmp);
      assert.deepEqual([def.reminders.intervalMinutes, def.housekeeping], [2, { enabled: true, time: "23:00", days: [1, 2, 3, 4, 5, 6, 7] }]);
      writeJson(path.join(tmp, "config", "events.json"), {
        schedules: {
          reminders: { enabled: true, interval_minutes: 3 },
          // Legacy keys from before the brief rhythms were removed: ignored without error.
          morning_brief: { enabled: true, time: "09:15", days: [1, 2, 3, 4, 5] },
          weekly_review: { enabled: true, time: "20:00", days: [7] },
          housekeeping: { enabled: false, time: "06:00", days: [1] },
        },
      });
      const custom = readSchedulesConfig(tmp);
      assert.equal(custom.reminders.intervalMinutes, 3);
      assert.deepEqual(Object.keys(custom).sort(), ["housekeeping", "memory_dream", "reminders"]);
      assert.deepEqual(custom.housekeeping, def.housekeeping, "housekeeping is fixed, not read from events.json");
      assert.deepEqual([isRemindersDue(9_000, 0, 2, 10_000), isRemindersDue(15_000, 0, 2, 10_000), isRemindersDue(15_000, 10_000, 2, 10_000), isRemindersDue(130_000, 10_000, 2, 10_000)], [false, true, false, true]);
      const weekly = { enabled: true, time: "20:00", days: [7] };
      const slotCases: Array<[Date, string | null]> = [
        [dec(6, 20, 0), "housekeeping:2026-12-06-20:00"],
        [dec(5, 20, 0), null],
        [dec(6, 20, 7), "housekeeping:2026-12-06-20:00"],
        [dec(6, 20, 11), null],
        [dec(6, 19, 59), null],
      ];
      for (const [dt, expected] of slotCases) assert.equal(matchRhythmSlot(dt, weekly, "housekeeping"), expected);
      assert.equal(matchRhythmSlot(dec(7, 23, 0), custom.housekeeping, "housekeeping"), "housekeeping:2026-12-07-23:00");
    });
  });

  it("clamps reminder interval to at most 10 minutes (inside the 15m soon window)", () => {
    withTempDir("zeno-desktop-rem-", (tmp) => {
      writeJson(path.join(tmp, "config", "events.json"), { schedules: { reminders: { enabled: true, interval_minutes: 45 } } });
      assert.equal(readSchedulesConfig(tmp).reminders.intervalMinutes, 10);
      assert.deepEqual([isRemindersDue(10 * 60_000, 1, 45, 0), isRemindersDue(10 * 60_000 + 1, 1, 45, 0)], [false, true]);
    });
  });
});

describe("desktop supervisor rhythm scheduling", () => {
  // Housekeeping and memory-dream moved onto the same slot so collisions can be exercised.
  const collidingSchedules = (dreamEnabled = true) => {
    const sched = readSchedulesConfig(path.join(os.tmpdir(), "zeno-desktop-nonexistent-root"));
    sched.housekeeping = { enabled: true, time: "22:30", days: [1, 2, 3, 4, 5, 6, 7] };
    sched.memory_dream = { enabled: dreamEnabled, time: "22:30", days: [7] };
    return sched;
  };

  it("schedules housekeeping daily at 23:00, also when dreaming is off", () => {
    withTempDir("zeno-desktop-hk-", (tmp) => {
      writeJson(path.join(tmp, "config", "memory.json"), { dreaming: { mode: "off" } });
      const sched = readSchedulesConfig(tmp);
      assert.equal(sched.memory_dream.enabled, false);
      for (const day of [1, 2, 3, 4, 5, 6, 7]) {
        const fired: RhythmMode[] = [];
        assert.equal(runDueRhythms(dec(day, 23, 0), sched, new Map(), () => 0, (m) => (fired.push(m), true)), "housekeeping", `day ${day}`);
        assert.deepEqual(fired, ["housekeeping"]);
      }
      const consumed = new Map<RhythmKind, string>();
      assert.equal(runDueRhythms(dec(6, 23, 0), sched, consumed, () => 0, () => true), "housekeeping");
      assert.equal(consumed.get("housekeeping"), "housekeeping:2026-12-06-23:00");
      assert.equal(runDueRhythms(dec(6, 23, 5), sched, consumed, () => 0, () => true), null);
      assert.equal(runDueRhythms(dec(6, 22, 59), sched, new Map(), () => 0, () => true), null);
    });
  });

  it("retries a refused colliding rhythm on a later tick within the grace window", () => {
    const sched = collidingSchedules(), consumed = new Map<RhythmKind, string>(), lastAt = new Map<RhythmKind, number>();
    let busy = false;
    const fired: RhythmMode[] = [];
    const trigger = (mode: RhythmMode) => (!busy ? ((busy = true), fired.push(mode), true) : false);
    const read = (k: RhythmKind) => lastAt.get(k) ?? 0;

    assert.equal(runDueRhythms(dec(6, 22, 30), sched, consumed, read, trigger), "housekeeping");
    assert.equal(runDueRhythms(dec(6, 22, 31), sched, consumed, read, trigger), null);
    assert.equal(consumed.has("memory_dream"), false);
    busy = false;
    lastAt.set("housekeeping", dec(6, 22, 30, 5).getTime());
    assert.equal(runDueRhythms(dec(6, 22, 35), sched, consumed, read, trigger), "memory-dream");
    assert.equal(consumed.get("memory_dream"), "memory_dream:2026-12-06-22:30");
    busy = false;
    assert.equal(runDueRhythms(dec(6, 22, 38), sched, consumed, read, trigger), null);
    assert.deepEqual(fired, ["housekeeping", "memory-dream"]);
  });

  it("does not double-fire when the rhythm already ran for this slot (lastAt >= slotStart)", () => {
    const sched = collidingSchedules(false), consumed = new Map<RhythmKind, string>(), fired: RhythmMode[] = [];
    const ranAt = dec(6, 22, 30).getTime();
    assert.equal(runDueRhythms(dec(6, 22, 33), sched, consumed, (k) => (k === "housekeeping" ? ranAt : 0), (m) => (fired.push(m), true)), null);
    assert.deepEqual(fired, []);
    assert.equal(consumed.get("housekeeping"), "housekeeping:2026-12-06-22:30");
    assert.equal(runDueRhythms(dec(6, 22, 30), sched, new Map(), () => dec(5, 22, 30).getTime(), () => true), "housekeeping");
  });

  it("does not fire after the grace window has passed", () => {
    const sched = collidingSchedules(), consumed = new Map<RhythmKind, string>(), fired: RhythmMode[] = [];
    const trigger = (mode: RhythmMode) => (fired.push(mode), true);
    assert.equal(runDueRhythms(dec(6, 22, 40, 1), sched, consumed, () => 0, trigger), null);
    assert.equal(runDueRhythms(dec(6, 23, 0), sched, consumed, () => 0, trigger), null);
    assert.deepEqual(fired, []);
    assert.equal(runDueRhythms(dec(6, 22, 40), sched, consumed, () => 0, trigger), "housekeeping");
  });

  it("frees a slot for one retry when the spawned rhythm exits non-zero", () => {
    const sched = collidingSchedules(false), consumed = new Map<RhythmKind, string>(), fired: RhythmMode[] = [];
    let fail: (() => void) | null = null;
    const trigger = (mode: RhythmMode, onFailed: () => void) => ((fired.push(mode), fail = onFailed), true);

    assert.equal(runDueRhythms(dec(6, 22, 30), sched, consumed, () => 0, trigger), "housekeeping");
    assert.equal(runDueRhythms(dec(6, 22, 31), sched, consumed, () => 0, trigger), null);
    fail!();
    assert.equal(runDueRhythms(dec(6, 22, 32), sched, consumed, () => 0, trigger), "housekeeping");
    fail!();
    assert.equal(runDueRhythms(dec(6, 22, 33), sched, consumed, () => 0, trigger), null);
    assert.deepEqual(fired, ["housekeeping", "housekeeping"]);
    assert.equal(runDueRhythms(dec(6, 22, 41), sched, new Map(), () => 0, trigger), null);
  });

  it("schedules memory-dream from config/memory.json on its own job, unblocked by busy housekeeping", () => {
    withTempDir("zeno-desktop-dream-", (tmp) => {
      assert.deepEqual(readSchedulesConfig(tmp).memory_dream, { enabled: true, time: "23:30", days: [1, 2, 3, 4, 5, 6, 7] });
      writeJson(path.join(tmp, "config", "memory.json"), { dreaming: { mode: "shadow", time: "23:45" } });
      const sched = readSchedulesConfig(tmp);
      assert.equal(sched.memory_dream.time, "23:45");
      sched.housekeeping.time = "23:45";
      // Housekeeping's job is busy (refused) at the same slot: memory-dream still fires.
      const consumed = new Map<RhythmKind, string>(), fired: RhythmMode[] = [];
      const trigger = (mode: RhythmMode) => (mode === "housekeeping" ? false : (fired.push(mode), true));
      assert.equal(runDueRhythms(dec(6, 23, 45), sched, consumed, () => 0, trigger), "memory-dream");
      assert.equal(consumed.get("memory_dream"), "memory_dream:2026-12-06-23:45");
      assert.equal(runDueRhythms(dec(6, 23, 46), sched, consumed, () => 0, trigger), null);
      assert.equal(runDueRhythms(dec(7, 23, 46), sched, new Map(), (k) => (k === "memory_dream" ? dec(7, 23, 45, 30).getTime() : 0), trigger), null, "already ran");
      assert.deepEqual(fired, ["memory-dream"]);
      writeJson(path.join(tmp, "config", "memory.json"), { dreaming: { mode: "off", time: "25:99" } });
      assert.deepEqual([readSchedulesConfig(tmp).memory_dream.enabled, readSchedulesConfig(tmp).memory_dream.time], [false, "23:30"]);
      assert.equal(runDueRhythms(dec(6, 23, 30), readSchedulesConfig(tmp), new Map(), () => 0, () => true), null);
    });
  });

  it("keeps a grace window that crosses midnight on the slot's own date", () => {
    const sched = collidingSchedules(false);
    sched.housekeeping = { enabled: true, time: "23:55", days: [7] };
    const consumed = new Map<RhythmKind, string>();
    assert.equal(runDueRhythms(dec(7, 0, 2), sched, consumed, () => 0, () => true), "housekeeping");
    assert.equal(consumed.get("housekeeping"), "housekeeping:2026-12-06-23:55");
  });

  it("enables feishu-bot daemon only when config/bot.json has profile and valid ou_ owner", () => {
    withTempDir("zeno-bot-cfg-", (dir) => {
      const botFile = path.join(dir, "config", "bot.json");
      assert.equal(readBotEnabled(dir), false);
      for (const [cfg, expected] of [
        [{ enabled: true, feishu: { profile: "personal_bot", owner_open_id: "invalid" } }, false],
        [{ enabled: true, feishu: { profile: "personal_bot", owner_open_id: "ou_owner1" } }, true],
        [{ enabled: false, feishu: { profile: "personal_bot", owner_open_id: "ou_owner1" } }, false],
      ] as const) {
        writeJson(botFile, cfg);
        assert.equal(readBotEnabled(dir), expected);
      }
    });
  });

  it("does not restart feishu-bot after a config-invalid exit until the config changes", () => {
    assert.equal(FEISHU_BOT_CONFIG_INVALID_EXIT, 1);
    assert.deepEqual(
      [shouldRestartFeishuBot(0, true), shouldRestartFeishuBot(2, true), shouldRestartFeishuBot(null, true), shouldRestartFeishuBot(1, true), shouldRestartFeishuBot(0, false)],
      [true, true, true, false, false],
    );
    withTempDir("zeno-bot-sig-", (dir) => {
      const botFile = path.join(dir, "config", "bot.json");
      const botCfg = (profile: string) => ({ enabled: true, feishu: { profile, owner_open_id: "ou_owner1" } });
      writeJson(botFile, botCfg("acme"));
      const feishu = (profile: string) => ({ version: 2, connections: [{ id: "company-feishu", kind: "feishu", workspace: "company", enabled: true, config: { profile, streams: [{ event_key: "im.message.receive_v1", enabled: true }] } }] });
      writeJson(path.join(dir, "config", "sources.json"), feishu("acme"));
      const blocked = botConfigSignature(dir);
      assert.equal(botConfigSignature(dir), blocked);
      writeJson(botFile, botCfg("personal_bot")); assert.notEqual(botConfigSignature(dir), blocked);
      writeJson(botFile, botCfg("acme")); assert.equal(botConfigSignature(dir), blocked);
      writeJson(path.join(dir, "config", "sources.json"), { version: 2, connections: [] }); assert.notEqual(botConfigSignature(dir), blocked);
    });
  });

  it("enables wecom-events daemon only when an enabled wecom collector has stream_enabled and bot_id", () => {
    withTempDir("zeno-wecom-cfg-", (dir) => {
      const srcFile = path.join(dir, "config", "sources.json");
      assert.equal(readWecomStreamEnabled(dir), false);
      const doc = (enabled: boolean, config: Record<string, unknown>) => ({ version: 2, connections: [{ id: "work-wecom", kind: "wecom", workspace: "work", enabled, config }] });
      for (const [cfg, expected] of [
        [doc(true, { stream_enabled: false, bot_id: "bot_1" }), false],
        [doc(true, { stream_enabled: true, bot_id: "" }), false],
        [doc(false, { stream_enabled: true, bot_id: "bot_1" }), false],
        [doc(true, { stream_enabled: true, bot_id: "bot_1" }), true],
      ] as const) {
        writeJson(srcFile, cfg);
        assert.equal(readWecomStreamEnabled(dir), expected);
      }
      const sig1 = wecomStreamSignature(dir);
      assert.equal(sig1, crypto.createHash("sha256").update("work#work-wecom|bot_1|||").digest("hex"));
      writeJson(srcFile, doc(true, { stream_enabled: true, bot_id: "bot_2" }));
      assert.notEqual(wecomStreamSignature(dir), sig1);
    });
  });

  it("reports opt-in daemons as loaded only when enabled and refuses to restart a disabled wecom stream", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "zeno-loaded-"));
    try {
      const sup = new ZenoSupervisor({ codeDir: dir, zenoRoot: dir, backendDir: dir, childPath: "", port: 1, bridgeUrl: "", bridgeToken: "", getLocale: () => "en" });
      const unloaded = () => sup.getDaemonStatuses().filter((d) => !d.loaded).map((d) => d.key);
      assert.deepEqual(unloaded(), ["wecom_events", "feishu_bot"]);
      assert.deepEqual(await sup.restartDaemon("wecom-events"), { ok: false, error: "The WeCom AI Bot stream is not enabled" });
      assert.equal(fs.existsSync(path.join(dir, "state")), false, "nothing was spawned");
      writeJson(path.join(dir, "config", "sources.json"), { version: 2, connections: [{ id: "w", kind: "wecom", workspace: "work", enabled: true, config: { stream_enabled: true, bot_id: "b" } }] });
      assert.deepEqual(unloaded(), ["feishu_bot"]);
      writeJson(path.join(dir, "config", "bot.json"), { enabled: true, feishu: { profile: "p", owner_open_id: "ou_1" } });
      assert.deepEqual(unloaded(), []);
    } finally { fs.rmSync(dir, { recursive: true, force: true }); }
  });

  it("writes its own log lines in the backend's levelled format", () => {
    assert.match(errorLine("spawn error: x"), /^\[\d{4}-\d\d-\d\dT[\d:.]+Z\] \[error\] \[desktop-supervisor\] spawn error: x\n$/);
  });

  it("reads only sources.json connections for the wecom stream (the old domains layout has none)", () => {
    withTempDir("zeno-wecom-v2-", (dir) => {
      const srcFile = path.join(dir, "config", "sources.json");
      const conn = (extra: Record<string, unknown>) => ({ id: "work-wecom", kind: "wecom", workspace: "work", enabled: true, config: { stream_enabled: true, bot_id: "bot_1" }, ...extra });
      writeJson(srcFile, { domains: { work: { wecom: { enabled: true, stream_enabled: true, bot_id: "bot_1" } } } });
      assert.equal(readWecomStreamEnabled(dir), false);
      writeJson(srcFile, { version: 2, connections: [conn({ enabled: false })] });
      assert.equal(readWecomStreamEnabled(dir), false);
      writeJson(srcFile, { version: 2, connections: [conn({})] });
      assert.equal(readWecomStreamEnabled(dir), true);
      const sig1 = wecomStreamSignature(dir);
      writeJson(srcFile, { version: 2, connections: [conn({ config: { stream_enabled: true, bot_id: "bot_2" } })] });
      assert.notEqual(wecomStreamSignature(dir), sig1);
      writeJson(srcFile, { version: 2, connections: [{ id: "work-github", kind: "github", enabled: true, config: { stream_enabled: true, bot_id: "x" } }] });
      assert.equal(readWecomStreamEnabled(dir), false);
      writeJson(srcFile, { version: 2, connections: "bad" });
      assert.equal(readWecomStreamEnabled(dir), false);
    });
  });
});

async function waitFor(what: string, ok: () => boolean, timeoutMs = 30_000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (!ok()) {
    assert.ok(Date.now() < deadline, `timed out: ${what}`);
    await new Promise((r) => setTimeout(r, 20));
  }
}

async function withTempDirAsync(prefix: string, fn: (dir: string) => Promise<void>): Promise<void> {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
  try { await fn(dir); } finally { fs.rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 }); }
}

describe("desktop WeChat file watchers", () => {
  /** Records every watcher by path; `emit` plays the part of the OS. */
  const fakeWatch = () => {
    const open = new Map<string, { emit: (event: string) => void; fail: () => void }>();
    const refused = new Set<string>();
    let opened = 0;
    const watch = (file: string, listener: (event: string) => void) => {
      if (refused.has(file)) throw new Error("EMFILE");
      opened++;
      let onError = () => {};
      const entry = { emit: listener, fail: () => onError() };
      open.set(file, entry);
      const handle = { close: () => { if (open.get(file) === entry) open.delete(file); }, on: (_: string, cb: () => void) => { onError = cb; return handle; } };
      return handle as never;
    };
    return { open, refused, watch, opened: () => opened };
  };

  it("adds, drops and reopens watchers, and covers a list only when every path is live", () => {
    withTempDir("zeno-watch-", (dir) => {
      const [a, b, missing] = ["a.db", "b.db", "missing.db"].map((n) => path.join(dir, n));
      fs.writeFileSync(a, "a"); fs.writeFileSync(b, "b");
      const fake = fakeWatch();
      let changes = 0;
      const w = new PathWatchers(() => changes++, fake.watch);
      w.sync([a, b]);
      assert.deepEqual([[...fake.open.keys()], w.covers([a, b]), changes], [[a, b], true, 2], "a new watcher counts as a change");
      w.sync([a, b]);
      assert.deepEqual([fake.opened(), changes], [2, 2], "unchanged list: nothing reopened");
      w.sync([a]);
      assert.deepEqual([[...fake.open.keys()], w.covers([a, b])], [[a], false]);

      w.sync([a, missing]);
      assert.deepEqual([w.covers([a]), w.covers([a, missing])], [true, false], "missing path is not watched");
      fake.refused.add(b);
      w.sync([a, b]);
      assert.equal(w.covers([a, b]), false, "refused path is not watched");

      changes = 0;
      fake.open.get(a)!.emit("rename");
      assert.deepEqual([w.covers([a]), changes], [true, 1], "rename event for a write in place keeps the watcher");
      fs.writeFileSync(`${a}.new`, "a2"); fs.renameSync(`${a}.new`, a);
      fake.open.get(a)!.emit("rename");
      assert.deepEqual([w.covers([a]), changes], [false, 2], "replaced file: closed until the next pass");
      w.sync([a]);
      assert.deepEqual([w.covers([a]), changes], [true, 3]);
      fs.writeFileSync(`${a}.new`, "a3"); fs.renameSync(`${a}.new`, a);
      const before = fake.opened();
      w.sync([a]);
      assert.deepEqual([fake.opened(), w.covers([a])], [before + 1, true], "a replacement without an event is noticed too");

      fake.open.get(a)!.fail();
      assert.equal(w.covers([a]), false);
      w.sync([a]);
      assert.equal(w.covers([a]), true);
      w.close();
      assert.equal(fake.open.size, 0);
    });
  });

  // Windows reports such writes only once the handle closes; the backend then polls (`wechat_watch_deaf` in events/tick.rs).
  it("really notices writes to a file another handle keeps open", { skip: process.platform === "win32" }, async () => {
    await withTempDirAsync("zeno-watch-real-", async (dir) => {
      const file = path.join(dir, "message.db-wal");
      fs.writeFileSync(file, Buffer.alloc(8192));
      const fd = fs.openSync(file, "r+");
      let changes = 0;
      const w = new PathWatchers(() => changes++);
      try {
        w.sync([file]);
        assert.equal(w.covers([file]), true);
        await new Promise((r) => setTimeout(r, 200));
        for (const [what, offset] of [["in place", 0], ["in place again", 100], ["append", 8192]] as const) {
          changes = 0;
          fs.writeSync(fd, "x", offset);
          await waitFor(`write ${what}`, () => changes > 0);
          assert.equal(w.covers([file]), true, `${what}: still watched`);
        }
      } finally { w.close(); fs.closeSync(fd); }
    });
  });

  it("reads the watch list and tells an unreadable state file from an empty list", () => {
    withTempDir("zeno-watch-list-", (dir) => {
      const stateFile = path.join(dir, "state", "event_state.json");
      assert.equal(readWechatWatchFiles(dir), null);
      writeJson(stateFile, { last_prescreen_at: "x" });
      assert.deepEqual(readWechatWatchFiles(dir), []);
      writeJson(stateFile, { wechat_watch_files: ["/a", 1, "", "/b"] });
      assert.deepEqual(readWechatWatchFiles(dir), ["/a", "/b"]);
      fs.writeFileSync(stateFile, "{\"wechat_");
      assert.equal(readWechatWatchFiles(dir), null);
    });
  });

  it("builds the tick arguments", () => {
    assert.deepEqual(
      [tickArgs(false, false), tickArgs(true, false), tickArgs(true, true), tickArgs(false, true)],
      [[], ["--wechat-watched"], ["--wechat-watched", "--wechat-changed"], ["--wechat-changed"]],
    );
  });
});

describe("desktop tick scheduler", () => {
  /** Scheduler on a fake clock; `runs` lists what was started and when (seconds). */
  const setup = () => {
    let now = 0;
    const pending = new Map<number, { at: number; fn: () => void }>();
    let nextId = 1;
    const timers: Timers = {
      now: () => now,
      set: (fn, ms) => { pending.set(nextId, { at: now + ms, fn }); return nextId++; },
      clear: (id) => { pending.delete(id as number); },
    };
    const state = { allowed: true, spawns: true };
    const runs: Array<[number, TickMode, boolean]> = [];
    const ticks = new TickScheduler({
      run: (mode, changed) => state.spawns && (runs.push([now / 1000, mode, changed]), true),
      autoAllowed: () => state.allowed,
    }, timers);
    const advanceTo = (sec: number) => {
      for (;;) {
        const due = [...pending].filter(([, p]) => p.at <= sec * 1000).sort(([, x], [, y]) => x.at - y.at)[0];
        if (!due) break;
        pending.delete(due[0]);
        now = Math.max(now, due[1].at);
        due[1].fn();
      }
      now = sec * 1000;
    };
    return { ticks, state, runs, advanceTo, pending };
  };

  it("debounces from the first change, even under continuous changes", () => {
    const { ticks, runs, advanceTo } = setup();
    for (let s = 0; s <= 4; s++) { advanceTo(s); ticks.noteChange(); }
    advanceTo(6);
    assert.deepEqual(runs, [[5, "tick", true]]);
  });

  it("keeps 15 s between change-triggered ticks", () => {
    assert.deepEqual([changeTickDueAt(100_000, Number.NEGATIVE_INFINITY), changeTickDueAt(100_000, 95_000), changeTickDueAt(100_000, 80_000)], [105_000, 110_000, 105_000]);
    const { ticks, runs, advanceTo } = setup();
    ticks.noteChange();
    advanceTo(5);
    ticks.onExit();
    advanceTo(6);
    ticks.noteChange();
    advanceTo(19);
    assert.equal(runs.length, 1);
    advanceTo(20);
    assert.deepEqual(runs, [[5, "tick", true], [20, "tick", true]]);
  });

  it("remembers a change during a running tick and starts one after it exits", () => {
    const { ticks, runs, advanceTo } = setup();
    ticks.pass();
    advanceTo(1);
    ticks.noteChange();
    advanceTo(40);
    assert.deepEqual(runs, [[0, "tick", false]]);
    ticks.onExit();
    advanceTo(40);
    assert.deepEqual(runs[1], [40, "tick", true]);
    // The same during that change-triggered tick: the spacing still holds.
    advanceTo(42);
    ticks.noteChange();
    advanceTo(48);
    ticks.onExit();
    advanceTo(54);
    assert.equal(runs.length, 2);
    advanceTo(55);
    assert.deepEqual(runs[2], [55, "tick", true]);
  });

  it("lets the scheduled tick consume a remembered change once", () => {
    const { ticks, runs, advanceTo, pending } = setup();
    ticks.noteChange();
    advanceTo(2);
    ticks.pass();
    assert.deepEqual([runs, pending.size], [[[2, "tick", true]], 0]);
    ticks.onExit();
    advanceTo(30);
    ticks.pass();
    assert.deepEqual(runs[1], [30, "tick", false]);
  });

  it("keeps the change when nothing was spawned or automatic ticks are off", () => {
    for (const key of ["spawns", "allowed"] as const) {
      const { ticks, state, runs, advanceTo, pending } = setup();
      state[key] = false;
      ticks.noteChange();
      advanceTo(10);
      ticks.pass();
      assert.deepEqual([runs, pending.size], [[], 0], key);
      state[key] = true;
      advanceTo(30);
      ticks.pass();
      assert.deepEqual(runs, [[30, "tick", true]], key);
    }
  });

  it("queues a manual run behind a running tick and keeps the remembered change", () => {
    const { ticks, state, runs, advanceTo } = setup();
    state.allowed = false;
    assert.equal(ticks.runNow(), true, "manual runs ignore the switch");
    assert.equal(ticks.runNow(), false, "one is already running");
    ticks.onExit();
    state.allowed = true;
    ticks.pass();
    ticks.noteChange();
    assert.deepEqual([ticks.runNow(), ticks.runNow()], [true, true]);
    advanceTo(3);
    ticks.onExit();
    assert.deepEqual(runs.map(([, mode]) => mode), ["prescreen", "tick", "prescreen"]);
    ticks.onExit();
    advanceTo(5);
    assert.deepEqual(runs[3], [5, "tick", true]);
    ticks.onExit();
    advanceTo(30);
    assert.equal(runs.length, 4, "the manual run is not repeated");
  });

  it("starts nothing after stop", () => {
    const { ticks, runs, advanceTo, pending } = setup();
    ticks.pass();
    ticks.noteChange();
    ticks.runNow();
    ticks.stop();
    ticks.onExit();
    ticks.noteChange();
    ticks.pass();
    assert.equal(ticks.runNow(), false);
    advanceTo(100);
    assert.deepEqual([runs.length, pending.size], [1, 0]);
  });
});

describe("desktop supervisor ticks", { skip: process.platform === "win32" && "needs a shell script as the router" }, () => {
  /** A supervisor whose router is a script that logs its arguments and runs until `go` exists. */
  const withRouter = (fn: (ctx: { dir: string; sup: ZenoSupervisor; pass: () => void; calls: () => string[]; release: () => void; hold: () => void; idle: () => Promise<void> }) => Promise<void>) =>
    withTempDirAsync("zeno-tick-", async (dir) => {
      const log = path.join(dir, "calls.log"), go = path.join(dir, "go");
      const router = path.join(dir, "zeno-event-router");
      fs.writeFileSync(router, `#!/bin/sh\n[ "$2" = tick ] || [ "$2" = prescreen ] || exit 0\necho "$*" >> "${log}"\nwhile [ ! -e "${go}" ]; do sleep 0.02; done\n`);
      fs.chmodSync(router, 0o755);
      fs.writeFileSync(go, "");
      fs.mkdirSync(path.join(dir, "inbox", "wechat", "queue"), { recursive: true });
      writeJson(path.join(dir, "config", "events.json"), { schedules: { reminders: { enabled: false } } });
      const sup = new ZenoSupervisor({ codeDir: dir, zenoRoot: dir, backendDir: dir, childPath: "/usr/bin:/bin", port: 1, bridgeUrl: "", bridgeToken: "", externalServer: true });
      const calls = () => (fs.existsSync(log) ? fs.readFileSync(log, "utf-8").split("\n").filter(Boolean) : []);
      const running = () => sup.getDaemonStatuses().some((d) => d.key === "prescreen" && d.running);
      try {
        await fn({
          dir, sup, calls,
          pass: () => (sup as unknown as { tickSchedules(): void }).tickSchedules(),
          release: () => fs.writeFileSync(go, ""), hold: () => fs.rmSync(go, { force: true }),
          idle: () => waitFor("router exit", () => !running()),
        });
      } finally { await sup.stopAll(); }
    });

  it("passes --wechat-watched only while every listed file and the queue folder are watched", async () => {
    await withRouter(async ({ dir, pass, calls, idle }) => {
      const stateFile = path.join(dir, "state", "event_state.json"), db = path.join(dir, "message.db");
      fs.writeFileSync(db, "x");
      const round = async (n: number) => { pass(); await waitFor(`call ${n}`, () => calls().length === n); await idle(); return calls()[n - 1]; };
      assert.equal(await round(1), "--mode tick --wechat-changed", "no state file yet: the list is unknown");
      await new Promise((r) => setTimeout(r, 500)); // macOS may still deliver the creation of the queue folder
      writeJson(stateFile, { wechat_watch_files: [db] });
      assert.equal(await round(2), "--mode tick --wechat-watched --wechat-changed");
      assert.equal(await round(3), "--mode tick --wechat-watched");
      writeJson(stateFile, { wechat_watch_files: [db, path.join(dir, "gone.db")] });
      assert.equal(await round(4), "--mode tick");
      writeJson(stateFile, {});
      assert.equal(await round(5), "--mode tick --wechat-watched");
    });
  });

  it("runs a manual prescreen after the running tick", async () => {
    await withRouter(async ({ sup, pass, calls, release, hold, idle }) => {
      hold();
      pass();
      await waitFor("tick", () => calls().length === 1);
      assert.equal(sup.triggerPrescreenNow(), true);
      assert.equal(calls().length, 1);
      release();
      await waitFor("manual run", () => calls().length === 2);
      await idle();
      assert.equal(calls()[1], "--mode prescreen");
    });
  });

  it("starts no tick when triage is off, and recovers when the router could not be started", async () => {
    await withRouter(async ({ dir, sup, pass, calls }) => {
      const eventsFile = path.join(dir, "config", "events.json"), router = path.join(dir, "zeno-event-router");
      const status = () => sup.getDaemonStatuses().find((d) => d.key === "prescreen")!;
      writeJson(eventsFile, { schedules: { reminders: { enabled: false } }, triage_prescreen: { enabled: false } });
      pass();
      assert.equal(status().running, false);
      writeJson(eventsFile, { schedules: { reminders: { enabled: false } } });
      fs.renameSync(router, `${router}.away`);
      assert.equal(sup.triggerPrescreenNow(), false);
      pass();
      assert.equal(status().running, false);
      fs.renameSync(`${router}.away`, router);
      pass();
      await waitFor("tick", () => calls().length === 1);
      assert.equal(calls()[0], "--mode tick --wechat-changed", "the change survived the failed start");
    });
  });

  it("starts nothing after stopAll", async () => {
    await withRouter(async ({ dir, sup, pass, calls, hold }) => {
      hold();
      sup.start();
      (sup as unknown as { bootHoldUntilMs: number }).bootHoldUntilMs = 0;
      pass();
      await waitFor("tick", () => calls().length === 1);
      sup.triggerPrescreenNow();
      fs.writeFileSync(path.join(dir, "inbox", "wechat", "queue", "a.json"), "{}");
      await sup.stopAll();
      pass();
      sup.onResume();
      sup.start();
      assert.equal(sup.triggerPrescreenNow(), false);
      await new Promise((r) => setTimeout(r, 200));
      assert.equal(calls().length, 1);
      assert.ok(sup.getDaemonStatuses().every((d) => !d.running));
    });
  });
});
