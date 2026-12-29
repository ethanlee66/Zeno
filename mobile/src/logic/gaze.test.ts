import assert from "node:assert/strict";
import { test } from "node:test";
import { BODY } from "../logo/logoFur.ts";
import { LOGO_PRESETS, PERSONALITY_KEYS } from "../logo/logoStyle.ts";
import { CURIOUS, GLANCES, QUIET_TILT, REST, SMILE, TSUN_HMPH, TSUN_PEEK, WINK, glancesFor, restFor, watching } from "./gaze.ts";

const atWork = Object.values(LOGO_PRESETS).flatMap(watching);
const allPoses = [
  REST, SMILE, WINK, TSUN_HMPH, TSUN_PEEK, QUIET_TILT,
  ...CURIOUS, ...GLANCES, ...atWork,
  ...PERSONALITY_KEYS.flatMap((p) => [restFor(p), ...glancesFor(p)]),
];

test("both eyes stay on the body and side by side in every pose", () => {
  for (const { eyes, head } of allPoses) {
    for (const eye of eyes) assert.ok(Math.hypot(eye.x, eye.y) < BODY * 0.8);
    const [left, right] = eyes;
    assert.ok(right.x - left.x > 8);
    assert.ok(head.sx >= 0.68 && head.sx <= 1 && head.sy >= 0.76 && head.sy <= 1);
  }
});

test("at work it follows the line from left to right", () => {
  const [early, , late] = watching(LOGO_PRESETS.surf);
  assert.ok(early!.eyes[0].x < late!.eyes[0].x);
});
