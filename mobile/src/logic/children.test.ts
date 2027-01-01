/// <reference types="node" />
import assert from "node:assert/strict";
import { test } from "node:test";
import { foldChildren, isUnderway, parseChildPage, parseChildren, plansOf, retryOf, waitingOf, type Child } from "./children.ts";
import type { Json } from "./model.ts";
import { followTopics, nextAsk, parseHelpers, parseSpawnStatuses, routeOf, spawnRows, statesOf, type SpawnStatus } from "./spawns.ts";

const child = (id: string, state: string, over: Json = {}): Json => ({
  id,
  parent_chat: "main",
  kind: "session",
  title: ` ${id} `,
  domain: "work",
  todo_id: null,
  proposal_id: `p_${id}`,
  state,
  reason: null,
  unseen: false,
  created_at: "2026-12-25T10:00:00+08:00",
  updated_at: "2026-12-25T10:05:00+08:00",
  ...over,
});

test("child threads are read, odd ones left out", () => {
  const all = parseChildren([child("a", "running", { kind: "todo", todo_id: "t_1", proposal_id: null }), null, {}, { id: "bare" }]);
  assert.deepEqual(
    all.map((c) => [c.id, c.title, c.isTodo, c.todoId, c.taskId, c.state, c.unseen]),
    [
      ["a", "a", true, "t_1", null, "running", false],
      ["bare", "", false, null, null, "", false],
    ],
  );
  assert.deepEqual(parseChildren(undefined), []);
});

test("only what is over and was looked at is folded", () => {
  const all = parseChildren([
    child("live", "running"),
    child("queued", "queued"),
    child("plan", "needs_owner"),
    child("news", "completed", { unseen: true }),
    child("read", "completed"),
    child("broken", "failed"),
    child("halted", "stopped"),
    child("later", "new_state"),
  ]);
  const { shown, done } = foldChildren(all);
  assert.deepEqual(shown.map((c) => c.id), ["live", "queued", "plan", "news", "broken", "later"]);
  assert.deepEqual(done.map((c) => c.id), ["read", "halted"]);
  const kept = foldChildren(all, "read");
  assert.deepEqual(kept.shown.map((c) => c.id), ["live", "queued", "plan", "news", "read", "broken", "later"]);
  assert.deepEqual(kept.done.map((c) => c.id), ["halted"]);
});

test("a plan waits only where there is a session with it", () => {
  const all = parseChildren([child("a", "needs_owner"), child("b", "needs_owner", { proposal_id: null }), child("c", "running")]);
  assert.deepEqual(plansOf(all).map((c) => [c.id, c.taskId]), [["a", "p_a"]]);
});

test("the instruction that waits, and the one to give once more", () => {
  const page = (state: string, ...states: string[]) => {
    const dispatches = states.map((s, i) => ({ id: `d${i}`, message: ` Do ${i} `, state: s, reason: "full" }));
    const read = parseChildPage({ child: child("a", state), dispatches: [...dispatches, null, {}] });
    assert.ok(read);
    return read;
  };
  assert.equal(parseChildPage({ dispatches: [] }), null);
  assert.deepEqual(page("queued", "waiting").dispatches, [{ id: "d0", message: "Do 0", state: "waiting", reason: "full" }]);
  assert.equal(waitingOf(page("queued", "completed", "waiting"))?.id, "d1");
  assert.equal(waitingOf(page("running", "running")), null);
  assert.equal(retryOf(page("failed", "completed", "not_started"))?.id, "d1");
  assert.equal(retryOf(page("stopped", "stopped"))?.id, "d0");
  // The owner went on in the topic since.
  assert.equal(retryOf(page("running", "failed")), null);
  assert.equal(retryOf(page("completed", "completed")), null);
});

const helpers = parseHelpers([
  { dispatch_id: "d1", child_id: "c1", title: "One", domain: "work" },
  { proposal_id: "p2", child_id: "c9", title: "Two" },
  { title: "Nothing to open" },
]);

test("a row leads to its topic, an old record only to be read", () => {
  assert.deepEqual(helpers.map((h) => [h.id, h.childId, h.taskId]), [["d1", "c1", null], ["p2", null, "p2"]]);
  assert.deepEqual(helpers.map(routeOf), [
    { kind: "child", id: "c1" },
    { kind: "card", id: "p2", readOnly: true },
  ]);
  assert.equal(routeOf({ childId: null, taskId: null }), null);
});

test("rows keep the order of the reply; a second try takes the place of the first", () => {
  assert.deepEqual(spawnRows(helpers, null).map((s) => s.state), ["unknown", "unknown"]);
  const heard = parseSpawnStatuses([
    { dispatch_id: "d1", child_id: "c1", state: "failed" },
    { dispatch_id: "d5", child_id: "c5", title: "Five", state: "completed" },
    { dispatch_id: "d9", child_id: "c1", proposal_id: "p1", state: "running", latest_text: " Reading " },
  ]);
  assert.deepEqual(
    spawnRows(helpers, heard).map((s) => [s.id, s.title, s.state, s.latestText]),
    [
      ["d9", "One", "running", "Reading"],
      ["p2", "Two", "unknown", ""],
      ["d5", "Five", "completed", ""],
    ],
  );
});

test("rows are asked about only while one goes on by itself", () => {
  const at = (state: string) => parseSpawnStatuses([{ dispatch_id: "d", child_id: "c", state }]);
  for (const state of ["waiting", "queued", "sending", "running"]) assert.deepEqual([isUnderway(state), nextAsk(at(state), 0)], [true, 5000]);
  for (const state of ["needs_owner", "completed", "failed", "not_started", "stopped", "superseded"]) assert.equal(nextAsk(at(state), 0), null);
  assert.deepEqual([nextAsk(null, 1), nextAsk(null, 9)], [10_000, 60_000]);
});

const hasMovedOn = (heard: SpawnStatus[] | null, before: Child[], topics: Child[]) => followTopics(heard, statesOf(before), topics).moved;

test("settled rows are asked about again once their topic went on", () => {
  const rows = (...states: string[]) => parseSpawnStatuses(states.map((state, i) => ({ dispatch_id: `d${i}`, child_id: "c", state })));
  const at = (state: string) => parseChildren([child("c", state), child("other", "running")]);
  for (const [row, before, now] of [
    ["needs_owner", "needs_owner", "running"],
    ["needs_owner", "needs_owner", "completed"],
    ["failed", "failed", "running"],
    ["not_started", "failed", "queued"],
    ["completed", "completed", "needs_owner"],
  ] as const) {
    // By its own state such a row would never be read again.
    assert.equal(nextAsk(rows(row), 0), null);
    assert.equal(hasMovedOn(rows(row), at(before), at(now)), true, `${row}: ${before} -> ${now}`);
    // Asked since, and nothing new.
    assert.equal(hasMovedOn(rows(row), at(now), at(now)), false);
  }
  // The topic list only came in after the rows.
  assert.equal(hasMovedOn(rows("needs_owner"), [], at("running")), true);
  assert.equal(hasMovedOn(rows("needs_owner"), [], at("needs_owner")), false);
  assert.equal(hasMovedOn(rows("not_started"), [], at("failed")), false);
  // The list catches up with what the rows say already.
  assert.equal(hasMovedOn(rows("completed"), at("running"), at("completed")), false);
  // A second try counts, not the first.
  assert.equal(hasMovedOn(rows("failed", "completed"), at("running"), at("completed")), false);
});

test("nothing is asked for other topics, unknown ones, or rows that are asked about anyway", () => {
  const rows = (state: string, childId: string | null = "c") => parseSpawnStatuses([{ dispatch_id: "d", child_id: childId, state }]);
  const before = parseChildren([child("c", "completed"), child("other", "running")]);
  assert.equal(hasMovedOn(rows("completed"), before, parseChildren([child("c", "completed"), child("other", "failed")])), false);
  assert.equal(hasMovedOn(rows("completed"), before, []), false);
  assert.equal(hasMovedOn(rows("failed", null), before, parseChildren([child("c", "running")])), false);
  assert.equal(hasMovedOn(rows("running"), before, parseChildren([child("c", "failed")])), false);
  assert.equal(hasMovedOn(null, [], before), false);
});

test("a plan approved after the topic list caught up is noticed", () => {
  const rows = parseSpawnStatuses([{ dispatch_id: "d", child_id: "c", state: "needs_owner" }]);
  const at = (state: string) => parseChildren([child("c", state)]);
  // The rows were read while the list still said "running"; back to "running" is news all the same.
  const caughtUp = followTopics(rows, statesOf(at("running")), at("needs_owner"));
  assert.equal(caughtUp.moved, false);
  assert.equal(followTopics(rows, caughtUp.seen, at("running")).moved, true);
  // A list that is only late is no news.
  assert.equal(followTopics(rows, statesOf(at("running")), at("running")).moved, false);
});
