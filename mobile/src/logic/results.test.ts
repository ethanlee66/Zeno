/// <reference types="node" />
import assert from "node:assert/strict";
import { test } from "node:test";
import type { Json } from "./model.ts";
import { common, decideVerdict, sessionView } from "./results.ts";

const r = (status: number, body: Json = {}) => ({ status, body });

test("answers that say nothing about the item", () => {
  assert.deepEqual(
    [400, 401, 403, 404, 429, 500, 502, 503].map((status) => common(r(status)).outcome),
    ["refused", "notAllowed", "notAllowed", "gone", "busy", "unknown", "unknown", "busy"],
  );
});

test("a refusal carries the computer's reason, other failures none", () => {
  const body = { ok: false, error: " No model chosen " };
  assert.equal(decideVerdict(r(400, body), "deny").reason, "No model chosen");
  assert.deepEqual(
    [r(400), r(500, body), r(503, body)].map((x) => decideVerdict(x, "deny").reason),
    [undefined, undefined, undefined],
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
  for (const s of ["running", "working", "in_progress", "executing", "queued", "pending", "waiting", "starting"]) {
    assert.equal(sessionView(r(200, { snapshot: { state: s } })).phase, "running", s);
  }
  assert.equal(sessionView(r(200, { snapshot: { state: "done" } })).phase, "completed");
  assert.equal(sessionView(r(200, { snapshot: { state: "error" } })).phase, "failed");
  assert.equal(sessionView(r(200, { snapshot: { state: "aborted" } })).phase, "cancelled");
  assert.equal(sessionView(r(200, { snapshot: { state: "new_state" } })).phase, "unreadable");
  assert.equal(sessionView(r(502)).phase, "unreadable");
  assert.equal(sessionView(null).phase, "unreadable");
});
