import assert from "node:assert/strict";
import { test } from "node:test";
import { Dictation, HOLD_MS, MAX_MS, appended, type DictationWire, type Heard, type Take } from "./dictation.ts";

const tick = async () => {
  for (let i = 0; i < 20; i++) await Promise.resolve();
};
function later<T>() {
  let resolve: (value: T) => void = () => {};
  let reject: () => void = () => {};
  const promise = new Promise<T>((yes, no) => {
    resolve = yes;
    reject = () => no(new Error("no"));
  });
  return { promise, resolve, reject };
}

/** A phone whose microphone, computer and clock wait to be told what to do. */
function rig(over: Partial<DictationWire> = {}) {
  const log = { live: 0, takes: 0, sent: [] as string[], gone: [] as string[], written: [] as string[] };
  const starts: ReturnType<typeof later<void>>[] = [];
  const answers: ReturnType<typeof later<Heard>>[] = [];
  const timers = new Set<{ at: number; run: () => void }>();
  let clock = 0;
  const wire: DictationWire = {
    allowed: async () => true,
    ask: async () => true,
    record: async (): Promise<Take> => {
      const start = later<void>();
      starts.push(start);
      await start.promise;
      const file = `take${++log.takes}`;
      log.live++;
      return {
        stop: async () => {
          log.live--;
          return file;
        },
      };
    },
    transcribe: (file) => {
      log.sent.push(file);
      const answer = later<Heard>();
      answers.push(answer);
      return answer.promise;
    },
    discard: (file) => log.gone.push(file),
    write: (text) => log.written.push(text),
    now: () => clock,
    later: (ms, run) => {
      const timer = { at: clock + ms, run };
      timers.add(timer);
      return () => timers.delete(timer);
    },
    ...over,
  };
  const dictation = new Dictation(wire, () => {});
  const pass = async (ms: number) => {
    clock += ms;
    for (const timer of [...timers]) {
      if (timer.at > clock || !timers.delete(timer)) continue;
      timer.run();
    }
    await tick();
  };
  /** Down on the button, with the microphone on. */
  const record = async () => {
    dictation.press(clock);
    await tick();
    starts.at(-1)?.resolve();
    await tick();
  };
  const answer = async (heard: Heard) => {
    answers.at(-1)?.resolve(heard);
    await tick();
  };
  return { dictation, log, starts, answers, pass, record, answer, now: () => clock };
}
const said = (text: string, cloud = false): Heard => ({ text, cloud });

test("holding records, letting go transcribes", async () => {
  const r = rig();
  await r.record();
  assert.equal(r.dictation.state.phase, "recording");
  await r.pass(2000);
  r.dictation.release(r.now());
  await tick();
  assert.equal(r.dictation.state.phase, "reading");
  assert.equal(r.log.live, 0);
  await r.answer(said(" hello "));
  assert.deepEqual(r.log, { live: 0, takes: 1, sent: ["take1"], gone: ["take1"], written: ["hello"] });
  assert.deepEqual([r.dictation.state.phase, r.dictation.state.hint], ["idle", null]);
});

test("a tap keeps recording until the next one, and that one does not start another", async () => {
  const r = rig();
  await r.record();
  r.dictation.release(HOLD_MS - 1);
  await r.pass(3000);
  assert.equal(r.dictation.state.phase, "recording");
  r.dictation.press(3000);
  r.dictation.release(9000);
  await tick();
  assert.equal(r.dictation.state.phase, "reading");
  await r.answer(said("a"));
  assert.deepEqual(r.log.written, ["a"]);
  assert.equal(r.log.takes, 1);
});

test("the screen reader's tap toggles", async () => {
  const r = rig();
  r.dictation.toggle();
  await tick();
  r.starts[0]?.resolve();
  await tick();
  await r.pass(1000);
  assert.equal(r.dictation.state.phase, "recording");
  r.dictation.toggle();
  await tick();
  assert.equal(r.dictation.state.phase, "reading");
});

test("let go while the microphone still starts", async () => {
  const r = rig();
  r.dictation.press(0);
  await tick();
  r.dictation.release(HOLD_MS);
  assert.equal(r.dictation.state.phase, "starting");
  r.starts[0]?.resolve();
  await tick();
  // Nothing was recorded, so nothing is sent.
  assert.deepEqual(r.log, { live: 0, takes: 1, sent: [], gone: ["take1"], written: [] });
  assert.equal(r.dictation.state.hint, "unheard");
});

test("cancelled while it still starts, also with the next one already waiting", async () => {
  const r = rig();
  r.dictation.press(0);
  await tick();
  r.dictation.cancel();
  assert.equal(r.dictation.state.phase, "idle");
  r.dictation.press(10);
  await tick();
  r.starts[0]?.resolve();
  await tick();
  assert.deepEqual([r.log.live, r.log.gone, r.dictation.state.phase], [0, ["take1"], "starting"]);
  r.starts[1]?.resolve();
  await tick();
  assert.deepEqual([r.log.live, r.dictation.state.phase], [1, "recording"]);
});

test("dragged away and let go drops it, brought back does not", async () => {
  const r = rig();
  await r.record();
  r.dictation.move(true);
  assert.equal(r.dictation.state.away, true);
  r.dictation.move(false);
  r.dictation.move(true);
  await r.pass(1000);
  r.dictation.release(r.now());
  await tick();
  assert.deepEqual(r.log, { live: 0, takes: 1, sent: [], gone: ["take1"], written: [] });
  assert.equal(r.dictation.state.phase, "idle");

  await r.record();
  r.dictation.move(true);
  r.dictation.move(false);
  await r.pass(1000);
  r.dictation.release(r.now());
  await tick();
  assert.deepEqual(r.log.sent, ["take2"]);
});

test("dragged away before the microphone is on", async () => {
  const r = rig();
  r.dictation.press(0);
  await tick();
  r.dictation.move(true);
  r.starts[0]?.resolve();
  await tick();
  assert.equal(r.dictation.state.away, true);
  r.dictation.release(100);
  await tick();
  assert.deepEqual([r.log.live, r.log.sent, r.dictation.state.phase], [0, [], "idle"]);
});

test("a failure keeps the recording for another try", async () => {
  const r = rig();
  await r.record();
  await r.pass(1000);
  r.dictation.finish();
  await tick();
  await r.answer({ failed: "busy" });
  assert.deepEqual([r.dictation.state.phase, r.dictation.state.detail, r.log.gone], ["failed", "busy", []]);
  // The button does nothing until this is settled.
  r.dictation.press(0);
  assert.equal(r.dictation.state.phase, "failed");
  r.dictation.retry();
  r.dictation.retry();
  r.answers.at(-1)?.reject();
  await tick();
  assert.equal(r.dictation.state.phase, "failed");
  r.dictation.retry();
  await r.answer(said("again", true));
  assert.deepEqual(r.log.sent, ["take1", "take1", "take1"]);
  assert.deepEqual([r.log.gone, r.log.written, r.dictation.state.hint], [["take1"], ["again"], "cloud"]);

  await r.record();
  await r.pass(1000);
  r.dictation.finish();
  await tick();
  await r.answer({ failed: "" });
  r.dictation.cancel();
  assert.deepEqual([r.dictation.state.phase, r.log.gone], ["idle", ["take1", "take2"]]);
});

test("an answer after cancelling is ignored, also with another recording running", async () => {
  const r = rig();
  await r.record();
  await r.pass(1000);
  r.dictation.finish();
  await tick();
  r.dictation.cancel();
  assert.deepEqual(r.log.gone, ["take1"]);
  await r.record();
  r.answers[0]?.resolve(said("late"));
  await tick();
  assert.deepEqual([r.log.written, r.log.gone, r.dictation.state.phase], [[], ["take1"], "recording"]);
});

test("nothing understood", async () => {
  const r = rig();
  await r.record();
  await r.pass(1000);
  r.dictation.finish();
  await tick();
  await r.answer(said("  "));
  assert.deepEqual([r.log.written, r.log.gone, r.dictation.state.hint], [[], ["take1"], "unheard"]);
  await r.pass(5000);
  assert.equal(r.dictation.state.hint, null);
});

test("leaving the app while the microphone still starts drops it", async () => {
  const r = rig();
  r.dictation.press(0);
  await tick();
  r.dictation.hide();
  r.starts.at(-1)?.resolve();
  await tick();
  assert.deepEqual(r.log, { live: 0, takes: 1, sent: [], gone: ["take1"], written: [] });
  assert.equal(r.dictation.state.phase, "idle");
});

test("leaving the app ends a recording and transcribes it", async () => {
  const r = rig();
  await r.record();
  await r.pass(1000);
  r.dictation.hide();
  // The app and the screen may both say so, and the finger still comes up.
  r.dictation.hide();
  r.dictation.release(r.now());
  await tick();
  assert.deepEqual([r.log.live, r.log.sent, r.dictation.state.phase], [0, ["take1"], "reading"]);
  r.dictation.hide();
  await r.answer(said("kept"));
  assert.deepEqual([r.log.written, r.log.gone, r.dictation.state.phase], [["kept"], ["take1"], "idle"]);
});

test("leaving the app with the finger already away drops the recording", async () => {
  const r = rig();
  await r.record();
  await r.pass(1000);
  r.dictation.move(true);
  r.dictation.hide();
  await tick();
  assert.deepEqual([r.log.live, r.log.sent, r.log.gone, r.dictation.state.phase], [0, [], ["take1"], "idle"]);
});

test("a recording that ended with the app and could not be read waits for another try", async () => {
  const r = rig();
  await r.record();
  await r.pass(1000);
  r.dictation.hide();
  await tick();
  await r.answer({ failed: "" });
  r.dictation.hide();
  assert.deepEqual([r.dictation.state.phase, r.log.gone], ["failed", []]);
  r.dictation.retry();
  await r.answer(said("kept"));
  assert.deepEqual([r.log.written, r.log.gone], [["kept"], ["take1"]]);
});

test("the text is in the input before the dictation counts as over", async () => {
  const phases: string[] = [];
  const r = rig({ write: () => phases.push(r.dictation.state.phase) });
  await r.record();
  await r.pass(1000);
  r.dictation.finish();
  await tick();
  await r.answer(said("a"));
  assert.deepEqual([phases, r.dictation.state.phase], [["reading"], "idle"]);
});

test("the permission dialog hides the app and takes the finger, and recording waits for the next press", async () => {
  let isAllowed = false;
  const answer = later<boolean>();
  const r = rig({ allowed: async () => isAllowed, ask: () => answer.promise });
  r.dictation.press(0);
  await tick();
  assert.equal(r.dictation.state.phase, "asking");
  r.dictation.hide();
  r.dictation.move(true);
  r.dictation.release(5000);
  assert.equal(r.dictation.state.phase, "asking");
  isAllowed = true;
  answer.resolve(true);
  await tick();
  assert.deepEqual([r.dictation.state.phase, r.dictation.state.hint, r.starts.length], ["idle", "again", 0]);
  await r.record();
  assert.deepEqual([r.dictation.state.phase, r.dictation.state.hint], ["recording", null]);
});

test("no permission, no microphone", async () => {
  const denied = rig({ allowed: async () => false, ask: async () => false });
  denied.dictation.press(0);
  await denied.pass(60_000);
  assert.deepEqual([denied.dictation.state.phase, denied.dictation.state.hint], ["idle", "denied"]);
  const r = rig();
  r.dictation.press(0);
  await tick();
  r.starts[0]?.reject();
  await tick();
  assert.deepEqual([r.dictation.state.phase, r.dictation.state.hint], ["idle", "noMicrophone"]);
});

test("closing the screen turns the microphone off and deletes what is left", async () => {
  const r = rig();
  await r.record();
  r.dictation.leave();
  await tick();
  assert.deepEqual([r.log.live, r.log.gone], [0, ["take1"]]);
  await r.record();
  await r.pass(1000);
  r.dictation.finish();
  r.dictation.leave();
  await tick();
  assert.deepEqual([r.log.live, r.log.gone, r.log.sent], [0, ["take1", "take2"], []]);
});

test("the longest recording is transcribed by itself", async () => {
  const r = rig();
  await r.record();
  r.dictation.release(100);
  await r.pass(MAX_MS - 1);
  assert.equal(r.dictation.state.phase, "recording");
  await r.pass(1);
  assert.deepEqual([r.dictation.state.phase, r.log.sent], ["reading", ["take1"]]);
});

test("a space only where the writing needs one", () => {
  assert.equal(appended("", "hello"), "hello");
  assert.equal(appended("see", "this"), "see this");
  assert.equal(appended("see ", "this"), "see this");
  assert.equal(appended("see\n", "this"), "see\nthis");
  assert.equal(appended("see", ", then"), "see, then");
  assert.equal(appended("你好", "世界"), "你好世界");
  assert.equal(appended("你好。", "OK"), "你好。OK");
  assert.equal(appended("用 Zeno", "处理"), "用 Zeno处理");
});
