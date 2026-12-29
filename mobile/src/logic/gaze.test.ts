import assert from "node:assert/strict";
import { test } from "node:test";
import { BODY } from "../logo/logoFur.ts";
import { LOGO_PRESETS } from "../logo/logoStyle.ts";
import { CURIOUS, GLANCES, REST, SMILE, WINK, watching } from "./gaze.ts";

const atWork = Object.values(LOGO_PRESETS).flatMap(watching);

test("both eyes stay on the body and side by side in every pose", () => {
  for (const { eyes } of [REST, SMILE, WINK, ...CURIOUS, ...GLANCES, ...atWork]) {
    for (const eye of eyes) assert.ok(Math.hypot(eye.x, eye.y) < BODY * 0.8);
    const [left, right] = eyes;
    assert.ok(right.x - left.x > 8);
  }
});

test("at work it follows the line from left to right", () => {
  const [early, , late] = watching(LOGO_PRESETS.surf);
  assert.ok(early!.eyes[0].x < late!.eyes[0].x);
});
