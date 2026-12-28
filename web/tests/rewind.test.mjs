import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { cutFrom, leavesWork, mergeReloaded, recordsToMessages } = await load("src/components/ask/askModelHelpers.ts");
const { dropRewound } = await load("src/components/sessionDetailHelpers.ts");
const rec = (seq, role, content, over = {}) => ({ seq, role, content, at: `t${seq}`, ...over });
const session = (messages, archived_count = 0) => ({ id: "s", messages, archived_count });

test("the thread is cut at the changed message", () => {
  const list = recordsToMessages(session([rec(1, "user", "a"), rec(2, "assistant", "b"), rec(3, "user", "c", { editable: true }), rec(4, "assistant", "d")]));
  assert.deepEqual(cutFrom(list, list[2].id).map((m) => m.content), ["a", "b"]);
  assert.equal(cutFrom(list, "unknown"), list);
  assert.deepEqual(list.map((m) => m.editable), [undefined, undefined, true, undefined]);
});

test("only what is removed counts as work that stays", () => {
  const tool = (name) => ({ tool_calls: [{ id: "1", name, status: "complete" }] });
  const list = recordsToMessages(session([rec(1, "user", "a"), rec(2, "assistant", "b", tool("Edit")), rec(3, "user", "c"), rec(4, "assistant", "d", tool("Read"))]));
  assert.deepEqual([leavesWork(list, list[0].id), leavesWork(list, list[2].id)], [true, false]);
  const sent = recordsToMessages(session([rec(1, "user", "a"), rec(2, "assistant", "b", { spawns: [{ title: "x" }] })]));
  assert.equal(leavesWork(sent, sent[0].id), true);
});

test("after a change elsewhere the same number shows the new message", () => {
  const shown = recordsToMessages(session([rec(1, "user", "a"), rec(2, "assistant", "b"), rec(3, "user", "old"), rec(4, "assistant", "old answer")]))
    .map((m) => ({ ...m, origin: "queue" }));
  const merged = mergeReloaded(shown, session([rec(1, "user", "a"), rec(2, "assistant", "b"), rec(3, "user", "new", { at: "later" })]), new Set());
  assert.deepEqual(merged.map((m) => [m.content, m.origin]), [["a", "queue"], ["b", "queue"], ["new", undefined]]);
});

test("a message sent here takes its stored number and keeps its row; archived ones stay on top", () => {
  const local = [{ id: "user-1", role: "user", content: "c", at: "x", status: "done", seq: 3 }, { id: "asst-1", role: "assistant", content: "d", at: "x", status: "done" }];
  const shown = [...recordsToMessages(session([rec(1, "user", "a"), rec(2, "assistant", "b")])), ...local];
  const merged = mergeReloaded(shown, session([rec(3, "user", "c", { editable: true }), rec(4, "assistant", "d")], 2), new Set());
  assert.deepEqual(merged.map((m) => [m.id, m.seq, m.at, m.editable]), [["s-1", 1, "t1", undefined], ["s-2", 2, "t2", undefined], ["user-1", 3, "t3", true], ["asst-1", 4, "t4", undefined]]);
});

test("turns that were removed later are gone, the ones after that stay", () => {
  const ev = (seq, turn, kind = "text", over = {}) => ({ seq, turn, kind, ts: "", ...over });
  const events = [ev(1, 0), ev(2, 1), ev(3, 2), ev(4, 3), ev(5, 2, "rewind", { from_turn: 2 }), ev(6, 2), ev(7, 3)];
  assert.deepEqual(dropRewound(events).map((e) => e.seq), [1, 2, 6, 7]);
  assert.deepEqual(dropRewound([ev(1, 0), ev(2, 1), ev(3, 1, "rewind", { from_turn: 1 })]), []);
  const plain = events.slice(0, 4);
  assert.equal(dropRewound(plain), plain);
});
