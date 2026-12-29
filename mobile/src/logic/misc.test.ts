/// <reference types="node" />
import assert from "node:assert/strict";
import { test } from "node:test";
import type { Delivery } from "../../modules/zeno-link/src/ZenoLink.ts";
import { cardState, chatLabel, childState, stringsFor, toolTitle } from "../i18n.ts";
import { parseCard } from "./model.ts";
import { deliveryStats } from "./deliveries.ts";
import { Reloader } from "./reloader.ts";
import { clock, largestUnit, mustLock, parseLockAfter, secondsLeft } from "./time.ts";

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

test("locks after the chosen time away, when the clock went back, and when it was never unlocked", () => {
  assert.deepEqual([mustLock("minute", 0, 59_999), mustLock("minute", 0, 60_000)], [false, true]);
  assert.deepEqual([mustLock("hour", 0, 3_599_999), mustLock("hour", 0, 3_600_000)], [false, true]);
  assert.deepEqual([mustLock("hour", 10, 5), mustLock("hour", null, 5), mustLock("never", null, 5)], [true, true, false]);
  assert.deepEqual([parseLockAfter("never"), parseLockAfter(null), parseLockAfter("x")], ["never", "hour", "hour"]);
});

test("delivery numbers count alerts only", () => {
  const d = (seq: number, delay: number, over: Partial<Delivery> = {}): Delivery => ({
    seq,
    type: "session_finished",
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

/** All texts of a language, those with something filled in included. */
const words = (v: unknown): string => {
  if (typeof v === "function") return String(v);
  return v && typeof v === "object" ? Object.values(v).map(words).join("\n") : String(v);
};

test("both languages, by the system language", () => {
  const zh = stringsFor("zh-Hans-CN");
  const en = stringsFor("en-GB");
  assert.equal(stringsFor("fr"), en);
  assert.deepEqual(
    [toolTitle("Bash", zh), toolTitle("mcp__x", en), chatLabel("WebFetch", en), chatLabel("Task", zh)],
    ["运行命令", "Use a tool", "Allow this site for this chat", "本次对话都允许"],
  );
  assert.doesNotMatch(words(zh), /域|任务会话|任务组/);
  assert.doesNotMatch(words(en), /task session|task group/i);
  assert.doesNotMatch(words(en), /[\u4e00-\u9fff]/);
});

test("the states of a child thread in words", () => {
  const zh = stringsFor("zh-CN");
  assert.deepEqual(
    ["waiting", "queued", "sending", "running", "needs_owner", "completed", "failed", "not_started", "stopped", "superseded"].map((s) => childState(s, false, zh)),
    ["排队中", "排队中", "处理中", "处理中", "等你定", "已完成", "失败", "失败", "已停止", "已转交给你"],
  );
  assert.equal(childState("completed", true, zh), "有结果");
});

test("cardState never labels failed or cancelled design cards as awaiting plan approval", () => {
  const zh = stringsFor("zh-CN");
  const en = stringsFor("en-US");
  const mk = (receipt: Record<string, unknown>) =>
    parseCard({ id: "p_1", domain: "work", status: "executed", receipt: { session_id: "s1", ...receipt } })!;
  assert.deepEqual(
    [
      cardState(mk({ design_phase: "design_ready", session_status: "failed" }), zh),
      cardState(mk({ design_phase: "design_ready", session_status: "error" }), zh),
      cardState(mk({ design_phase: "design_ready", session_status: "cancelled" }), zh),
      cardState(mk({ design_phase: "design", session_status: "failed" }), zh),
      cardState(mk({ design_phase: "design_ready", session_status: "completed" }), zh),
      cardState(mk({ design_phase: "design_ready" }), zh),
    ],
    ["执行失败", "执行失败", "已停止", "执行失败", "方案等你定", "方案等你定"],
  );
  assert.deepEqual(
    [
      cardState(mk({ design_phase: "design_ready", session_status: "failed" }), en),
      cardState(mk({ design_phase: "design_ready", session_status: "cancelled" }), en),
      cardState(mk({ design_phase: "design_ready", session_status: "completed" }), en),
    ],
    ["Failed", "Cancelled", "Plan needs you"],
  );
});
