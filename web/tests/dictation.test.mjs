import assert from "node:assert/strict";
import { test } from "node:test";
import { createElement } from "react";
import { renderToString } from "react-dom/server";
import { load } from "./load.mjs";

const { appended, createDictation } = await load("src/components/voice/dictation.ts");
const { pickRecorderFormat } = await load("src/components/voice/microphone.ts");
const { useVoiceRecorder } = await load("src/components/voice/useVoiceRecorder.ts");

const settle = () => new Promise((resolve) => setImmediate(resolve));
function later() {
  const l = {};
  l.promise = new Promise((resolve, reject) => { Object.assign(l, { resolve, reject }); });
  return l;
}
const sound = (text = "sound") => new Blob([text]);

/** The dictation with a microphone and a server that wait to be told what to do; a microphone is live until it stops or is called off. */
function rig(over = {}) {
  const r = { mics: [], sent: [], phases: [], written: [], told: [] };
  r.live = () => r.mics.filter((m) => m.live).length;
  r.dictation = createDictation({
    check: async () => {},
    record: (signal, onSeconds) => new Promise((resolve, reject) => {
      const audio = later();
      const mic = { live: false, stops: 0, signal, onSeconds, refuse: reject, break: audio.reject };
      mic.end = (blob = sound()) => { mic.live = false; audio.resolve(blob); };
      mic.open = async () => {
        mic.live = !signal.aborted;
        resolve({ stop: () => { mic.stops += 1; mic.end(); }, audio: audio.promise });
        await settle();
      };
      signal.addEventListener("abort", () => { mic.live = false; });
      r.mics.push(mic);
    }),
    transcribe: (audio, signal) => new Promise((resolve, reject) => { r.sent.push({ audio, signal, resolve, reject }); }),
    write: (text) => r.written.push(text),
    tell: (notice, error) => r.told.push(error ? [notice, error.message] : [notice]),
    ...over,
  }, (state) => { r.state = state; r.phases.push(state.phase); });
  r.record = async () => {
    void r.dictation.start();
    await settle();
    await r.mics.at(-1).open();
  };
  r.recordAndStop = async () => { await r.record(); r.dictation.stop(); await settle(); };
  r.answer = async (text, cloud = false) => { r.sent.at(-1).resolve({ text, cloud }); await settle(); };
  r.fail = async (message) => { r.sent.at(-1).reject(new Error(message)); await settle(); };
  return r;
}

test("a recording becomes text", async () => {
  const r = rig();
  await r.record();
  assert.equal(r.live(), 1);
  r.mics[0].onSeconds(2);
  assert.deepEqual(r.state, { phase: "recording", seconds: 2 });
  r.dictation.stop();
  await settle();
  assert.deepEqual(r.state, { phase: "transcribing", seconds: 0 });
  assert.equal(r.live(), 0);
  await r.answer(" hello ");
  assert.deepEqual([r.dictation.phase(), r.written, r.told], ["idle", ["hello"], []]);
});

test("text of a recording that something else ended says so, also after another try; the next one starts afresh", async () => {
  const written = [];
  const r = rig({ write: (text, interrupted) => written.push([text, interrupted]) });
  await r.record();
  r.dictation.interrupt();
  await settle();
  await r.fail("offline");
  r.dictation.retry();
  await r.answer("half a");
  await r.recordAndStop();
  r.dictation.interrupt();
  await r.answer("whole");
  assert.deepEqual(written, [["half a", true], ["whole", false]]);
});

test("a stop before the microphone is on takes effect as soon as it is", async () => {
  const r = rig();
  void r.dictation.start();
  await settle();
  r.dictation.stop();
  assert.equal(r.dictation.phase(), "starting");
  await r.mics[0].open();
  assert.deepEqual([r.mics[0].stops, r.live(), r.phases], [1, 0, ["starting", "transcribing"]]);
});

test("a recording that ends by itself is transcribed", async () => {
  const r = rig();
  await r.record();
  r.mics[0].end();
  await settle();
  assert.equal(r.dictation.phase(), "transcribing");
  assert.equal(r.sent.length, 1);
});

test("a cancel while the engine is checked never asks for the microphone", async () => {
  const checked = later();
  const r = rig({ check: () => checked.promise });
  void r.dictation.start();
  r.dictation.cancel();
  checked.resolve();
  await settle();
  assert.deepEqual([r.mics.length, r.dictation.phase()], [0, "idle"]);
});

test("cancelled in every phase, what arrives late is dropped and the next recording is left alone", async () => {
  const phases = {
    starting: async (r) => { void r.dictation.start(); await settle(); },
    recording: (r) => r.record(),
    transcribing: (r) => r.recordAndStop(),
    failed: async (r) => { await r.recordAndStop(); await r.fail("busy"); },
  };
  for (const [phase, reach] of Object.entries(phases)) {
    const r = rig();
    await reach(r);
    assert.equal(r.dictation.phase(), phase);
    const told = r.told.length;
    const [mic, late] = [r.mics[0], r.sent[0]];
    r.dictation.cancel();
    assert.deepEqual([r.dictation.phase(), r.live(), mic.signal.aborted], ["idle", 0, true], phase);
    if (late) assert.equal(late.signal.aborted, true);

    await r.record();
    await mic.open();
    mic.onSeconds(99);
    mic.end();
    late?.resolve({ text: "late", cloud: true });
    await settle();
    assert.deepEqual([r.state, r.written, r.told.length], [{ phase: "recording", seconds: 0 }, [], told], phase);
    r.dictation.stop();
    await settle();
    await r.answer("next");
    assert.deepEqual(r.written, ["next"], phase);
  }
});

test("a late error of a cancelled run says nothing", async () => {
  const r = rig();
  void r.dictation.start();
  await settle();
  r.dictation.cancel();
  r.mics[0].refuse(new Error("late"));
  await r.recordAndStop();
  r.dictation.cancel();
  await r.fail("late");
  assert.deepEqual([r.told, r.dictation.phase()], [[], "idle"]);
});

test("a failure keeps the same audio for another try", async () => {
  const r = rig();
  await r.recordAndStop();
  await r.fail("busy");
  assert.deepEqual([r.dictation.phase(), r.told], ["failed", [["transcribeFailed", "busy"]]]);
  void r.dictation.start();
  r.dictation.stop();
  assert.equal(r.dictation.phase(), "failed");
  r.dictation.retry();
  r.dictation.retry();
  assert.equal(r.sent.length, 2);
  await r.fail("still busy");
  r.dictation.retry();
  await r.answer("again");
  assert.equal(r.sent.length, 3);
  assert.ok(r.sent.every((s) => s.audio === r.sent[0].audio));
  assert.deepEqual([r.written, r.dictation.phase(), r.mics.length], [["again"], "idle", 1]);
  r.dictation.retry();
  assert.equal(r.sent.length, 3);
});

test("a discarded recording is gone", async () => {
  const r = rig();
  await r.recordAndStop();
  await r.fail("busy");
  r.dictation.cancel();
  r.dictation.retry();
  assert.deepEqual([r.dictation.phase(), r.sent.length], ["idle", 1]);
});

test("no engine, no microphone, a broken recording: the reason and idle again", async () => {
  const off = rig({ check: async () => { throw new Error("off"); } });
  await off.dictation.start();
  assert.deepEqual([off.told, off.mics.length, off.dictation.phase()], [[["recordFailed", "off"]], 0, "idle"]);

  const refused = rig();
  void refused.dictation.start();
  await settle();
  refused.mics[0].refuse(new Error("denied"));
  await settle();
  assert.deepEqual([refused.told, refused.dictation.phase()], [[["recordFailed", "denied"]], "idle"]);

  const broken = rig();
  await broken.record();
  broken.mics[0].break(new Error("unplugged"));
  await settle();
  assert.deepEqual([broken.told, broken.live(), broken.dictation.phase()], [[["recordFailed", "unplugged"]], 0, "idle"]);
});

test("nothing recorded, nothing understood", async () => {
  const r = rig();
  await r.record();
  r.mics[0].end(sound(""));
  await settle();
  assert.deepEqual([r.told, r.sent.length, r.dictation.phase()], [[["emptyAudio"]], 0, "idle"]);
  await r.recordAndStop();
  await r.answer("  ");
  assert.deepEqual([r.told.at(-1), r.written, r.dictation.phase()], [["emptyTranscript"], [], "idle"]);
});

test("every answer from the cloud says so", async () => {
  const r = rig();
  for (const cloud of [true, false, true]) {
    await r.recordAndStop();
    await r.answer("a", cloud);
  }
  assert.deepEqual(r.told, [["cloudFallback"], ["cloudFallback"]]);
});

test("a space only where the writing needs one", () => {
  assert.equal(appended("", "hello"), "hello");
  assert.equal(appended("see", "this"), "see this");
  assert.equal(appended("see.", "This"), "see. This");
  assert.equal(appended("see ", "this"), "see this");
  assert.equal(appended("see\n", "this"), "see\nthis");
  assert.equal(appended("see", ", then"), "see, then");
  assert.equal(appended("你好。", "今天"), "你好。今天");
  assert.equal(appended("你好", "OK"), "你好OK");
  assert.equal(appended("用 Zeno", "处理"), "用 Zeno处理");
});

test("records AAC first and plain mp4 only after webm", () => {
  const pick = (...supported) => pickRecorderFormat((mime) => supported.includes(mime));
  assert.deepEqual(pick("audio/webm", "audio/mp4", "audio/mp4;codecs=mp4a.40.2"), { mime: "audio/mp4;codecs=mp4a.40.2", contentType: "audio/mp4" });
  assert.equal(pick("audio/webm;codecs=opus", "audio/webm", "audio/ogg;codecs=opus").contentType, "audio/ogg");
  assert.equal(pick("audio/mp4", "audio/webm;codecs=opus", "audio/webm").mime, "audio/webm;codecs=opus");
  assert.equal(pick("audio/mp4").contentType, "audio/mp4");
  assert.deepEqual(pick(), { contentType: "audio/webm" });
});

/** The hook with a fake browser; `r.grant()` answers the permission prompt, `r.reply()` the transcription. */
async function browser(t, { stt = { available: true, provider: "apple" }, demo } = {}) {
  const r = { stt, streams: [], recorders: [], prompts: [], replies: [], posts: [], toasts: [], texts: [] };
  r.live = () => r.streams.filter((s) => s.live).length;
  r.grant = async () => {
    const stream = { live: true, getTracks: () => [{ stop: () => { stream.live = false; } }] };
    r.streams.push(stream);
    r.prompts.shift().resolve(stream);
    await settle();
  };
  r.reply = async (body, init) => { r.replies.shift()(Response.json(body, init)); await settle(); await settle(); };
  class FakeRecorder {
    static isTypeSupported = () => true;
    state = "inactive";
    constructor(_stream, options) { this.mimeType = options.mimeType; r.recorders.push(this); }
    start(timeslice) { this.state = "recording"; this.timeslice = timeslice; }
    stop() {
      this.state = "inactive";
      queueMicrotask(() => { this.ondataavailable({ data: sound() }); this.onstop(); });
    }
  }
  const originals = ["navigator", "MediaRecorder", "fetch"].map((name) => [name, Object.getOwnPropertyDescriptor(globalThis, name)]);
  const define = (name, value) => Object.defineProperty(globalThis, name, { value, configurable: true, writable: true });
  define("navigator", { mediaDevices: { getUserMedia: () => new Promise((resolve, reject) => { r.prompts.push({ resolve, reject }); }) } });
  define("MediaRecorder", FakeRecorder);
  define("fetch", (url, init) => {
    if (url === "/api/voice/status") return Promise.resolve(Response.json({ ok: true, demo, stt: r.stt }));
    r.posts.push({ url, body: init.body });
    return new Promise((resolve) => { r.replies.push(resolve); });
  });
  t.after(() => { for (const [name, d] of originals) { if (d) Object.defineProperty(globalThis, name, d); else delete globalThis[name]; } });
  r.store = await load("src/components/voice/voiceStore.ts");
  await r.store.ensureVoiceStatus(true);
  r.composer = (texts) => {
    let dictation;
    renderToString(createElement(() => {
      dictation = useVoiceRecorder({ onTranscribed: (text) => texts.push(text), onToast: (msg, opts) => r.toasts.push([msg, opts?.tone]) }).dictation;
      return null;
    }));
    return dictation;
  };
  r.dictation = r.composer(r.texts);
  r.record = async () => { void r.dictation.start(); await settle(); await r.grant(); };
  return r;
}

test("the browser records AAC in one-second pieces and turns the microphone off at the end", async (t) => {
  const r = await browser(t);
  await r.record();
  assert.deepEqual([r.live(), r.recorders[0].timeslice], [1, 1000]);
  r.dictation.stop();
  await settle();
  assert.equal(r.live(), 0);
  assert.equal(r.posts[0].url, "/api/voice/transcribe?mime=audio%2Fmp4");
  await r.reply({ error: "busy" }, { status: 502 });
  assert.equal(r.dictation.phase(), "failed");
  assert.equal(r.toasts[0][1], "error");
  r.dictation.retry();
  assert.equal(r.posts[1].body, r.posts[0].body);
  await r.reply({ ok: true, text: "hello", provider: "apple" });
  assert.deepEqual([r.texts, r.toasts.length], [["hello"], 1]);
});

test("a cancel at the permission prompt or while recording leaves no live microphone", async (t) => {
  const r = await browser(t);
  void r.dictation.start();
  await settle();
  r.dictation.cancel();
  await r.grant();
  assert.deepEqual([r.live(), r.recorders.length], [0, 0]);
  await r.record();
  r.dictation.cancel();
  await settle();
  assert.deepEqual([r.live(), r.recorders[0].state, r.posts.length], [0, "inactive", 0]);
});

test("dictation in a second box ends the first one, whose text still goes in its own box", async (t) => {
  const r = await browser(t);
  await r.record();
  const texts = [];
  const second = r.composer(texts);
  void second.start();
  await settle();
  await r.grant();
  assert.deepEqual([r.dictation.phase(), second.phase(), r.live()], ["transcribing", "recording", 1]);
  await r.reply({ ok: true, text: "first", provider: "apple" });
  second.stop();
  await settle();
  await r.reply({ ok: true, text: "second", provider: "apple" });
  assert.deepEqual([r.texts, texts, r.live()], [["first"], ["second"], 0]);
});

test("the limits end a recording by themselves", async (t) => {
  const { VOICE_MAX_AUDIO_BYTES } = await load("src/components/voice/voiceApi.ts");
  const r = await browser(t);
  await r.record();
  r.recorders[0].ondataavailable({ data: new Blob([new Uint8Array(VOICE_MAX_AUDIO_BYTES * 0.97)]) });
  await settle();
  assert.deepEqual([r.dictation.phase(), r.live()], ["transcribing", 0]);
  r.dictation.cancel();

  const now = Date.now();
  t.mock.method(Date, "now", () => now);
  await r.record();
  Date.now.mock.mockImplementation(() => now + 299_000);
  r.recorders[1].ondataavailable({ data: sound() });
  assert.equal(r.recorders[1].state, "recording");
  Date.now.mock.mockImplementation(() => now + 300_000);
  r.recorders[1].ondataavailable({ data: sound() });
  await settle();
  assert.deepEqual([r.dictation.phase(), r.live()], ["transcribing", 0]);
});

test("errors of the browser are named and leave no live microphone", async (t) => {
  const { default: messages } = await load("src/i18n/zh-CN/ask.ts");
  const { default: english } = await load("src/i18n/en/ask.ts");
  const r = await browser(t);
  const isText = (key) => assert.ok([messages.voice[key], english.voice[key]].includes(r.toasts.at(-1)[0]), r.toasts.at(-1)[0]);
  for (const [name, key] of [["NotAllowedError", "permissionDenied"], ["NotFoundError", "noMicrophone"]]) {
    void r.dictation.start();
    await settle();
    r.prompts.shift().reject(new DOMException("no", name));
    await settle();
    isText(key);
  }
  await r.record();
  r.recorders[0].onerror();
  await settle();
  isText("recordFailed");
  assert.deepEqual([r.live(), r.dictation.phase()], [0, "idle"]);
});

test("without dictation the start says why, and asks again the next time", async (t) => {
  const r = await browser(t, { stt: { available: false, provider: "apple", reason: "off" } });
  await r.dictation.start();
  assert.deepEqual([r.toasts, r.prompts.length], [[["off", "error"]], 0]);
  r.stt = { available: true, provider: "apple" };
  await r.record();
  assert.equal(r.dictation.phase(), "recording");
  r.dictation.cancel();
});

test("an answer from another engine than the status names reads the status again, a one-time fallback does not", async (t) => {
  const r = await browser(t, { stt: { available: true, provider: "gemini-api" } });
  const dictate = async (reply) => { await r.record(); r.dictation.stop(); await settle(); await r.reply({ ok: true, text: "a", ...reply }); };
  r.stt = { available: true, provider: "apple" };
  await dictate({ provider: "gemini-api", cloud_fallback: true });
  assert.equal(r.store.getVoiceState().status.stt.provider, "gemini-api");
  await dictate({ provider: "apple" });
  assert.equal(r.store.getVoiceState().status.stt.provider, "apple");
});

/** What the microphone's place shows for an answer of `/api/voice/status`, and whether the keys do anything there. */
async function offered(t, stt, over = {}) {
  await browser(t, { stt, ...over });
  const { SessionDictation } = await load("src/components/voice/VoiceControls.tsx");
  const { TooltipProvider } = await load("src/components/ui/index.ts");
  const { bindDictationKeys } = await load("src/components/voice/dictationShortcut.ts");
  const { getShortcutItems } = await load("src/utils/shortcuts.ts");
  const { getVoiceState, isDictationOffered } = await load("src/components/voice/voiceStore.ts");
  const listeners = {};
  const originals = ["window", "document"].map((name) => [name, Object.getOwnPropertyDescriptor(globalThis, name)]);
  Object.defineProperty(globalThis, "window", { configurable: true, value: { addEventListener: (name, fn) => { listeners[name] = fn; }, removeEventListener() {} } });
  Object.defineProperty(globalThis, "document", { configurable: true, value: { querySelectorAll: () => [] } });
  let starts = 0;
  let used = 0;
  let html = "";
  try {
    html = renderToString(createElement(TooltipProvider, null, createElement(SessionDictation, { setText() {}, onFocusInput() {}, onToast() {} })));
    bindDictationKeys({ getClientRects: () => [{}] }, { phase: () => "idle", start: () => { starts += 1; }, stop() {}, cancel() {} });
    listeners.keydown({ code: "KeyD", key: "d", metaKey: true, ctrlKey: false, shiftKey: true, altKey: false, keyCode: 68, repeat: false, preventDefault: () => { used += 1; }, stopImmediatePropagation() {} });
  } finally {
    for (const [name, d] of originals) { if (d) Object.defineProperty(globalThis, name, d); else delete globalThis[name]; }
  }
  const listed = getShortcutItems(true, false, isDictationOffered(getVoiceState().status)).some((i) => i.desc === "dictation");
  return { button: html.includes("<button"), empty: html === '<div class="hidden"></div>', keys: starts === 1 && used === 1, untouched: starts === 0 && used === 0, listed };
}
const SHOWN = { button: true, empty: false, keys: true, untouched: false, listed: true };
const ABSENT = { button: false, empty: true, keys: false, untouched: true, listed: false };

test("with an engine there are the microphone and its shortcut", async (t) => {
  for (const provider of ["apple", "gemini-api"]) assert.deepEqual(await offered(t, { available: true, provider }), SHOWN, provider);
});

test("without any engine, and in demo mode, there is neither", async (t) => {
  assert.deepEqual(await offered(t, { available: false, provider: "gemini-api", reason_code: "cli_not_found", reason: "no CLI" }), ABSENT);
  assert.deepEqual(await offered(t, { available: false, provider: "gemini-api", reason_code: "demo_mode", reason: "demo" }, { demo: true }), ABSENT);
});

test("an engine that is there but cannot be used stays visible", async (t) => {
  for (const reason_code of ["not_authenticated", "timeout", "cli_error"]) {
    assert.deepEqual(await offered(t, { available: false, provider: "gemini-api", reason_code, reason: "why" }), SHOWN, reason_code);
  }
});

test("until the status is known, or when it cannot be read, there is nothing, and the next one asks again", async (t) => {
  const { getVoiceState, isDictationOffered, ensureVoiceStatus } = await load("src/components/voice/voiceStore.ts?fresh");
  assert.equal(getVoiceState().status, null);
  assert.equal(isDictationOffered(null), false);
  const { fetch } = globalThis;
  t.after(() => { globalThis.fetch = fetch; });
  let asked = 0;
  globalThis.fetch = async () => { asked += 1; throw new Error("offline"); };
  assert.equal(await ensureVoiceStatus(), null);
  globalThis.fetch = async () => { asked += 1; return Response.json({ ok: true, stt: { available: true, provider: "apple" } }); };
  assert.equal(isDictationOffered(await ensureVoiceStatus()), true);
  await ensureVoiceStatus();
  assert.equal(asked, 2);
});
