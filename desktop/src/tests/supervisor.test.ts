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
  botConfigSignature, buildChildEnv, FEISHU_BOT_CONFIG_INVALID_EXIT, getCatchupSlotKey, isPrescreenDue, isRemindersDue,
  matchRhythmSlot, readBotEnabled, readPrescreenSettings, readSchedulesConfig, readWecomStreamEnabled, runDueRhythms,
  errorLine, shouldRestartFeishuBot, wecomStreamSignature, ZenoSupervisor, type DaemonStatusItem, type RhythmKind, type RhythmMode,
} from "../main/supervisor";

const dec = (day: number, h: number, m: number, s = 0) => new Date(2026, 11, day, h, m, s);

function withTempDir(prefix: string, fn: (dir: string) => void): void {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
  try { fn(dir); } finally { fs.rmSync(dir, { recursive: true, force: true }); }
}

function writeJson(filePath: string, data: unknown): void {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  fs.writeFileSync(filePath, JSON.stringify(data));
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

  it("enforces boot settle delay and interval checks for prescreen", () => {
    assert.deepEqual(
      [isPrescreenDue(95_000, 0, 30, 100_000), isPrescreenDue(105_000, 0, 30, 100_000), isPrescreenDue(105_000, 100_000, 30, 100_000), isPrescreenDue(100_000 + 30 * 60_000, 100_000, 30, 100_000)],
      [false, true, false, true],
    );
  });

  it("clamps prescreen interval to at least 5 minutes", () => {
    withTempDir("zeno-desktop-ev-", (tmp) => {
      writeJson(path.join(tmp, "config", "events.json"), { triage_prescreen: { enabled: true, interval_minutes: 1 } });
      assert.deepEqual(readPrescreenSettings(tmp), { enabled: true, intervalMinutes: 5 });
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
