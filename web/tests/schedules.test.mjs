import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

// The dictionary follows the language of the page; node has none, so the store is told before the modules load it.
globalThis.window = { localStorage: { getItem: () => "zh-CN", setItem: () => {} } };
const text = await load("src/components/schedules/scheduleText.ts");
const form = await load("src/components/schedules/scheduleForm.ts");

const NOW = "2027-01-03T10:30"; // a Sunday
const task = (over = {}) => ({
  id: "st_1", title: "T", prompt: "P", domain: "all", engine: null, enabled: true, session_id: "s_1", has_topic: false, next_at: null, running: false,
  last_run: null, created_at: "", updated_at: "", repeat: { kind: "weekly", days: [1, 2, 3, 4, 5, 6, 7], time: "09:00" }, ...over,
});

test("a repeat in words", () => {
  const words = (repeat) => text.repeatText(repeat, NOW);
  assert.equal(words({ kind: "weekly", days: [7, 1, 2, 3, 4, 5, 6], time: "09:00" }), "每天 09:00");
  assert.equal(words({ kind: "weekly", days: [5, 4, 3, 2, 1], time: "09:07" }), "工作日 09:07");
  assert.equal(words({ kind: "weekly", days: [3, 1], time: "09:00" }), "每周一、三 09:00");
  assert.equal(words({ kind: "monthly", day: 1, time: "09:00" }), "每月 1 日 09:00");
  assert.equal(words({ kind: "interval", minutes: 120 }), "每 2 小时");
  assert.equal(words({ kind: "interval", minutes: 60 }), "每小时");
  assert.equal(words({ kind: "interval", minutes: 90 }), "每 90 分钟");
  assert.equal(words({ kind: "once", at: "2027-01-03T09:00" }), "1月3日 09:00");
  assert.equal(words({ kind: "once", at: "2028-01-03T09:00" }), "2028年1月3日 09:00");
});

test("the next run reads the wall clock of the string, not the browser's zone", () => {
  const when = (at, now = NOW) => text.whenText(text.wallClock(at), now);
  assert.equal(when("2027-01-03T18:00:00+08:00"), "今天 18:00");
  assert.equal(when("2027-01-03T18:00:00-11:00"), "今天 18:00");
  assert.equal(when("2027-01-04T00:05:00+08:00"), "明天 00:05");
  assert.equal(when("2027-01-02T23:59:00+08:00"), "昨天 23:59");
  assert.equal(when("2027-01-05T09:00:00+08:00"), "1月5日 09:00");
  assert.equal(when("2027-01-01T09:00:00+08:00", "2026-12-31T23:00"), "明天 09:00");
  assert.equal(when("2027-03-01T09:00:00+08:00", "2027-02-28T10:00"), "明天 09:00");
});

test("now in the home time zone", () => {
  const at = new Date("2027-01-02T20:00:00Z");
  assert.equal(text.wallAt("+08:00", at), "2027-01-03T04:00");
  assert.equal(text.wallAt("-05:30", at), "2027-01-02T14:30");
});

test("how the last run went", () => {
  const run = (over) => text.runText({ started_at: "2027-01-03T09:00:00+08:00", finished_at: null, error: null, ...over }, NOW, "+08:00");
  assert.equal(run({ state: "done", finished_at: "2027-01-03T09:02:10+08:00" }), "今天 09:02 完成");
  assert.equal(run({ state: "done", finished_at: "2027-01-02T20:02:10-05:00" }), "今天 09:02 完成");
  assert.equal(run({ state: "failed" }), "今天 09:00 失败");
  assert.equal(run({ state: "running" }), null);
});

test("a task survives the editor unchanged", () => {
  for (const repeat of [
    { kind: "once", at: "2027-02-01T09:07" }, { kind: "weekly", days: [1, 2, 3, 4, 5, 6, 7], time: "09:07" }, { kind: "weekly", days: [1, 3], time: "09:00" },
    { kind: "monthly", day: 31, time: "09:00" }, { kind: "interval", minutes: 45 }, { kind: "interval", minutes: 120 },
  ]) {
    const t = task({ repeat, domain: "work" });
    assert.deepEqual(form.payloadOf(form.formOf(t, NOW), NOW, t), { id: "st_1", title: "T", prompt: "P", domain: "work", repeat, engine: null });
  }
  assert.equal(form.formOf(task(), NOW).kind, "daily");
});

test("a new task starts as every day 09:00; the other kinds have sensible values ready", () => {
  const f = form.newForm(NOW);
  assert.deepEqual(form.repeatOf(f), { kind: "weekly", days: [1, 2, 3, 4, 5, 6, 7], time: "09:00" });
  assert.deepEqual(form.repeatOf({ ...f, kind: "weekly" }), { kind: "weekly", days: [7], time: "09:00" });
  assert.deepEqual(form.repeatOf({ ...f, kind: "once" }), { kind: "once", at: "2027-01-04T09:00" });
});

test("times that cannot be saved", () => {
  const f = form.newForm(NOW), issue = (over, t = null) => form.issueOf({ ...f, ...over }, NOW, t);
  assert.equal(issue({}), null);
  assert.equal(issue({ kind: "weekly", days: [] }), "days");
  assert.equal(issue({ kind: "interval", every: "4", unit: "minutes" }), "interval");
  assert.equal(issue({ kind: "interval", every: "", unit: "hours" }), "interval");
  assert.equal(issue({ kind: "interval", every: "169", unit: "hours" }), "interval");
  assert.equal(issue({ kind: "interval", every: "168", unit: "hours" }), null);
  assert.equal(issue({ kind: "once", date: "2027-01-03", time: "10:30" }), "past");
  assert.equal(issue({ kind: "once", date: "2027-01-03", time: "10:35" }), null);
});

test("a one-off task that is over keeps its time while its text changes, and a new time switches it on again", () => {
  const over = task({ enabled: false, repeat: { kind: "once", at: "2027-01-01T09:00" } }), f = form.formOf(over, NOW);
  assert.equal(form.issueOf(f, NOW, over), null);
  assert.equal(form.payloadOf(f, NOW, over).enabled, undefined);
  assert.equal(form.issueOf({ ...f, time: "09:05" }, NOW, over), "past");
  assert.equal(form.payloadOf({ ...f, date: "2027-01-09" }, NOW, over).enabled, true);
  assert.equal(form.payloadOf({ ...f, kind: "daily" }, NOW, over).enabled, true);
  // The server may have run it, and switched it off, since the list was read.
  assert.equal(form.payloadOf({ ...f, date: "2027-01-09" }, NOW, { ...over, enabled: true }).enabled, true);
  const off = task({ enabled: false });
  assert.equal(form.payloadOf({ ...form.formOf(off, NOW), time: "10:00" }, NOW, off).enabled, undefined);
});
