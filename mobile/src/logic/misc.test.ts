/// <reference types="node" />
import assert from "node:assert/strict";
import { test } from "node:test";
import type { Delivery } from "../../modules/zeno-link/src/ZenoLink.ts";
import { chatLabel, stringsFor, toolTitle } from "../i18n.ts";
import { deliveryStats } from "./deliveries.ts";
import { Reloader } from "./reloader.ts";
import { clock, largestUnit, mustLock, secondsLeft } from "./time.ts";

test("countdown and lengths of time", () => {
  assert.deepEqual(
    [secondsLeft(5_001, 0), secondsLeft(0, 5_000), clock(65), clock(9)],
    [6, 0, "1:05", "0:09"],
  );
  assert.deepEqual(
    [59_000, 60_000, 3_600_000, 90_000_000, -5].map((ms) => largestUnit(ms)),
    [
      { n: 59, unit: "second" },
      { n: 1, unit: "minute" },
      { n: 1, unit: "hour" },
      { n: 1, unit: "day" },
      { n: 0, unit: "second" },
    ],
  );
});

test("locks after a minute away or when the clock went back", () => {
  assert.deepEqual([mustLock(0, 59_999), mustLock(0, 60_000), mustLock(10, 5)], [false, true, true]);
});

test("delivery numbers count alerts only", () => {
  const d = (seq: number, delay: number, over: Partial<Delivery> = {}): Delivery => ({
    seq,
    type: "session_proposal",
    sentAt: 1000 * seq,
    receivedAt: 1000 * seq + delay,
    via: "live",
    ...over,
  });
  const s = deliveryStats(
    [d(1, 500), d(2, 61_000, { via: "catchup" }), d(3, -200), d(4, 900_000, { type: "resolved" })],
    2,
  );
  assert.deepEqual(
    [s.count, s.withinMinute, s.slowest, s.rows.map((r) => [r.receivedAt, r.delay, r.live])],
    [
      3,
      66,
      61_000,
      [
        [63_000, 61_000, false],
        [2_800, 0, true],
      ],
    ],
  );
  assert.deepEqual([deliveryStats([]).count, deliveryStats([]).withinMinute], [0, 0]);
});

test("reloads never overlap, are shared, and an outdated result is dropped", async () => {
  const waiting: ((v: number | null) => void)[] = [];
  const applied: (number | null)[] = [];
  const r = new Reloader<number>(
    () => new Promise((done) => waiting.push(done)),
    (v) => applied.push(v),
  );
  const tick = () => new Promise((done) => setImmediate(done));
  const first = r.reload();
  const second = r.reload();
  const third = r.reload();
  assert.equal(waiting.length, 1);
  r.invalidate();
  waiting[0]!(1);
  assert.equal(await first, false);
  await tick();
  assert.equal(waiting.length, 2);
  waiting[1]!(2);
  assert.deepEqual([await second, await third, applied], [true, true, [2]]);
  const failed = r.reload();
  waiting[2]!(null);
  assert.deepEqual([await failed, applied.at(-1)], [false, null]);
  const late = r.reload();
  r.close();
  waiting[3]!(4);
  assert.deepEqual([await late, await r.reload(), applied.length, waiting.length], [false, false, 2, 4]);
});

test("both languages, by the system language", () => {
  const zh = stringsFor("zh-Hans-CN");
  const en = stringsFor("en-GB");
  assert.equal(stringsFor("fr"), en);
  assert.deepEqual(
    [toolTitle("Bash", zh), toolTitle("mcp__x", en), chatLabel("WebFetch", en), chatLabel("Task", zh)],
    ["运行命令", "Use a tool", "Allow this site for this chat", "本次对话都允许"],
  );
  assert.doesNotMatch(JSON.stringify(zh), /域/);
  assert.doesNotMatch(JSON.stringify(en), /[\u4e00-\u9fff]/);
});
