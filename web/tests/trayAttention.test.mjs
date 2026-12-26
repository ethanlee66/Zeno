// The tray counts to-dos with its own copy of the console's rules (it runs without a console window); both must agree.
import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { test } from "node:test";
import { load } from "./load.mjs";

const stored = new Map();
globalThis.localStorage = { getItem: (k) => stored.get(k) ?? null, setItem: (k, v) => stored.set(k, v), removeItem: (k) => stored.delete(k) };
globalThis.window ??= globalThis;

const NOW = new Date(2026, 11, 26, 12, 0);
const at = (day, hour = 0, minute = 0) => new Date(2026, 11, day, hour, minute).toISOString();
const { buildQueue } = await load("src/utils/cockpit.ts");
const { dismissHandoff } = await load("src/utils/replySeen.ts");
const { isDueTodayOpen, isOverdueOpen } = await load("src/utils/todoMeta.ts");
// Only web/ is copied to the build machine.
const skip = existsSync(new URL("../../desktop/src/main/attention.ts", import.meta.url)) ? false : "needs the whole repository";
const { buildAttention } = skip ? {} : await load("../desktop/src/main/attention.ts");

const todos = [], workbenches = {};
let line = 0;
function add(id, fields = {}, wb) {
  todos.push({
    id, domain: "work", line: ++line, section: "", section_key: "active", done: false, rejected: false, priority: "P1", is_new: false,
    text: id, raw: id, due: null, due_has_time: false, snooze: null, snoozed: false, overdue: false, source_ids: [], details: [], version: "", ...fields,
  });
  if (wb) workbenches[id] = { open_draft_count: 0, proposal_id: `p_${id}`, ...wb };
}
const finished = { proposal_status: "executed", session_status: "completed", finished_at: at(26, 11) };
add("plain");
add("draft-only", {}, { proposal_id: undefined });
for (const status of ["running", "queued", "Working", "completed", "failed", "error", "cancelled", "idle", null]) {
  for (const finishedAt of [at(26, 11), null]) {
    add(`s-${status}-${finishedAt ? "at" : "none"}`, {}, { proposal_status: "executed", session_status: status, finished_at: finishedAt });
  }
}
add("executing", {}, { proposal_status: "executing", session_status: null });
add("proposal-failed", {}, { proposal_status: "failed", session_status: null });
add("done", { done: true }, finished);
add("rejected", { rejected: true }, finished);
add("snoozed", { snooze: at(27, 9), snoozed: true }, finished);
add("snooze-over", { snooze: at(26, 9), snoozed: true }, finished);
add("due-day", { due: at(26) });
add("due-later-today", { due: at(26, 18), due_has_time: true });
add("due-earlier-today", { due: at(26, 9), due_has_time: true });
add("due-yesterday", { due: at(25) });
add("due-tomorrow", { due: at(27) });
add("due-snoozed", { due: at(26), snooze: at(27, 9), snoozed: true });
add("moved-back", {}, finished);
add("moved-back-due", { due: at(26) }, finished);
add("moved-back-then-new-turn", {}, { ...finished, finished_at: at(26, 10) });

test("the tray and the console sort the same to-dos into the same groups", { skip }, () => {
  const dismissed = {};
  globalThis.zenoDesktop = { setDismissedTurns: async (turns) => Object.assign(dismissed, turns) };
  for (const id of ["moved-back", "moved-back-due", "moved-back-then-new-turn"]) dismissHandoff({ domain: "work", id }, workbenches[id]);
  workbenches["moved-back-then-new-turn"] = finished;

  const overview = { todos: { work: todos }, todo_workbenches: { work: workbenches } };
  const queue = buildQueue(overview, "all", ["work"], null, NOW);
  const tray = buildAttention({ overview, chats: { sessions: [] }, status: {} }, dismissed, NOW);
  const ids = (rows, pick) => rows.map(pick).sort();
  assert.deepEqual(ids(tray.waiting, (w) => w.action.id), ids(queue.handoffRows, (r) => r.todo.id));
  assert.deepEqual(ids(tray.running, (r) => r.action.id), ids(queue.runningRows, (r) => r.todo.id));
  const dueRows = queue.todoRows.map((r) => r.todo);
  assert.deepEqual(ids(tray.due.filter((d) => d.overdue), (d) => d.action.id), ids(dueRows.filter((t) => isOverdueOpen(t, NOW)), (t) => t.id));
  assert.deepEqual(ids(tray.due.filter((d) => !d.overdue), (d) => d.action.id), ids(dueRows.filter((t) => isDueTodayOpen(t, NOW)), (t) => t.id));
  assert.ok(tray.waiting.some((w) => w.action.id === "moved-back-then-new-turn") && !tray.waiting.some((w) => w.action.id === "moved-back"));
});
