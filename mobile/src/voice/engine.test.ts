import assert from "node:assert/strict";
import { test } from "node:test";
import { canTranscribe } from "./engine.ts";

const status = (stt: object) => ({ status: 200, body: { ok: true, stt } });

test("the microphone is offered only when the computer can transcribe", () => {
  assert.equal(canTranscribe(status({ available: true, provider: "apple" }), null), true);
  assert.equal(canTranscribe(status({ available: true, provider: "gemini-api" }), null), true);
  for (const reason_code of ["cli_not_found", "not_authenticated", "timeout", "demo_mode"]) {
    assert.equal(canTranscribe(status({ available: false, provider: "gemini-api", reason_code }), true), false, reason_code);
  }
  assert.equal(canTranscribe({ status: 200, body: { ok: true } }, true), false);
  assert.equal(canTranscribe({ status: 404, body: {} }, true), false);
});

test("without an answer what was known stands, and at first nothing is", () => {
  for (const last of [null, true, false]) {
    assert.equal(canTranscribe(null, last), last);
    assert.equal(canTranscribe({ status: 503, body: {} }, last), last);
  }
});
