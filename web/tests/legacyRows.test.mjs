import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { isDispatchItem, legacyRows } = await load("src/components/ask/legacyRows.ts");
const card = (id, status, extra = {}) => ({ id, domain: "work", status, payload: { title: `卡片 ${id}` }, ...extra });

test("cards, group members and old sub-agents give one row each", () => {
  const rows = legacyRows({
    proposals: [card("p1", "pending_approval"), card("p2", "executed", { receipt: { title: "**改名**", session_status: "completed" } })],
    taskGroups: [{ group: { id: "g1", goal: "x" }, children: [card("p2", "executed"), card("p3", "failed")], review: card("p4", "executed", { session_active: true }) }],
    spawns: [{ proposal_id: "p3", domain: "work", title: "重复" }, { proposal_id: "p5", domain: "home", title: "旧子任务", state: "completed" }, { proposal_id: "p6", domain: "home", title: "不明" }],
  });
  assert.deepEqual(rows.map((r) => [r.id, r.status]), [["p1", "expired"], ["p2", "done"], ["p3", "failed"], ["p4", "running"], ["p5", "done"], ["p6", null]]);
  assert.equal(rows[1].title, "改名");
});

test("dispatches are not old tasks", () => {
  const spawn = { dispatch_id: "d1", child_id: "c1", proposal_id: "p1", domain: "work", title: "新" };
  assert.ok(isDispatchItem(spawn));
  assert.deepEqual(legacyRows({ spawns: [spawn] }), []);
  assert.deepEqual(legacyRows({}), []);
});
