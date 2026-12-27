import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { createDictationKeys } = await load("src/components/voice/dictationKeys.ts");

const key = (code, over = {}) => ({ code, key: code, metaKey: true, ctrlKey: false, shiftKey: true, altKey: false, isComposing: false, keyCode: 0, repeat: false, ...over });
const chord = (over) => key("KeyD", over);
const escape = (over) => key("Escape", { metaKey: false, shiftKey: false, ...over });

/** The machine with a clock and a recorder that only notes its calls; `s.phase` is set by the test. */
function setup(phase = "idle") {
  const s = { phase, time: 1000, blocked: false, calls: [] };
  s.keys = createDictationKeys({
    phase: () => s.phase, blocked: () => s.blocked, now: () => s.time,
    start: () => { s.calls.push("start"); s.phase = "starting"; },
    stop: () => s.calls.push("stop"),
    cancel: () => { s.calls.push("cancel"); s.phase = "idle"; },
  });
  return s;
}

test("holding records until the release", () => {
  const s = setup();
  assert.equal(s.keys.keydown(chord()), true);
  s.phase = "recording";
  s.time += 300;
  s.keys.keyup(chord());
  assert.deepEqual(s.calls, ["start", "stop"]);
});

test("a tap keeps recording and the second press stops", () => {
  const s = setup();
  s.keys.keydown(chord());
  s.time += 299;
  s.keys.keyup(chord());
  s.phase = "recording";
  s.time += 5000;
  s.keys.keyup(key("ShiftLeft", { shiftKey: false }));
  assert.deepEqual(s.calls, ["start"]);
  assert.equal(s.keys.keydown(chord()), true);
  s.time += 1000;
  s.keys.keyup(chord());
  assert.deepEqual(s.calls, ["start", "stop"]);
});

test("the microphone may still be opening at the release or at the second press", () => {
  const held = setup();
  held.keys.keydown(chord());
  held.time += 800;
  held.keys.keyup(chord());
  assert.deepEqual(held.calls, ["start", "stop"]);

  const tapped = setup();
  tapped.keys.keydown(chord());
  tapped.keys.keyup(chord());
  tapped.keys.keydown(chord());
  assert.deepEqual(tapped.calls, ["start", "stop"]);
});

test("while transcribing and after a failure the chord does nothing but is used up", () => {
  for (const phase of ["transcribing", "failed"]) {
    const s = setup(phase);
    assert.equal(s.keys.keydown(chord()), true);
    s.time += 1000;
    s.keys.keyup(chord());
    assert.deepEqual(s.calls, []);
  }
});

test("Escape cancels every busy phase and is left alone when idle", () => {
  for (const phase of ["starting", "recording", "transcribing", "failed"]) {
    const s = setup(phase);
    assert.equal(s.keys.keydown(escape()), true);
    assert.deepEqual(s.calls, ["cancel"]);
    assert.equal(s.keys.keydown(escape({ repeat: true })), true, "a held Escape must not close the drawer");
    assert.equal(s.keys.keydown(escape()), false);
    assert.deepEqual(s.calls, ["cancel"]);
  }
  assert.equal(setup().keys.keydown(escape()), false);
});

test("a release after Escape does not stop anything", () => {
  const s = setup();
  s.keys.keydown(chord());
  s.time += 500;
  s.keys.keydown(escape());
  s.keys.keyup(chord());
  assert.deepEqual(s.calls, ["start", "cancel"]);
});

test("letting go of a modifier ends the hold when the letter's keyup is missing", () => {
  for (const up of [key("MetaLeft", { metaKey: false }), key("ShiftLeft", { shiftKey: false })]) {
    const s = setup();
    s.keys.keydown(chord());
    s.time += 400;
    s.keys.keyup(key("KeyX"));
    assert.deepEqual(s.calls, ["start"], "an unrelated key does not end it");
    s.keys.keyup(up);
    s.keys.keyup(chord());
    assert.deepEqual(s.calls, ["start", "stop"]);
  }
});

test("losing the window ends a hold but not a toggled recording", () => {
  const held = setup();
  held.keys.keydown(chord());
  held.time += 400;
  held.keys.blur();
  assert.deepEqual(held.calls, ["start", "stop"]);

  const toggled = setup();
  toggled.keys.keydown(chord());
  toggled.keys.keyup(chord());
  toggled.time += 400;
  toggled.keys.blur();
  assert.deepEqual(toggled.calls, ["start"]);
});

test("repeats of the chord are used up without effect", () => {
  const s = setup();
  s.keys.keydown(chord());
  s.time += 500;
  assert.equal(s.keys.keydown(chord({ repeat: true })), true);
  assert.deepEqual(s.calls, ["start"]);
});

test("composing input, other chords and an open layer are left alone", () => {
  const s = setup("recording");
  for (const e of [chord({ isComposing: true }), chord({ keyCode: 229 }), escape({ isComposing: true }), chord({ shiftKey: false }), chord({ altKey: true }), key("KeyC")]) {
    assert.equal(s.keys.keydown(e), false);
  }
  s.blocked = true;
  for (const e of [chord(), chord({ repeat: true }), escape()]) assert.equal(s.keys.keydown(e), false);
  assert.deepEqual(s.calls, []);
});

test("Ctrl works like Command", () => {
  const s = setup();
  assert.equal(s.keys.keydown(chord({ metaKey: false, ctrlKey: true })), true);
  assert.deepEqual(s.calls, ["start"]);
});
