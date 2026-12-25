import assert from "node:assert/strict";
import { test } from "node:test";
import { BUSY, CURIOUS, GLANCES, ORB, REST, SMILE, WINK } from "./gaze.ts";

test("both eyes stay on the ball and side by side in every pose", () => {
  for (const { eyes } of [REST, SMILE, WINK, ...CURIOUS, ...BUSY, ...GLANCES]) {
    for (const eye of eyes) assert.ok(Math.hypot(eye.x - ORB.x, eye.y - ORB.y) < ORB.r * 0.8);
    const [left, right] = eyes;
    assert.ok(right.x - left.x > 8);
  }
});

test("the crescent is straight at rest and gives way when it looks elsewhere", () => {
  assert.equal(REST.lean, 0);
  assert.ok(GLANCES[2].lean > 5);
});
