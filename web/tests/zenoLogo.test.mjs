import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { createLogoMotion, restingPose } = await load("src/logo/zenoLogoMotion.ts");
const { DEFAULT_LOGO, LOGO_PRESETS, MATERIAL_KEYS, PERSONALITY_KEYS, decodeLogo, encodeLogo, presetOf } = await load("src/logo/logoStyle.ts");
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

/** The faces and signs a logo shows one after the other. */
function shows(motion, from, seconds, input) {
  const seen = [];
  const { last } = play(motion, from, seconds, input, (pose) => {
    const sign = Object.keys(SIGNS).find((key) => lineIs(pose, SIGNS[key].line));
    const now = pose.face && pose.faceOpen > 0.9 ? pose.face : sign;
    if (now && seen.at(-1) !== now) seen.push(now);
  });
  return { seen, last };
}

test("news is shown as a face for a moment, and a sign that still stands comes back", () => {
  const input = { ...AWAY, faces: "instead", small: true };
  const motion = logo();
  play(motion, 0, 1, input);
  motion.setSign("waiting", 1_000);
  const asks = shows(motion, 1_000, 30, input);
  assert.deepEqual(asks.seen, ["blank", "waiting"]);
  assert.equal(asks.last.wait, Infinity);
  motion.setSign("done", 31_000);
  let widest = 0;
  play(motion, 31_000, 2, input, (pose) => { widest = Math.max(widest, pose.r); });
  assert.ok(widest > DEFAULT_LOGO.bot.r * 1.25, "a small logo makes its bot larger for the face");
  const done = play(motion, 33_016, 30, input).last;
  assert.equal(done.wait, Infinity);
  assert.deepEqual(done.pose, restingPose(DEFAULT_LOGO));
});

test("the sidebar logo shows the sign, then the face, then rests, also for something finished elsewhere", () => {
  const input = { ...AWAY, brief: true, faces: "after", small: true };
  for (const [personality, face] of [["classic", "sad"], ["tsundere", "angry"]]) {
    const style = { ...DEFAULT_LOGO, personality }, motion = createLogoMotion(0, style, null, () => 0.5);
    play(motion, 0, 1, input);
    motion.setSign("failed", 1_000);
    assert.deepEqual(shows(motion, 1_000, 20, input).seen, ["failed", face]);
    motion.finished(21_000);
    const { seen, last } = shows(motion, 21_000, 20, input);
    assert.deepEqual(seen, ["done", "shades"], "the older sign is no news any more");
    assert.deepEqual(last.pose, restingPose(style));
    assert.equal(last.wait, Infinity);
  }
});

test("a failure that was known before a question is no news when the question is answered", () => {
  const input = { ...AWAY, brief: true, faces: "after" }, motion = logo("failed");
  play(motion, 0, 1, input);
  motion.setSign("waiting", 1_000);
  assert.deepEqual(shows(motion, 1_000, 20, input).seen, ["waiting", "blank"]);
  motion.setSign("failed", 21_000);
  assert.deepEqual(shows(motion, 21_000, 20, input).seen, []);
  motion.setSign(null, 41_000);
  motion.setSign("waiting", 42_000);
  motion.setSign("failed", 43_000);
  assert.deepEqual(shows(motion, 43_000, 20, input).seen, ["failed", "sad"]);
  motion.finished(63_000);
  play(motion, 63_000, 1, input);
  motion.setSign(null, 64_000);
  assert.deepEqual(shows(motion, 64_000, 20, input).seen, ["done", "shades"], "an older sign that goes away does not cut off what was finished");
});

test("a greeting has a face, but not in the mecha helmet", () => {
  const input = { ...AWAY, faces: "instead" };
  for (const [style, face] of [[DEFAULT_LOGO, "stars"], [{ ...DEFAULT_LOGO, personality: "tsundere" }, "sly"], [LOGO_PRESETS.mecha, null]]) {
    const motion = createLogoMotion(0, style, null, () => 0.5);
    motion.poke("happy_orbit", 0);
    const { seen, last } = shows(motion, 0, 15, input);
    motion.poke("happy_orbit", 15_000);
    assert.ok(play(motion, 15_000, 2.5, input).last.wait > 0, "a face that stands still is not drawn again");
    assert.deepEqual(seen, face ? [face] : []);
    assert.deepEqual(last.pose, restingPose(style));
  }
  const mecha = createLogoMotion(0, LOGO_PRESETS.mecha, null, () => 0.5);
  mecha.setSign("failed", 0);
  assert.deepEqual(shows(mecha, 0, 10, input).seen, ["failed"]);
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

test("a logo survives being written down, legacy z2 still decodes, and nonsense is refused", () => {
  for (const style of Object.values(LOGO_PRESETS)) {
    const text = encodeLogo(style), read = decodeLogo(text);
    assert.equal(encodeLogo(read), text);
    assert.deepEqual([read.tile, read.ink, read.skin, read.material, read.personality], [style.tile, style.ink, style.skin, style.material, style.personality]);
    assert.equal(read.line, style.line, "a ready-made line is recognised");
  }
  for (const material of MATERIAL_KEYS) for (const personality of PERSONALITY_KEYS) {
    const custom = { ...DEFAULT_LOGO, material, personality };
    const read = decodeLogo(encodeLogo(custom));
    assert.deepEqual([read.material, read.personality], [material, personality]);
  }
  // Legacy z2 format (0 = smooth, 1 = fur, implicit classic personality) decodes cleanly.
  const good = encodeLogo(DEFAULT_LOGO);
  const v2Fur = good.replace(/^z3-/, "z2-").replace("-00-", "-1-");
  const v2Smooth = good.replace(/^z3-/, "z2-").replace("-00-", "-0-");
  assert.deepEqual([decodeLogo(v2Fur).material, decodeLogo(v2Fur).personality], ["fur", "classic"]);
  assert.deepEqual([decodeLogo(v2Smooth).material, decodeLogo(v2Smooth).personality], ["smooth", "classic"]);

  const drawn = { ...DEFAULT_LOGO, tile: "#7a1fd0", line: lineFromHand(Array.from({ length: 60 }, (_, i) => ({ x: 20 + i, y: 50 + 20 * Math.sin(i / 9), press: 1 }))) };
  const read = decodeLogo(encodeLogo(drawn));
  assert.equal(encodeLogo({ ...read, tile: "#123456" }).slice(-225), encodeLogo(drawn).slice(-225), "a line that was read is written down as it was");
  assert.equal(read.tile, "#7a1fd0");
  drawn.line.points.forEach((p, i) => assert.ok(Math.hypot(p[0] - read.line.points[i][0], p[1] - read.line.points[i][1]) < 0.5));
  for (const bad of [null, "", "z2-", "z3-", good.slice(0, -1), good.replace("z3-", "z4-"), good.replace("-00-", "-90-"), good.replace("-00-", "-19-"), good.replace("ef4023", "url(x)"), good.replace("ef4023", "accent"), good.replace("ffffff", "fffff"), `${good}"><script>`]) assert.equal(decodeLogo(bad), null);
});

test("all personalities settle cleanly to rest and sleep when unfocused", () => {
  for (const personality of PERSONALITY_KEYS) {
    const style = { ...DEFAULT_LOGO, personality };
    const motion = createLogoMotion(0, style, null, () => 0.5);
    const still = play(motion, 0, 600, AWAY);
    assert.equal(still.frames, 1, personality);
    assert.equal(still.last.wait, Infinity, personality);
    assert.deepEqual(still.last.pose, restingPose(style), personality);

    motion.poke();
    assert.equal(motion.step(600_000, AWAY).wait, 0, personality);
    const after = play(motion, 600_016, 15, AWAY).last;
    assert.equal(after.wait, Infinity, `${personality} returns to rest`);
  }
});

test("a mecha that is poked puts its suit on again and settles to rest", () => {
  const style = LOGO_PRESETS.mecha;
  const motion = createLogoMotion(0, style, null, () => 0.5);
  play(motion, 0, 3, AWAY);
  motion.poke(undefined, 3_000);
  let sawOpenShell = false, sawOpenFace = false, peakFlash = 0;
  const { last } = play(motion, 3_000, 10, AWAY, (pose) => {
    sawOpenShell ||= pose.armorShell > 0.5;
    sawOpenFace ||= pose.armorFace > 0.5;
    peakFlash = Math.max(peakFlash, pose.armorFlash);
  });
  assert.ok(sawOpenShell && sawOpenFace && peakFlash > 0.5, "suit-up opens shell and faceplate and flashes on lock-in even after idle");
  assert.equal(last.pose.armorShell, 0);
  assert.equal(last.pose.armorFace, 0);
  assert.equal(last.wait, Infinity);
});

test("only a line that says so passes in front of the bot, also after it was written down", () => {
  const planet = decodeLogo(encodeLogo(LOGO_PRESETS.planet));
  for (const material of MATERIAL_KEYS) {
    assert.match(logoMarkup({ ...planet, material }, "a", "fine"), /data-bot[^]*data-front/, material);
    assert.doesNotMatch(logoMarkup({ ...DEFAULT_LOGO, material }, "a", "fine"), /data-front/, material);
  }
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

test("a small logo stays small as markup for every material", () => {
  for (const material of MATERIAL_KEYS) {
    assert.ok(logoMarkup({ ...DEFAULT_LOGO, material }, "x", "coarse").length < 16_000, material);
  }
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
