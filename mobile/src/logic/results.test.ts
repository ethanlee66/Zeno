/// <reference types="node" />
import assert from "node:assert/strict";
import { test } from "node:test";
import type { Json } from "./model.ts";
import {
  approveCardVerdict,
  approveGroupVerdict,
  decideVerdict,
  rejectCardVerdict,
  rejectGroupVerdict,
  sessionView,
} from "./results.ts";

const r = (status: number, body: Json = {}) => ({ status, body });
const proposal = (status: string) => ({ id: "p", status, content_hash: "new", payload: {} });

test("approving a task", () => {
  const cases: [ReturnType<typeof r> | null, string][] = [
    [null, "unknown"],
    [r(200, { ok: true, proposal: proposal("executed") }), "started"],
    [r(409, { code: "already_executed" }), "started"],
    [r(409, { code: "executing" }), "starting"],
    [r(409, { code: "hash_mismatch" }), "changed"],
    [r(409, { code: "group_member" }), "grouped"],
    [r(409), "handled"],
    [r(500, { proposal: proposal("failed") }), "startFailed"],
    [r(500), "unknown"],
    [r(502), "unknown"],
    [r(503), "busy"],
    [r(429), "busy"],
    [r(400), "refused"],
    [r(401), "notAllowed"],
    [r(403), "notAllowed"],
    [r(404), "gone"],
  ];
  for (const [reply, outcome] of cases) {
    assert.equal(approveCardVerdict(reply).outcome, outcome, JSON.stringify(reply));
  }
  assert.equal(
    approveCardVerdict(r(409, { code: "hash_mismatch", proposal: proposal("pending_approval") })).card!.hash,
    "new",
  );
});

test("a refusal carries the computer's reason, other failures none", () => {
  const body = { ok: false, error: " No model chosen " };
  for (const read of [
    approveCardVerdict,
    rejectCardVerdict,
    approveGroupVerdict,
    rejectGroupVerdict,
    (x: ReturnType<typeof r>) => decideVerdict(x, "deny"),
  ]) {
    assert.equal(read(r(400, body)).reason, "No model chosen");
    assert.deepEqual(
      [r(400), r(500, body), r(503, body)].map((x) => read(x).reason),
      [undefined, undefined, undefined],
    );
  }
});

test("rejecting", () => {
  assert.deepEqual(
    [null, r(200), r(409), r(404)].map((x) => rejectCardVerdict(x).outcome),
    ["unknown", "rejected", "handled", "gone"],
  );
  assert.deepEqual(
    [null, r(200), r(409), r(404)].map((x) => rejectGroupVerdict(x).outcome),
    ["unknown", "rejected", "handled", "gone"],
  );
});

test("a group answer is read from its results, not from ok", () => {
  const read = (results: Json[], group: Json = {}) => {
    const v = approveGroupVerdict(
      r(200, { ok: true, results, task_group: { group: { id: "g", status: "running", ...group } } }),
    );
    return [v.outcome, v.startedCount, v.failedCount];
  };
  assert.deepEqual(
    read([
      { id: "a", ok: true },
      { id: "b", ok: true },
    ]),
    ["started", 2, 0],
  );
  assert.deepEqual(
    read([
      { id: "a", ok: true },
      { id: "b", ok: false, status: "failed", code: "start_failed" },
    ]),
    ["partial", 1, 1],
  );
  assert.deepEqual(read([{ id: "a", ok: false, code: "hash_mismatch", status: "pending_approval" }]), [
    "noneStarted",
    0,
    1,
  ]);
  assert.deepEqual(
    read([
      { id: "a", ok: true },
      { id: "b", ok: false, code: "skipped", status: "rejected" },
    ]),
    ["started", 1, 0],
  );
  assert.deepEqual(read([{ id: "a", ok: true }], { review_state: "not_approved" }), ["partial", 1, 1]);
  assert.deepEqual(read([]), ["noneStarted", 0, 0]);
  const settled = (group: Json) =>
    approveGroupVerdict(r(409, { code: "not_pending", task_group: { group: { id: "g", ...group } } }))
      .outcome;
  assert.deepEqual(
    [
      settled({ approved_at: "2026-12-24T00:00:00Z" }),
      settled({ status: "cancelled" }),
      approveGroupVerdict(null).outcome,
    ],
    ["started", "handled", "unknown"],
  );
});

test("deciding a tool approval", () => {
  assert.equal(decideVerdict(r(200), "deny").outcome, "denied");
  assert.equal(decideVerdict(r(200), "allow_session").outcome, "allowed");
  assert.deepEqual(
    [r(404), r(409), r(403), r(403, { code: "scope_required" }), r(500), null].map(
      (x) => decideVerdict(x, "allow_once").outcome,
    ),
    ["handled", "handled", "chatEnded", "notAllowed", "unknown", "unknown"],
  );
});

test("session state", () => {
  assert.deepEqual(sessionView(r(200, { snapshot: { state: "completed" }, summary: "Done" })), {
    phase: "completed",
    summary: "Done",
    error: "",
  });
  assert.equal(sessionView(r(200, { snapshot: { state: "new_state" } })).phase, "unreadable");
  assert.equal(sessionView(r(502)).phase, "unreadable");
  assert.equal(sessionView(null).phase, "unreadable");
});
