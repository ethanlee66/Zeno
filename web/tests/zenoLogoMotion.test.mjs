import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { createLogoMotion, REST_POSE } = await load("src/components/zenoLogoMotion.ts");

const IDLE = { busy: false, hovered: false, focused: true, pointer: () => null };
const FRAME = 1000 / 60;

/** Plays the loop as the browser does on a 60 Hz screen, and returns how many frames it drew. */
function play(motion, from, seconds, input) {
  const end = from + seconds * 1000;
  let now = from, frames = 0, last;
  while (now < end) {
    last = motion.step(now, input);
    frames += 1;
    now = last.wait === 0 ? now + FRAME : Math.ceil((now + last.wait) / FRAME) * FRAME;
  }
  return { frames, last };
}

test("a logo at rest in a window without focus draws nothing", () => {
  const { frames, last } = play(createLogoMotion(0, () => 0.5), 0, 3600, { ...IDLE, focused: false });
  assert.equal(frames, 1);
  assert.equal(last.wait, Infinity);
  assert.deepEqual(last.pose, REST_POSE);
});

test("an idle logo still blinks and looks around, but sleeps most of the time", () => {
  let blinked = false, looked = false, frames = 0;
  const motion = createLogoMotion(0, () => 0.5);
  for (let now = 0; now < 60_000;) {
    const { pose, wait } = motion.step(now, IDLE);
    blinked ||= pose.eyeL < 0.5;
    looked ||= Math.abs(pose.yaw - REST_POSE.yaw) > 0.3;
    frames += 1;
    now += wait === 0 ? FRAME : Math.max(wait, 1);
  }
  assert.ok(blinked && looked);
  assert.ok(frames < 60 * 60 * 0.4, `${frames} frames in a minute`);
});

test("a busy logo turns at about 30 fps, and slower while another app is in use", () => {
  for (const [focused, limit] of [[true, 40], [false, 13]]) {
    const motion = createLogoMotion(0, () => 0.5);
    const first = motion.step(0, { ...IDLE, busy: true }).pose.crescentDeg;
    motion.pointerMoved(FRAME);
    const { frames, last } = play(motion, FRAME, 60, { ...IDLE, busy: true, focused, pointer: () => ({ nx: 1, ny: 1 }) });
    assert.notEqual(last.pose.crescentDeg, first);
    // Blinks run at full rate, hence the margin above 30.
    assert.ok(frames < 60 * limit, `${frames} frames in a minute, focused: ${focused}`);
  }
});

test("it comes to rest again after work, a poke, hovering and following the pointer", () => {
  const away = { ...IDLE, focused: false };
  const motion = createLogoMotion(0, () => 0.5);
  play(motion, 0, 5, { ...away, busy: true });
  assert.equal(play(motion, 5_000, 10, away).last.wait, Infinity);

  for (const kind of ["wink", "happy_orbit", "curious"]) motion.poke(kind);
  assert.equal(motion.step(15_000, away).wait, 0);
  assert.equal(play(motion, 15_016, 15, away).last.wait, Infinity);

  play(motion, 30_100, 2, { ...away, hovered: true });
  motion.pointerMoved(32_100);
  const follow = { ...away, pointer: () => ({ nx: -1, ny: 1 }) };
  const { last } = play(motion, 32_100, 4, follow);
  assert.ok(last.pose.yaw < 0 && last.wait > 1000);
  const rest = play(motion, 36_100, 15, follow).last;
  assert.equal(rest.wait, Infinity);
  assert.ok(Math.abs(rest.pose.yaw - REST_POSE.yaw) < 1e-9);
});
