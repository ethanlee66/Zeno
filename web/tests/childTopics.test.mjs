import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { canRetryDispatch, childStatus, childrenSummary, dispatchStatus, foldChildren } = await load("src/components/ask/childTopics.ts");
const child = (id, state, unseen = false) => ({ id, state, unseen });

test("only finished and seen children fold away, order kept", () => {
  const list = [child("a", "completed"), child("b", "running"), child("c", "completed", true), child("d", "needs_owner"), child("e", "failed"), child("f", "stopped"), child("g", "queued")];
  const { shown, folded } = foldChildren(list);
  assert.deepEqual(shown.map((c) => c.id), ["b", "c", "d", "e", "g"]);
  assert.deepEqual(folded.map((c) => c.id), ["a", "f"]);
  assert.deepEqual(foldChildren(list, "a").shown.map((c) => c.id), ["a", "b", "c", "d", "e", "g"]);
});

test("one status stands for a folded list: the owner first, then work, then news", () => {
  assert.equal(childrenSummary([child("a", "running"), child("b", "needs_owner")]), "needs_owner");
  assert.equal(childrenSummary([child("a", "completed", true), child("b", "queued")]), "running");
  assert.equal(childrenSummary([child("a", "completed", true), child("b", "failed", true)]), "failed");
  assert.equal(childrenSummary([child("a", "completed", true)]), "result");
  assert.equal(childrenSummary([child("a", "completed"), child("b", "stopped")]), null);
});

test("states read as in the spec", () => {
  assert.equal(childStatus(child("a", "completed", true)), "result");
  assert.equal(childStatus(child("a", "completed")), "done");
  assert.equal(dispatchStatus("waiting"), "queued");
  assert.equal(dispatchStatus("not_started"), "failed");
  // The owner took the turn over: the row follows the owner's own turn.
  assert.equal(dispatchStatus("superseded", child("a", "running")), "running");
  assert.equal(dispatchStatus("failed", child("a", "running")), "failed");
  assert.deepEqual(["failed", "not_started", "stopped", "running", "completed", "superseded"].map(canRetryDispatch), [true, true, true, false, false, false]);
});
