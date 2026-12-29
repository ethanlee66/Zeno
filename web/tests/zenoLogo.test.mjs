import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { createLogoMotion, restingPose } = await load("src/logo/zenoLogoMotion.ts");
const { DEFAULT_LOGO, LOGO_PRESETS, decodeLogo, encodeLogo } = await load("src/logo/logoStyle.ts");
const { LINE_POINTS, SIGNS, centred, lineFromHand, outlineOf, placeBot } = await load("src/logo/logoLine.ts");
const { logoMarkup } = await load("src/logo/logoDrawing.ts");

const { hexToRgb, hsvToRgb, readHex, rgbToHex, rgbToHsv } = await load("src/utils/color.ts");

const IDLE = { hovered: false, focused: true, pointer: () => null };
const AWAY = { ...IDLE, focused: false };
const FRAME = 1000 / 60;
const logo = (sign = null) => createLogoMotion(0, DEFAULT_LOGO, sign, () => 0.5);

/** Plays the loop as the browser does on a 60 Hz screen, and returns how many frames it drew. */
function play(motion, from, seconds, input, each = () => {}) {
  const end = from + seconds * 1000;
  let now = from, frames = 0, last;
  while (now < end) {
    last = motion.step(now, input);
    each(last.pose);
    frames += 1;
    now = last.wait === 0 ? now + FRAME : Math.ceil((now + last.wait) / FRAME) * FRAME;
  }
  return { frames, last };
}
const lineIs = (pose, { points, widths }) => points.every((p, i) => Math.abs(p[0] - pose.lineX[i]) + Math.abs(p[1] - pose.lineY[i]) < 0.1 && Math.abs(widths[i] - pose.lineW[i]) < 0.1);

test("a logo at rest in a window without focus draws nothing", () => {
  const { frames, last } = play(logo(), 0, 3600, AWAY);
  assert.equal(frames, 1);
  assert.equal(last.wait, Infinity);
  assert.deepEqual(last.pose, restingPose(DEFAULT_LOGO));
});

test("an idle logo still blinks and looks around, but sleeps most of the time", () => {
  let blinked = false, looked = false;
  const { frames } = play(logo(), 0, 60, IDLE, (pose) => {
    blinked ||= pose.eyeL < 0.5;
    looked ||= Math.abs(pose.yaw - 0.44) > 0.3;
  });
  assert.ok(blinked && looked);
  assert.ok(frames < 60 * 60 * 0.4, `${frames} frames in a minute`);
});

test("a quiet logo draws nothing at rest, also with focus", () => {
  assert.equal(play(logo(), 0, 3600, { ...IDLE, quiet: true }).frames, 1);
});

test("a busy logo writes its line at about 30 fps, and slower while another app is in use", () => {
  for (const [focused, limit] of [[true, 42], [false, 15]]) {
    let thin = false, whole = false;
    const { frames } = play(logo(), 0, 60, { ...IDLE, busy: true, focused }, (pose) => {
      const share = pose.lineW[50] / DEFAULT_LOGO.line.widths[50];
      thin ||= share < 0.4;
      whole ||= share > 0.9;
    });
    assert.ok(thin && whole);
    // Blinks run at full rate, hence the margin above 30.
    assert.ok(frames < 60 * limit, `${frames} frames in a minute, focused: ${focused}`);
  }
});

test("the line turns into a sign and back, and the logo rests each time", () => {
  const motion = logo();
  play(motion, 0, 1, AWAY);
  motion.setSign("waiting", 1_000);
  const asks = play(motion, 1_000, 60, AWAY).last;
  assert.ok(lineIs(asks.pose, SIGNS.waiting.line) && asks.wait === Infinity);
  motion.setSign("done", 61_000);
  const done = play(motion, 61_000, 1.8, AWAY).last;
  assert.ok(lineIs(done.pose, SIGNS.done.line) && done.pose.happy > 0.9);
  const after = play(motion, 62_900, 30, AWAY).last;
  assert.ok(lineIs(after.pose, DEFAULT_LOGO.line) && after.wait === Infinity);
  motion.setSign("failed", 93_000);
  assert.ok(play(motion, 93_000, 10, { ...AWAY, brief: true, busy: true }).last.wait > 0, "a brief sign gives way to the work that goes on");
});

test("a brief sign is not shown again when the logo appears with it", () => {
  const { frames, last } = play(logo("failed"), 0, 60, { ...AWAY, brief: true });
  assert.ok(lineIs(last.pose, DEFAULT_LOGO.line));
  assert.ok(frames < 200);
});

test("a sleepy logo falls asleep once, and wakes up when someone is there", () => {
  const motion = logo(), sleepy = { ...AWAY, sleepy: true };
  const { frames, last } = play(motion, 0, 3600, sleepy);
  assert.ok(lineIs(last.pose, SIGNS.asleep.line) && last.pose.closed > 0.9 && last.wait === Infinity);
  assert.ok(frames < 200, `${frames} frames in an hour`);
  motion.touched(3_600_000);
  assert.ok(lineIs(play(motion, 3_600_000, 20, sleepy).last.pose, DEFAULT_LOGO.line));
});

test("it comes to rest again after work, a poke, hovering and following the pointer", () => {
  const motion = logo();
  play(motion, 0, 5, { ...AWAY, busy: true });
  assert.equal(play(motion, 5_000, 10, AWAY).last.wait, Infinity);

  for (const kind of ["wink", "happy_orbit", "curious"]) motion.poke(kind);
  assert.equal(motion.step(15_000, AWAY).wait, 0);
  assert.equal(play(motion, 15_016, 15, AWAY).last.wait, Infinity);

  play(motion, 30_100, 2, { ...AWAY, hovered: true });
  motion.pointerMoved(32_100);
  const follow = { ...AWAY, pointer: () => ({ nx: -1, ny: 1 }) };
  const { last } = play(motion, 32_100, 4, follow);
  assert.ok(last.pose.yaw < 0 && last.wait > 1000);
  const rest = play(motion, 36_100, 15, follow).last;
  assert.equal(rest.wait, Infinity);
  assert.deepEqual(rest.pose, restingPose(DEFAULT_LOGO));
});

test("a logo survives being written down, and nonsense is refused", () => {
  for (const style of Object.values(LOGO_PRESETS)) {
    const text = encodeLogo(style), read = decodeLogo(text);
    assert.equal(encodeLogo(read), text);
    assert.deepEqual([read.tile, read.ink, read.skin, read.furry], [style.tile, style.ink, style.skin, style.furry]);
    assert.equal(read.line, style.line, "a ready-made line is recognised");
  }
  const drawn = { ...DEFAULT_LOGO, tile: "#7a1fd0", line: lineFromHand(Array.from({ length: 60 }, (_, i) => ({ x: 20 + i, y: 50 + 20 * Math.sin(i / 9), press: 1 }))) };
  const read = decodeLogo(encodeLogo(drawn));
  assert.equal(read.tile, "#7a1fd0");
  drawn.line.points.forEach((p, i) => assert.ok(Math.hypot(p[0] - read.line.points[i][0], p[1] - read.line.points[i][1]) < 0.5));
  const good = encodeLogo(DEFAULT_LOGO);
  for (const bad of [null, "", "z2-", good.slice(0, -1), good.replace("z2", "z3"), good.replace("ef4023", "url(x)"), good.replace("ef4023", "accent"), good.replace("ffffff", "fffff"), `${good}"><script>`]) assert.equal(decodeLogo(bad), null);
});

test("a hand-drawn line becomes even and fits, and the bot stands clear of it", () => {
  const raw = Array.from({ length: 200 }, (_, i) => ({ x: 10 + i * 0.1, y: 80 + 5 * Math.sin(i / 12), press: 1 }));
  const line = centred(lineFromHand(raw)), bot = placeBot(line);
  assert.equal(line.points.length, LINE_POINTS);
  const xs = line.points.map((p) => p[0]);
  assert.ok(Math.min(...xs) >= 12 && Math.max(...xs) <= 88 && Math.max(...xs) - Math.min(...xs) > 50);
  line.points.forEach((p, i) => assert.ok(Math.hypot(p[0] - bot.x, p[1] - bot.y) - line.widths[i] / 2 > bot.r));
  assert.doesNotMatch(outlineOf(line.points.map((p) => p[0]), line.points.map((p) => p[1]), line.widths), /NaN|undefined/);
});

test("a small logo stays small as markup", () => {
  assert.ok(logoMarkup(DEFAULT_LOGO, "x", "coarse").length < 16_000);
});

test("a body of any dark colour gets light eyes", () => {
  for (const [skin, light] of [["#2a2c33", true], ["#0b3d91", true], ["#ffe6b8", false], ["#ff5a5a", false]]) {
    assert.equal(logoMarkup({ ...DEFAULT_LOGO, skin }, "x", "coarse").includes("#fff4d8"), light, skin);
  }
});

test("colours come back from the palette's numbers unchanged", () => {
  for (const hex of ["#000000", "#ffffff", "#808080", "#ff0000", "#00ff01", "#0100ff", "#ef4023", "#2059dd", "#a9c5d8", "#7a1fd0"]) {
    assert.equal(rgbToHex(hsvToRgb(rgbToHsv(hexToRgb(hex)))), hex);
  }
  assert.equal(readHex("EF4023"), "#ef4023");
  assert.equal(readHex("#ef402"), null);
});
