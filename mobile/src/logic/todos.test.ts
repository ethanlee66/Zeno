import assert from "node:assert/strict";
import { test } from "node:test";
import { siteOf } from "./inline.ts";
import { byDay, details, pieces, plain } from "./todoText.ts";
import { dayGrid, dueChoices, moment, onDay, snoozeChoices, whenOf } from "./todoTime.ts";
import {
  changed,
  defaultTodoTarget,
  dueState,
  groupsOf,
  handoffStamp,
  inWorkspace,
  liveCount,
  holds,
  isSnoozed,
  parseTodo,
  parseTodoData,
  sourceId,
  undoOf,
  type Todo,
  type TodoData,
} from "./todos.ts";

const at = (day: string, time = "12:00") => new Date(`${day}T${time}:00`).getTime();
/** A Thursday. */
const NOW = at("2026-12-24");
let line = 0;
const todo = (id: string, over: Record<string, unknown> = {}): Record<string, unknown> => ({
  id,
  line: ++line,
  section_key: "triage",
  text: id,
  ...over,
});
function data(items: Record<string, unknown>[], links: Record<string, unknown> = {}): TodoData {
  const d = parseTodoData({ todos: { work: items }, todo_workbenches: { work: links }, todo_versions: { work: "v1" } });
  assert.ok(d);
  return d;
}
const one = (over: Record<string, unknown>): Todo => {
  const t = parseTodo(todo("x", over), "work");
  assert.ok(t);
  return t;
};
const ids = (items: Todo[]) => items.map((t) => t.id).join(" ");

test("groups: handed back first, then what Zeno works on, then the rest", () => {
  const g = groupsOf(
    data(
      [
        todo("plain"),
        todo("old"),
        todo("new"),
        todo("failed"),
        todo("busy", { priority: "P0" }),
        todo("starting"),
        todo("stopped"),
        todo("later", { snooze: "2026-12-26T09:00" }),
        todo("sooner", { snooze: "2026-12-25T09:00" }),
        todo("awake", { snooze: "2026-12-24T09:00" }),
        todo("done", { done: true }),
        todo("done today", { done: true, details: ["闭环（2026-12-24）：好了"] }),
        todo("refused", { done: true, rejected: true }),
      ],
      {
        old: { proposal_id: "p1", session_status: "completed", finished_at: "2026-12-20T10:00:00Z" },
        new: { proposal_id: "p2", session_status: "Completed", finished_at: "2026-12-23T10:00:00Z" },
        failed: { proposal_id: "p3", proposal_status: "failed" },
        busy: { proposal_id: "p4", session_status: "running" },
        starting: { proposal_id: "p5", proposal_status: "executing" },
        stopped: { proposal_id: "p6", session_status: "cancelled", finished_at: "2026-12-23T10:00:00Z" },
        plain: { open_draft_count: 1 },
      },
    ),
    NOW,
  );
  assert.deepEqual(
    [g.handoff, g.running, g.open, g.snoozed, g.done].map(ids),
    ["new old failed", "busy starting", "plain stopped awake", "sooner later", "done today done refused"],
  );
});

test("the lists of one workspace", () => {
  const data = parseTodoData({ todos: { work: [todo("a"), todo("b", { done: true })], home: [todo("c")] } });
  assert.ok(data);
  const of = (domain: string | null) => groupsOf(inWorkspace(data, domain), NOW);
  assert.deepEqual([ids(of("work").open), ids(of("work").done), liveCount(of("work"))], ["a", "b", 1]);
  assert.deepEqual([liveCount(of("home")), liveCount(of("gone")), liveCount(of(null))], [1, 0, 2]);
});

test("open to-dos by urgency, priority, section and line", () => {
  const g = groupsOf(
    data([
      todo("none"),
      todo("later-section", { section_key: "later" }),
      todo("active", { section_key: "active" }),
      todo("p2", { priority: "P2" }),
      todo("today", { due: "2026-12-24T00:00:00+08:00" }),
      todo("p1", { priority: "P1" }),
      todo("p1 today", { priority: "P1", due: "2026-12-24" }),
      todo("p0", { priority: "P0" }),
      todo("late", { due: "2026-12-23" }),
      todo("late p1", { due: "2026-12-23", priority: "P1" }),
      todo("tomorrow", { due: "2026-12-25" }),
    ]),
    NOW,
  );
  assert.equal(ids(g.open), "late p1 late p0 p1 today p1 today p2 active none tomorrow later-section");
});

test("due: a day lasts until midnight, a time until it is there", () => {
  const day = one({ due: "2026-12-24" });
  const time = one({ due: "2026-12-24T18:00", due_has_time: true });
  assert.deepEqual(
    [
      dueState(day, at("2026-12-24", "23:59")),
      dueState(day, at("2026-12-25", "00:00")),
      dueState(day, at("2026-12-23", "23:59")),
      dueState(day, at("2026-12-20")),
      dueState(time, at("2026-12-24", "17:59")),
      dueState(time, at("2026-12-24", "18:00")),
      dueState(one({ due: "soonish" }), NOW),
      dueState(one({ due: "soonish", overdue: true }), NOW),
      dueState(one({}), NOW),
    ],
    ["today", "overdue", "later", "later", "today", "overdue", null, "overdue", null],
  );
  assert.deepEqual(
    [one({ snoozed: true }), one({ snooze: "2026-12-24T11:59", snoozed: true }), one({ snooze: "2026-12-24T12:01" })].map(
      (t) => isSnoozed(t, NOW),
    ),
    [true, false, true],
  );
});

test("presets across midnight, weekends and the year's end", () => {
  const values = (choices: { id: string; value: string }[]) => choices.map((c) => `${c.id} ${c.value}`);
  assert.deepEqual(values(dueChoices(at("2026-12-24", "23:59"))), [
    "today 2026-12-24",
    "tomorrow 2026-12-25",
    "inTwoDays 2026-12-26",
    "nextMonday 2026-12-28",
  ]);
  assert.deepEqual(values(snoozeChoices(at("2026-12-25", "17:59"))), [
    "tonight 2026-12-25T18:00",
    "tomorrow 2026-12-26T09:00",
    "inTwoDays 2026-12-27T09:00",
    "nextMonday 2026-12-28T09:00",
  ]);
  // Saturday: in two days is Monday. Sunday: tomorrow is.
  assert.deepEqual(values(snoozeChoices(at("2026-12-26", "18:00"))), [
    "tomorrow 2026-12-27T09:00",
    "inTwoDays 2026-12-28T09:00",
  ]);
  assert.deepEqual(values(snoozeChoices(at("2026-12-27", "20:00"))), [
    "tomorrow 2026-12-28T09:00",
    "inTwoDays 2026-12-29T09:00",
  ]);
  assert.deepEqual(values(dueChoices(at("2026-12-28", "00:00"))).at(-1), "nextMonday 2027-01-04");
  assert.deepEqual(
    dayGrid(at("2026-12-27"), 2).map((w) => `${w[0]} ${w[6]}`),
    ["2026-12-21 2026-12-27", "2026-12-28 2027-01-03"],
  );
});

test("another day keeps the time unless it is over", () => {
  assert.deepEqual(
    [
      onDay("2026-12-26", "2026-12-24T18:00:00+08:00", true, NOW),
      onDay("2026-12-24", "2026-12-26T09:00", true, NOW),
      onDay("2026-12-26", "2026-12-24", false, NOW),
      onDay("2026-12-26", null, false, NOW),
    ],
    ["2026-12-26T18:00", "2026-12-24", "2026-12-26", "2026-12-26"],
  );
});

test("days in words", () => {
  const days = (v: string, time = false) => whenOf(v, time, at("2026-12-31", "23:59"));
  assert.deepEqual([days("2027-01-01")?.days, days("2027-01-01")?.year, days("2026-12-30")?.days], [1, 2027, -1]);
  assert.deepEqual([days("2026-12-31T09:05:00+08:00", true)?.time, days("2026-12-31T09:05:00+08:00")?.time], ["09:05", ""]);
  assert.deepEqual([days("2026-02-30"), days(""), moment("2026-13-01T10:00"), moment("nonsense")], [null, null, null, null]);
});

test("odd answers: nothing crashes and no list is not an empty list", () => {
  for (const body of [{}, { todos: null }, { todos: [] }, { todos: "x" }]) assert.equal(parseTodoData(body), null);
  const d = parseTodoData({
    todos: { work: [null, 3, { text: "no id" }, { id: "a", done: "yes", details: "x", tags: [1, "t"], line: "4" }], home: "x" },
    todo_workbenches: { work: { a: null, b: { proposal_id: 4 }, c: { open_draft_count: 2 } }, home: [] },
    merge_hints: {
      work: {
        a: {
          target: "main",
          all_merged: true,
          merged_count: 1,
          total_count: 1,
          commits: [{ repo: "zeno", sha: "abc1234", subject: "fix", merged: true, target: "main" }],
        },
      },
    },
    todo_versions: { work: 5 },
  });
  assert.deepEqual([d?.todos.work?.length, d?.todos.home, d?.links["work:c"]?.openDraftCount, d?.mergeHints?.["work:a"]?.allMerged, d?.versions], [1, [], 2, true, { work: "" }]);
  const t = d?.todos.work?.[0];
  assert.deepEqual([t?.done, t?.details, t?.tags, t?.line, t?.priority], [false, [], ["t"], 0, ""]);
  assert.deepEqual(one({ details: [], children: ["x"] }).details, ["x"]);
  assert.equal(sourceId(one({ source_ids: ["id:abc", "om_1"] })), "om_1");
  const slack = "slack:T01ABC-C02DEF-1766712345-123456";
  assert.equal(sourceId(one({ source_ids: ["id:abc", slack] })), slack);
});

test("a change, its undo and whether it is there", () => {
  const t = one({ due: "2026-12-23T18:00:00+08:00", due_has_time: true, overdue: true });
  const done = changed(t, { done: true });
  assert.deepEqual([done.done, undoOf(t, { done: true })], [true, { done: false }]);
  const moved = changed(t, { due: "2026-12-26" });
  assert.deepEqual([moved.dueHasTime, dueState(moved, NOW)], [false, "later"]);
  assert.deepEqual(undoOf(t, { due: "2026-12-26" }), { due: "2026-12-23T18:00" });
  const refused = one({ done: true, rejected: true });
  assert.deepEqual(undoOf(refused, { done: false, rejected: false }), { done: true, rejected: true });
  assert.deepEqual(
    [
      holds(one({ due: "2026-12-26T00:00:00+08:00" }), { due: "2026-12-26" }),
      holds(one({ snooze: "2026-12-26T09:00:00+08:00" }), { snooze: "2026-12-26T09:00" }),
      holds(one({}), { snooze: null }),
      holds(t, { done: true }),
    ],
    [true, true, true, false],
  );
});

test("plain text without marks, links and ids", () => {
  assert.deepEqual(
    [
      "**回复**：[合同](https://a.example/x) `due:2026-12-24`",
      "看 [表格](</Users/me/a b.xlsx>)（`om_abc123`）",
      "~~旧~~ *新* `code` https://a.example/very/long",
      "**",
      "https://a.example/only",
      "回复 Alice（`slack:T01ABC-C02DEF-1766712345-123456`）",
    ].map(plain),
    ["回复：合同", "看 表格", "旧 新 code", "**", "https://a.example/only", "回复 Alice"],
  );
});

test("pieces: only plain https addresses can be opened", () => {
  assert.deepEqual(pieces("见 **[单子](https://a.example/1)**，`npm t`。https://b.example/2。"), [
    { text: "见 " },
    { text: "单子", url: "https://a.example/1", bold: true },
    { text: "，" },
    { text: "npm t", code: true },
    { text: "。" },
    { text: "https://b.example/2", url: "https://b.example/2" },
    { text: "。" },
  ]);
  assert.deepEqual(pieces("[内网](http://10.0.0.1/x)"), [{ text: "内网 http://10.0.0.1/x" }]);
  assert.deepEqual(
    ["https://a.example/x?y=1", "https://bank.example@evil.example/", "https://evil.example\\@bank.example", "http://a", "intent://x", "https://"].map(siteOf),
    ["a.example", null, null, null, null, null],
  );
});

test("details as readable parts", () => {
  const d = details(
    [
      "- 背景：12-20 09:30 客户来问；**12-21 10:00 已经回复**；最新进展：等对方（周五；下午）确认",
      "  - 来源：飞书 · 张三 · `om_abc`",
      "- 建议：先问一下",
      "- PR：https://a.example/pr/1",
      "- PR：https://a.example/pr/1",
      "- 内网：http://10.0.0.1/x",
      "- 工作台进展（12-24 10:00）：完成",
      "- due:2026-12-24",
      "",
    ],
    true,
  );
  assert.deepEqual(d.entries, [
    { time: "12-20 09:30", text: "客户来问", strong: false },
    { time: "12-21 10:00", text: "已经回复", strong: true },
    { time: "", text: "等对方（周五；下午）确认", strong: true },
    { time: "", text: "内网：http://10.0.0.1/x", strong: false },
  ]);
  assert.deepEqual(d.sources, ["飞书 · 张三"]);
  assert.deepEqual(d.links, [{ label: "PR", url: "https://a.example/pr/1" }]);
  assert.deepEqual(details(["工作台进展（12-24 10:00）：完成"], false).updates, [
    { day: "12-24", time: "10:00", text: "工作台进展：完成" },
  ]);
  assert.equal(details(["对方已确认", "对方已确认，周五交"], false).entries[0]?.text, "对方已确认，周五交");
});

test("dated updates are told apart from the background, the newest first and each day once", () => {
  const d = details(
    [
      "- 背景：客户来问",
      "- 更新（2026-12-24）：已回复；等确认",
      "- 更新（2026-12-25）：10:41在群内确认",
      "- 更新 (2026-12-25): 4s 的接口要缓存",
      "- 闭环（2026-12-26）：已解决（`om_abc`）",
      "- 更新：没有日期",
    ],
    true,
  );
  assert.deepEqual(d.entries.map((e) => e.text), ["客户来问", "更新：没有日期"]);
  assert.deepEqual(byDay(d.updates), [
    { day: "2026-12-26", updates: [{ day: "2026-12-26", time: "", text: "闭环：已解决" }] },
    {
      day: "2026-12-25",
      updates: [
        { day: "2026-12-25", time: "", text: "4s 的接口要缓存" },
        { day: "2026-12-25", time: "10:41", text: "在群内确认" },
      ],
    },
    { day: "2026-12-24", updates: [{ day: "2026-12-24", time: "", text: "已回复；等确认" }] },
  ]);
});

test("a failure without an end time is told apart from the state before it", () => {
  const link = { taskId: "p1", status: "executed", session: "completed", finishedAt: 100 };
  assert.equal(handoffStamp(link), "p1:100");
  assert.equal(handoffStamp({ ...link, session: "failed", finishedAt: 0 }), "p1:failed");
  assert.equal(handoffStamp({ ...link, status: "failed", session: "", finishedAt: 0 }), "p1:failed");
});

test("default todo target respects segment, group priority and workspace filter", () => {
  const d = parseTodoData({
    todos: {
      work: [
        todo("open_item"),
        todo("handoff_item"),
        todo("snoozed_item", { snooze: "2026-12-26T09:00" }),
        todo("done_item", { done: true }),
      ],
      home: [todo("home_open")],
    },
    todo_workbenches: {
      work: {
        handoff_item: { proposal_id: "p1", session_status: "completed", finished_at: "2026-12-24T10:00:00Z" },
      },
    },
  });
  assert.ok(d);
  assert.deepEqual(defaultTodoTarget(d, "open", null, NOW), { kind: "todo", id: "handoff_item", domain: "work" });
  assert.deepEqual(defaultTodoTarget(d, "open", "home", NOW), { kind: "todo", id: "home_open", domain: "home" });
  assert.deepEqual(defaultTodoTarget(d, "snoozed", null, NOW), { kind: "todo", id: "snoozed_item", domain: "work" });
  assert.deepEqual(defaultTodoTarget(d, "done", null, NOW), { kind: "todo", id: "done_item", domain: "work" });
  assert.equal(defaultTodoTarget(d, "done", "home", NOW), null);
});
