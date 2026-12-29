/// <reference types="node" />
import assert from "node:assert/strict";
import { test } from "node:test";
import { stringsFor, toolTitle } from "../i18n.ts";
import { parseCard, type Json } from "./model.ts";
import {
  EVENTS,
  approvalOf,
  isApproval,
  keepSame,
  linesOf,
  mergeEvents,
  newerCard,
  ownerText,
  parsePlan,
  parseReading,
  planPath,
  planVerdict,
  withLead,
  withoutNext,
  withoutPlan,
  type Reading,
} from "./session.ts";
import { waitingLink } from "./trace.ts";

const PROMPT = "## 任务\nFix the auth timeout.";
let seq = 0;
const ev = (turn: number, kind: string, over: Json = {}): Json => ({
  seq: ++seq,
  turn,
  ts: "2026-12-24T10:00:00+08:00",
  kind,
  ...over,
});
const user = (turn: number, text: string, over: Json = {}): Json => ({ role: "user", turn, text, via: "owner", ...over });
const zeno = (turn: number, text: string): Json => ({ role: "assistant", turn, text });
const read = (state: string, events: Json[], messages: Json[] = [], over: Json = {}, snap: Json = {}): Reading => {
  const reading = parseReading({
    status: 200,
    body: { ok: true, session_id: "rs-1", supports_events: true, events, snapshot: { state, messages, ...snap }, ...over },
  });
  assert.ok(reading);
  return reading;
};
const lines = (r: Reading, prompt = PROMPT) => linesOf(r, r.events, prompt);
const shape = (r: Reading, prompt = PROMPT) =>
  lines(r, prompt).map(({ message: m }) => [m.key, m.role, m.text, m.role === "assistant" ? m.state : ""]);

/** As `events.rs` writes a Claude turn: the end of a tool names only its id. */
const claudeTurn = (turn: number, id: string): Json[] => [
  ev(turn, "turn_start", { text: "Fix it" }),
  ev(turn, "thinking", { text: "hm" }),
  ev(turn, "text", { text: "I look" }),
  ev(turn, "text", { text: "at it." }),
  ev(turn, "tool_start", { step_id: id, name: "Bash" }),
  ev(turn, "tool_start", { step_id: id, name: "Bash", arguments: { command: "cargo test\nls" } }),
  ev(turn, "tool_done", { step_id: id, ok: true, summary: "ok" }),
];

test("messages sent while a turn ran stand between its question and its reply", () => {
  const r = read("completed", [ev(1, "turn_start", { text: "Fix it" }), ev(1, "steer", { text: "by month" })], [
    user(1, "Fix it"), zeno(1, "Fixed."), user(1, "by month", { steer: true }), zeno(1, "By month now."),
  ]);
  assert.deepEqual(shape(r), [
    ["t1:u", "user", "Fix it", ""], ["t1:s0", "user", "by month", ""], ["t1:a", "assistant", "Fixed.\n\nBy month now.", "done"],
  ]);
});

test("a running turn shows its text and steps as they come", () => {
  const r = read("running", [...claudeTurn(1, "toolu_1"), ev(1, "tool_start", { step_id: "t2", name: "Read", arguments: { file_path: "/Users/me/code/a-long-project/src/main.rs" } })]);
  assert.deepEqual(shape(r), [
    ["t1:u", "user", "Fix it", ""],
    ["t1:a", "assistant", "I look\nat it.", "running"],
  ]);
  assert.deepEqual(
    lines(r)[1]?.message.steps.map((s) => [s.tool, s.detail, s.state]),
    [
      ["thinking", "hm", "ok"],
      ["Bash", "cargo test", "ok"],
      ["Read", "…/src/main.rs", "running"],
    ],
  );
});

test("the stored answer takes the place of the text heard so far", () => {
  const r = read("completed", [...claudeTurn(1, "a"), ev(1, "turn_end", { ok: true })], [user(1, "Fix it"), zeno(1, "Done.\n\n## Result")]);
  assert.deepEqual(shape(r)[1], ["t1:a", "assistant", "Done.\n\n## Result", "done"]);
});

test("the same step ids in two turns stay apart", () => {
  const r = read("running", [
    ev(1, "tool_done", { step_id: "item_0", name: "run_command", arguments: { command: "one" }, ok: false }),
    ev(1, "turn_end", { ok: true }),
    ev(2, "turn_start", { text: "again" }),
    ev(2, "tool_start", { step_id: "item_0", name: "run_command", arguments: { command: "two" } }),
  ]);
  const steps = lines(r).flatMap((l) => l.message.steps.map((s) => [l.message.key, s.detail, s.state]));
  assert.deepEqual(steps, [
    ["t1:a", "one", "failed"],
    ["t2:a", "two", "running"],
  ]);
});

test("events cut off at the start still make a turn", () => {
  const r = read(
    "completed",
    [ev(3, "tool_done", { step_id: "x", ok: true }), ev(3, "text", { text: "End." }), ev(3, "turn_end", { ok: true })],
    [user(1, "First words"), zeno(1, "One"), user(2, "Two?"), zeno(2, "Two"), user(3, "Three?"), zeno(3, "End.")],
  );
  assert.deepEqual(
    shape(r).map((l) => l[2]),
    ["First words", "One", "Two?", "Two", "Three?", "End."],
  );
  assert.deepEqual(lines(r).at(-1)?.message.steps.map((s) => s.state), ["ok"]);
  assert.equal(lines(r)[1]?.answer, "Two?");
});

test("reading parses next-input prediction on the last assistant message and step plan/output", () => {
  const r = read(
    "completed",
    [
      ev(1, "tool_start", { step_id: "p1", name: "update_steps", arguments: { steps: [{ title: "Check", status: "done" }] } }),
      ev(1, "tool_done", { step_id: "p1", ok: true, summary: "updated", duration_ms: 2100 }),
    ],
    [
      user(1, "Check status"),
      { role: "assistant", turn: 1, text: "Ready to push.", next: { text: "Push to main", kind: "release" } },
    ],
  );
  assert.deepEqual(r.next, { text: "Push to main", release: true });
  const step = lines(r).at(-1)?.message.steps[0];
  assert.deepEqual(step?.plan?.items, [{ title: "Check", status: "done" }]);
  assert.equal(step?.output, "updated");
  assert.equal(step?.durationMs, 2100);

  const followed = read("running", [], [
    { role: "assistant", turn: 1, text: "Done", next: { text: "Next", kind: "normal" } },
    user(2, "Continue"),
  ]);
  assert.equal(followed.next, null);
});

test("the task itself is no message, but what the owner typed is", () => {
  const compiled = `## Phase 1\n\n${PROMPT}\n\n## Hard rules\n1. …`;
  assert.deepEqual(shape(read("completed", [], [user(1, compiled), zeno(1, "Done")])), [["t1:a", "assistant", "Done", "done"]]);
  const wrapped = "主人针对本条待办（`domain=work`，`todo_id=t`）的当前指令：\n排查超时\n\n（注意：当前会话已挂载绑定到…）\n\n## 任务";
  assert.equal(shape(read("completed", [], [user(1, wrapped), zeno(1, "好")]), wrapped)[0]?.[2], "排查超时");
  const passedOn = [
    "针对本条待办（`domain=work`，`todo_id=t`）的当前指令。这段话由 Zeno 转达，不是主人原话；对外、合并、发布一律停下来问：\n排查超时\n\n（注意：当前会话已挂载绑定到…）\n\n",
    "Current instruction for this todo (`domain=work`, `todo_id=t`). Zeno passed it on; these are not the owner's own words. Stop and ask before anything external, a merge or a release:\n排查超时\n\n(Note: `zeno-mcp` is bound to `work`.)\n\n",
  ];
  for (const raw of passedOn) assert.equal(ownerText(raw, false), "排查超时");
  assert.equal(ownerText("看图\n[附件：a.png]", true), "看图");
  assert.equal(ownerText("看图\n[附件：a.png]", false), "看图\n[附件：a.png]");
});

test("what the computer wrote is not the owner's message", () => {
  const revise = "## 方案需修改 [ref:n1]\n主人对上一条方案的修改意见：\n改成两步\n\n请据此更新设计方案。仍然只输出方案。";
  const approved = "## Design approved [ref:n2]\nThe owner approved the previous design.\n";
  const r = read("running", [], [zeno(1, "Plan"), user(2, revise, { via: "zeno" }), zeno(2, "Plan 2"), user(3, approved, { via: undefined })]);
  assert.deepEqual(
    lines(r)
      .filter((l) => l.message.role === "event")
      .map((l) => l.message.text),
    ["方案需修改\n改成两步", "Design approved"],
  );
});

test("how a turn ended", () => {
  const stopped = read("cancelled", [ev(1, "tool_start", { step_id: "a", name: "Bash" }), ev(1, "turn_end", { ok: true })], [user(1, "Go"), zeno(1, "Half\n\n（已停止）")]);
  assert.deepEqual(shape(stopped)[1], ["t1:a", "assistant", "Half", "stopped"]);
  assert.equal(lines(stopped)[1]?.message.steps[0]?.state, "stopped");

  const failed = read("failed", [ev(1, "error", { text: "limit" }), ev(1, "turn_end", { ok: false, text: "limit reached" })], [user(1, "Go")], {}, { error: "limit reached" });
  const last = lines(failed).at(-1);
  assert.deepEqual([last?.message.state, last?.message.error, last?.question], ["failed", "limit reached", "Go"]);

  const later = read("completed", [ev(1, "turn_end", { ok: false, text: "broke" })], [user(1, "Go"), user(2, "Again"), zeno(2, "Done")]);
  assert.deepEqual(lines(later).map((l) => l.message.error), ["", "broke", "", ""]);

  const over = read("completed", [ev(1, "error", { text: "retrying" }), ev(1, "turn_end", { ok: true })], [user(1, "Go"), zeno(1, "Done")]);
  assert.deepEqual(lines(over).at(-1)?.message.steps.map((s) => [s.detail, s.state]), [["retrying", "failed"]]);
});

test("a cut start of a message is never offered for sending again", () => {
  const r = read("failed", [ev(1, "turn_start", { text: "only the first 400 characters" })]);
  assert.equal(lines(r).at(-1)?.question, null);
});

test("other runners: messages without turns or events", () => {
  const r = read("running", [], [{ role: "user", text: "q1" }, { role: "assistant", text: "a1" }, { role: "user", text: "q2" }], { supports_events: false, turn_count: 2 });
  assert.deepEqual(shape(r), [
    ["t1:u", "user", "q1", ""],
    ["t1:a", "assistant", "a1", "done"],
    ["t2:u", "user", "q2", ""],
    ["t2:a", "assistant", "", "running"],
  ]);
});

test("a session that waits for the owner says so in its live line, with a link that can be opened", () => {
  const messages = [{ role: "user", text: "q" }, { role: "assistant", text: "a" }];
  const steps = (state: string, link: string, waiting = true) =>
    lines(read(state, [], messages, {}, { waiting_for_owner: waiting, link })).at(-1)?.message.steps.map((s) => [toolTitle(s.tool, stringsFor("zh")), s.detail, s.state, waitingLink(s)]);
  assert.deepEqual(steps("running", "https://app.example.com/t/1"), [["等你处理", "", "running", "https://app.example.com/t/1"]]);
  assert.deepEqual(steps("running", ""), [["等你处理", "", "running", null]]);
  assert.deepEqual(steps("running", "javascript:alert(1)"), [["等你处理", "", "running", null]]);
  assert.deepEqual(steps("running", "https://app.example.com/t/1", false), []);
  assert.deepEqual(steps("completed", ""), []);
  assert.equal(read("completed", [], messages, {}, { waiting_for_owner: true }).waiting, false);
});

test("without a stored answer the summary stands in, only once it is over", () => {
  assert.equal(shape(read("completed", [], [], { summary: "All done" }))[0]?.[2], "All done");
  assert.equal(shape(read("running", [], [], { summary: "All done" }))[0]?.[2], "");
});

test("odd answers never throw", () => {
  for (const reply of [null, { status: 502, body: {} }]) assert.equal(parseReading(reply), null);
  const r = read("what", [null, 3, { seq: "x" }, { seq: 1, kind: 7 }] as unknown as Json[], [null, { role: 1 }] as unknown as Json[]);
  assert.equal(r.phase, "unreadable");
  assert.deepEqual(lines(r), []);
});

test("new events are added once, and a hole starts over", () => {
  const { events } = read("running", claudeTurn(1, "a"));
  const more = read("running", [ev(1, "text", { text: "new" })]).events;
  assert.equal(mergeEvents(events, []), events);
  const all = mergeEvents(events, more);
  assert.equal(all.length, events.length + 1);
  assert.equal(mergeEvents(all, more), all);
  seq += 50;
  const late = read("running", Array.from({ length: EVENTS }, () => ev(2, "text", { text: "x" }))).events;
  assert.equal(mergeEvents(all, late).length, EVENTS);
});

test("turns that were removed later are gone, reading goes on behind that", () => {
  const known = read("completed", [ev(1, "text", { text: "One" }), ev(2, "text", { text: "Two" }), ev(3, "text", { text: "Three" })]).events;
  const cut = ev(2, "rewind", { from_turn: 2 });
  const next = read("running", [cut, ev(2, "text", { text: "Again" })], [user(1, "a"), user(2, "b, changed")], { turn_count: 2 });
  const events = mergeEvents(known, next.events);
  assert.deepEqual(events.map((e) => [e.turn, e.kind, e.text]), [[1, "text", "One"], [2, "rewind", ""], [2, "text", "Again"]]);
  assert.deepEqual(linesOf(next, events, PROMPT).map((l) => l.message.text), ["a", "One", "b, changed", "Again"]);
  const start = mergeEvents([], read("running", [ev(1, "text", { text: "Old" }), cut, ev(2, "rewind", { from_turn: 1 })]).events);
  assert.deepEqual(start.filter((e) => e.kind !== "rewind"), []);
});

test("rows that did not change stay the same objects", () => {
  const start = [...claudeTurn(1, "a"), ev(1, "turn_end", { ok: true }), ev(2, "turn_start", { text: "more" })];
  const first = lines(read("running", start));
  assert.equal(keepSame(first, lines(read("running", start))), first);
  const next = keepSame(first, lines(read("running", [...start, ev(2, "text", { text: "Hi" })])));
  assert.deepEqual(next.map((l, i) => l === first[i]), [true, true, true, false]);
});

test("the guess at the next message is never shown", () => {
  const block = '```zeno-next\n{"text":"ok"}\n```';
  assert.equal(withoutNext(`Done.\n\n${block}`), "Done.");
  assert.equal(withoutNext("Done.\n```zeno-ne"), "Done.");
  assert.equal(withoutNext("```js\na\n```"), "```js\na\n```");
});

test("the plan leaves the last answer, its steps stay", () => {
  const r = read("completed", [ev(1, "tool_done", { step_id: "a", name: "Read", ok: true })], [user(1, "Go"), zeno(1, "The plan")]);
  assert.deepEqual(withoutPlan(lines(r)).map((l) => l.message.text), ["Go", ""]);
  assert.deepEqual(withoutPlan(lines(read("completed", [], [user(1, "Go"), zeno(1, "The plan")]))).length, 1);
});

test("deciding on a plan", () => {
  const of = (status: number, body: Json) => planVerdict({ status, body }).outcome;
  assert.equal(planVerdict(null).outcome, "unknown");
  assert.equal(of(200, { ok: true, proposal: { id: "p" } }), "started");
  assert.equal(of(409, { code: "not_allowed" }), "handled");
  assert.equal(of(409, { code: "not_ready" }), "busy");
  assert.equal(of(403, { code: "scope_required" }), "notAllowed");
  assert.deepEqual(planVerdict({ status: 502, body: { code: "send_failed", error: "no" } }).reason, "no");
  assert.equal(parsePlan({ status: 403, body: {} }), null);
  assert.equal(of(409, { code: "hash_mismatch" }), "changed");
  assert.equal(parsePlan({ status: 200, body: { plan: "Do it" } }), null);
  const plan = parsePlan({ status: 200, body: { plan: null, plan_hash: "h" } });
  assert.deepEqual(plan, { text: "", warning: "", hash: "h" });
});

test("an approval names the plan that was on screen", () => {
  const plan = parsePlan({ status: 200, body: { plan: "Do it", plan_hash: "h1", design_warning: "Files changed" } });
  assert.ok(plan);
  assert.equal(plan.warning, "Files changed");
  assert.deepEqual(approvalOf(plan), { expected_hash: "h1" });
  assert.deepEqual([planPath({ domain: "a b", id: "p" }), planPath({ domain: "w", id: "p" }, "/approve")], ["/api/proposals/a%20b/p/design", "/api/proposals/w/p/design/approve"]);
  // It was replaced meanwhile: nothing has started.
  const changed = planVerdict({ status: 409, body: { code: "hash_mismatch", proposal: { id: "p" } } });
  assert.deepEqual([changed.outcome, changed.card?.id], ["changed", "p"]);
});

test("agreeing in writing is told apart from a change to the plan", () => {
  for (const yes of ["批准", "同意。", "可以！", "OK", "approve", "批准，按方案做"]) assert.equal(isApproval(yes), true, yes);
  for (const no of ["", "批准前先加测试", "可以，但是分两步", "approve only step 1", "改成两步"]) assert.equal(isApproval(no), false, no);
});

test("what Zeno passed on is marked, also when it looks like a message of the computer", () => {
  const r = read("completed", [], [user(1, "## Check [ref:n1]\nLook", { via: "zeno_chat" }), zeno(1, "Done"), user(2, "Thanks"), zeno(2, "Fine")]);
  assert.deepEqual(
    lines(r).filter((l) => l.message.role !== "assistant").map((l) => [l.message.role, l.message.relayed === true]),
    [["user", true], ["user", false]],
  );
});

test("Zeno's instruction stands in for the task text of a topic", () => {
  const task = lines(read("completed", [], [user(1, `${PROMPT}\n\n## Rules`), zeno(1, "Done")]));
  assert.deepEqual(withLead(task, "Fix it").map((l) => [l.message.text, l.message.relayed === true]), [["Fix it", true], ["Done", false]]);
  assert.equal(withLead(task, null), task);
  const said = lines(read("completed", [], [user(1, "Hi"), zeno(1, "Done")]));
  assert.equal(withLead(said, "Fix it"), said);
});

test("the newer card wins, the list knows whether it runs", () => {
  const card = (updated_at: string, session_active: boolean) => {
    const c = parseCard({ id: "p", updated_at, session_active });
    assert.ok(c);
    return c;
  };
  const listed = card("2026-12-24T10:00:00+08:00", true);
  const read = card("2026-12-24T10:00:05+08:00", false);
  assert.deepEqual([newerCard(listed, read).updatedAt, newerCard(listed, read).running], [read.updatedAt, true]);
  assert.equal(newerCard(read, listed), read);
  assert.equal(newerCard(listed, null), listed);
});

test("a reply of a task keeps its pictures, and is drawn again when they arrive", () => {
  const events = claudeTurn(1, "toolu_p");
  const images = [{ src: "/Users/me/a.png", id: "1.png" }];
  const before = lines(read("completed", events, [zeno(1, "x")]));
  const after = lines(read("completed", events, [{ ...zeno(1, "x"), images }]));
  assert.deepEqual(before.at(-1)?.message.images, []);
  assert.deepEqual(after.at(-1)?.message.images, images);
  assert.equal(keepSame(before, after).at(-1), after.at(-1));
  assert.equal(keepSame(after, lines(read("completed", events, [{ ...zeno(1, "x"), images }]))), after);
});
