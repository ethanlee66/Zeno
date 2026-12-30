import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { connectStep, justReady } = await load("src/components/engineConnect.ts");
const engine = (over) => ({ id: "codex", installed: true, signed_in: true, running: null, failed: null, ...over });

test("the next step of an engine", () => {
  assert.equal(connectStep(engine({ installed: false, signed_in: null })), "download");
  assert.equal(connectStep(engine({ signed_in: false })), "sign_in");
  assert.equal(connectStep(engine()), "ready");
  assert.equal(connectStep(engine({ signed_in: null })), "ready", "a CLI that cannot say must not block the owner");
  assert.equal(connectStep(engine({ signed_in: null, failed: { phase: "signing_in", detail: "x" } })), "sign_in", "a failed sign-in stays visible");
  assert.equal(connectStep(engine({ installed: false, signed_in: null, running: "installing" })), "busy");
});

test("only a job that ended well selects its engine", () => {
  const running = [engine({ signed_in: null, running: "signing_in" })];
  assert.deepEqual(justReady(running, [engine()]), ["codex"]);
  assert.deepEqual(justReady(running, [engine({ signed_in: false, failed: { phase: "signing_in", detail: "x" } })]), []);
  assert.deepEqual(justReady(running, running), []);
  assert.deepEqual(justReady([engine()], [engine()]), [], "an engine that was ready before is not announced again");
});
