/// <reference types="node" />
import assert from "node:assert/strict";
import { test } from "node:test";
import type { Attachment } from "./files.ts";
import { parseCard, type Json } from "./model.ts";
import type { Reply } from "./results.ts";
import { Talk, scopeOf, type SeenTalk, type TalkTask, type Unanswered } from "./talk.ts";

const tick = () => new Promise<void>((done) => setImmediate(done));
const settle = async () => {
  for (let i = 0; i < 20; i++) await tick();
};

interface Sent {
  path: string;
  body: Json;
  sendId: string | undefined;
}
/** A computer with one session. `answers`: for the next POSTs, `undefined` once used up. */
function setup(todoId: string | null = "t_1") {
  const computer = {
    state: "completed",
    messages: [] as Json[],
    events: [] as Json[],
    session: "rs-1",
    queue: { items: [], paused: false } as Json,
    down: false,
    answers: [] as Reply[],
  };
  const gets: string[] = [];
  const posts: Sent[] = [];
  const waits: { ms: number; go: () => void }[] = [];
  const log = { taken: [] as string[], given: [] as string[], cards: [] as string[] };
  let ids = 0;
  const task: TalkTask = { domain: "work", id: "p_1", todoId, prompt: "Task" };
  const unanswered: Unanswered = { last: null };
  const make = (seen?: SeenTalk) =>
    new Talk(
      task,
      {
        get: async (path) => {
          gets.push(path);
          if (computer.down) return null;
          if (path.startsWith("/api/sessions/queue")) return { status: 200, body: { queue: computer.queue } };
          const after = Number(/after_seq=(\d+)/.exec(path)?.[1]);
          return {
            status: 200,
            body: {
              session_id: computer.session,
              events: computer.events.filter((e) => Number(e.seq) > after),
              snapshot: { state: computer.state, messages: [...computer.messages] },
            },
          };
        },
        post: async (path, body, _slow, sendId) => {
          posts.push({ path, body, sendId });
          return computer.answers.length ? (computer.answers.shift() ?? null) : { status: 200, body: { ok: true } };
        },
        wait: (ms) => new Promise((go) => waits.push({ ms, go })),
        newId: () => `id-${++ids}`,
      },
      {
        show: () => {},
        taken: (text, files) => log.taken.push(said(text, files)),
        give: (text, files) => log.given.push(said(text, files)),
        card: (card) => log.cards.push(card.id),
      },
      unanswered,
      seen,
    );
  return { computer, gets, posts, waits, log, make, talk: make() };
}
/** A message in the log: its text, then the ids of its files. */
const said = (value: string, files: Attachment[]): string => [value, ...files.map((f) => f.id)].join("|");
const PHOTO: Attachment = { id: "1.jpg", name: "photo.jpg", size: 3, kind: "image" };
const NOTES: Attachment = { id: "2.md", name: "notes.md", size: 3, kind: "file", session: "s_1" };
const text = (seq: number, value: string, turn = 1): Json => ({ seq, turn, kind: "text", text: value });

test("reads on while running, asks only for what is new, and looks once more after the end", async () => {
  const { computer, gets, waits, talk } = setup(null);
  computer.state = "running";
  computer.events = [text(1, "One")];
  talk.watch(true);
  await settle();
  assert.equal(talk.state.lines.at(-1)?.message.text, "One");
  computer.events.push(text(2, "Two"));
  waits.at(-1)?.go();
  await settle();
  assert.match(gets.at(-1) ?? "", /after_seq=1&/);
  assert.equal(talk.state.lines.at(-1)?.message.text, "One\nTwo");
  computer.state = "completed";
  for (let i = 0; i < 2; i++) {
    waits.at(-1)?.go();
    await settle();
  }
  assert.deepEqual(waits.map((w) => w.ms), [2000, 2000, 2000, 15_000]);
  talk.close();
});

test("without an answer it waits longer and keeps what is shown", async () => {
  const { computer, waits, talk } = setup();
  computer.events = [text(1, "One")];
  talk.watch(true);
  await settle();
  computer.down = true;
  for (let i = 0; i < 3; i++) {
    waits.at(-1)?.go();
    await settle();
  }
  assert.deepEqual(waits.map((w) => w.ms), [15_000, 2000, 4000, 8000]);
  assert.deepEqual([talk.state.failures, talk.state.lines.length], [3, 1]);
  computer.down = false;
  talk.refresh();
  await settle();
  assert.equal(talk.state.failures, 0);
  talk.close();
});

test("out of view it does not read", async () => {
  const { gets, waits, talk } = setup();
  talk.watch(true);
  await settle();
  talk.watch(false);
  await settle();
  const before = gets.length;
  waits.forEach((w) => w.go());
  await settle();
  assert.equal(gets.length, before);
  talk.watch(true);
  await settle();
  assert.ok(gets.length > before);
  talk.close();
});

test("a new session behind the card is read from its start", async () => {
  const { computer, talk } = setup();
  computer.events = [text(40, "Old")];
  talk.watch(true);
  await settle();
  Object.assign(computer, { session: "rs-2", events: [text(1, "New")] });
  talk.refresh();
  await settle();
  assert.equal(talk.state.lines.at(-1)?.message.text, "New");
  talk.close();
});

test("a to-do's message goes through the to-do and may wait in line", async () => {
  const { computer, posts, log, talk } = setup();
  const queue = { items: [{ id: "qt_1", text: "and this" }], paused: false };
  computer.answers = [{ status: 200, body: { ok: true, mode: "queued", queue, proposal: null } }];
  await talk.send(" and this ", null);
  assert.deepEqual(posts, [
    {
      path: "/api/sessions/send",
      body: { domain: "work", todo_id: "t_1", message: "and this" },
      sendId: "id-1",
    },
  ]);
  assert.deepEqual([log.taken, talk.state.queue.items.length, talk.state.sent], [["and this"], 1, 1]);
  computer.answers = [{ status: 200, body: { ok: true, mode: "started", proposal: { id: "p_2" } } }];
  await talk.send("go", null);
  assert.deepEqual(log.cards, ["p_2"]);
});

test("a session is named by its to-do or, without one, by itself, never by both", () => {
  assert.deepEqual(scopeOf({ domain: "work", id: "p_1", todoId: "t_1" }), { domain: "work", todo_id: "t_1" });
  assert.deepEqual(scopeOf({ domain: "work", id: "p_1", todoId: null }), { domain: "work", proposal_id: "p_1" });
});

test("without a to-do, or when it is gone, the session gets the message itself", async () => {
  const own = { domain: "work", proposal_id: "p_1", message: "more" };
  const alone = setup(null);
  const queue = { items: [{ id: "qt_1", text: "more" }] };
  alone.computer.answers = [{ status: 200, body: { ok: true, mode: "queued", queue } }];
  await alone.talk.send("more", null);
  assert.deepEqual(alone.posts.map((p) => [p.path, p.body]), [["/api/sessions/send", own]]);
  assert.equal(alone.talk.state.queue.items.length, 1);
  await alone.talk.removeQueued("qt_1", false);
  await alone.talk.resumeQueue();
  assert.deepEqual(alone.posts.slice(1).map((p) => p.body), [
    { domain: "work", proposal_id: "p_1", id: "qt_1" },
    { domain: "work", proposal_id: "p_1" },
  ]);
  const gone = setup();
  gone.computer.answers = [{ status: 404, body: {} }];
  await gone.talk.send("more", null);
  assert.deepEqual(gone.posts.map((p) => [p.path, p.body, p.sendId]), [
    ["/api/sessions/send", { domain: "work", todo_id: "t_1", message: "more" }, "id-1"],
    ["/api/sessions/send", own, "id-1"],
  ]);
  assert.match(gone.gets.at(-1) ?? "", /^\/api\/sessions\/queue\?domain=work&proposal_id=p_1$/);
  assert.deepEqual(gone.log.taken, ["more"]);
});

test("a chosen model goes out once; the session itself takes it only from its own program", async () => {
  const card = parseCard({ id: "p_1", receipt: { runner_id: "claude", provider: "claude", model: "opus" } });
  assert.ok(card?.engine);
  const low = { ...card.engine, effortId: "effort", effort: "low" };
  const { posts, computer, talk } = setup();
  computer.answers = [{ status: 500, body: {} }];
  talk.pickModel(low);
  await talk.send("a", card);
  assert.equal(talk.state.picked, low);
  await talk.send("a", card);
  assert.equal(talk.state.picked, undefined);
  await talk.send("b", card);
  assert.deepEqual(posts.map((p) => [p.body.runner_id, p.body.model_options]), [
    ["claude", { effort: "low" }],
    ["claude", { effort: "low" }],
    [undefined, undefined],
  ]);
  talk.pickModel(null);
  await talk.send("c", card);
  talk.pickModel(null);
  await talk.send("d", null);
  assert.deepEqual(posts.slice(-2).map((p) => p.body.follow_default), [true, undefined]);

  const alone = setup(null);
  for (const pick of [low, { ...low, runnerId: "agy", provider: "agy" }]) {
    alone.talk.pickModel(pick);
    await alone.talk.send("a", card);
  }
  assert.deepEqual(alone.posts.map((p) => [p.body.provider, "runner_id" in p.body]), [["claude", false], [undefined, false]]);
});

test("no answer: the text stays and goes out again with the same id, also from a new screen", async () => {
  const { computer, posts, log, talk, make } = setup();
  computer.answers = [null, { status: 409, body: { ok: false, code: "already_sent" } }];
  await talk.send("hello", null);
  assert.deepEqual([talk.state.notice, log.taken, log.given], ["unsure", [], ["hello"]]);
  talk.close();
  const again = make();
  await again.send("hello", null);
  assert.deepEqual(posts.map((p) => p.sendId), ["id-1", "id-1"]);
  assert.deepEqual([again.state.notice, log.taken], [null, ["hello"]]);
  await again.send("hello", null);
  assert.equal(posts.at(-1)?.sendId, "id-2");
});

test("a message without an answer that did arrive leaves the input", async () => {
  const { computer, log, talk } = setup();
  computer.answers = [null];
  computer.messages = [{ role: "user", turn: 1, text: "hello" }];
  talk.refresh();
  await settle();
  await talk.send("hello", null);
  await settle();
  assert.equal(talk.state.notice, "unsure");
  computer.messages.push({ role: "user", turn: 2, text: "hello" });
  talk.refresh();
  await settle();
  assert.deepEqual([talk.state.notice, log.taken], [null, ["hello"]]);
});

test("a refusal keeps the text, says why, and is a new message next time", async () => {
  const cases: [Reply, string, string][] = [
    [{ status: 403, body: {} }, "notAllowed", ""],
    [{ status: 409, body: { code: "queue_full" } }, "queueFull", ""],
    [{ status: 400, body: { error: "busy" } }, "failed", "busy"],
    [{ status: 200, body: { ok: false, error: "no runner" } }, "failed", "no runner"],
  ];
  for (const [answer, notice, detail] of cases) {
    const { computer, posts, log, talk } = setup();
    computer.answers = [answer];
    await talk.send("x", null);
    assert.deepEqual([talk.state.notice, talk.state.detail, log.taken, log.given], [notice, detail, [], ["x"]]);
    await talk.send("x", null);
    assert.deepEqual(posts.map((p) => p.sendId), ["id-1", "id-2"]);
  }
});

test("stopping says so only when it is still running", async () => {
  const { computer, talk } = setup();
  computer.state = "running";
  computer.answers = [{ status: 400, body: { error: "initializing" } }, null];
  await talk.stop();
  assert.deepEqual([talk.state.notice, talk.state.detail, talk.state.stopping], ["stopFailed", "initializing", false]);
  computer.state = "cancelled";
  await talk.stop();
  assert.equal(talk.state.notice, null);
});

test("taking back a message in line never loses it", async () => {
  const { computer, log, talk } = setup();
  const full = { items: [{ id: "qt_1", text: "later" }], paused: true, pause_reason: "cancelled" };
  const load = async () => {
    computer.queue = full;
    await talk.stop();
  };
  await load();
  assert.equal(talk.state.queue.reason, "cancelled");
  computer.answers = [null];
  await talk.removeQueued("qt_1", true);
  assert.deepEqual(log.given, []);
  computer.answers = [null];
  computer.queue = { items: [] };
  await talk.removeQueued("qt_1", true);
  assert.deepEqual(log.given, ["later"]);
  await load();
  computer.answers = [{ status: 404, body: { code: "not_found" } }];
  computer.queue = { items: [] };
  await talk.removeQueued("qt_1", true);
  assert.deepEqual(log.given, ["later"], "it was sent already");
});

test("a task opened again shows what it had and reads only what is new", async () => {
  const { computer, gets, talk, make } = setup(null);
  computer.events = [text(1, "One")];
  talk.watch(true);
  await settle();
  const seen = talk.seen();
  talk.close();
  assert.ok(seen);
  const again = make(seen);
  assert.equal(again.state.lines.at(-1)?.message.text, "One");
  computer.events.push(text(2, "Two"));
  again.watch(true);
  await settle();
  assert.match(gets.at(-1) ?? "", /after_seq=1&/);
  assert.equal(again.state.lines.at(-1)?.message.text, "One\nTwo");
  again.close();
});

test("while running, steerable sessions send steer: true and guard steering queue items", async () => {
  const claude = parseCard({ id: "p_1", session_active: true, receipt: { runner_id: "claude", provider: "claude", model: "opus" } });
  const agy = parseCard({ id: "p_1", session_active: true, receipt: { runner_id: "agy", provider: "agy", model: "gemini" } });
  assert.ok(claude && agy);

  const { computer, posts, log, talk } = setup();
  computer.state = "running";
  talk.refresh();
  await settle();

  // Steerable runner sends steer: true and keeps steering item read-only.
  computer.answers = [{
    status: 200,
    body: { ok: true, mode: "steered", steer_refused: null, queue: { items: [{ id: "qt_s", text: "按月列出", steering: true }], paused: false } },
  }];
  await talk.send("按月列出", claude);
  assert.equal(posts.at(-1)?.body.steer, true);
  assert.equal(talk.state.notice, null);
  assert.equal(talk.state.queue.items[0]?.steering, true);
  const postsBefore = posts.length;
  await talk.removeQueued("qt_s", true);
  assert.equal(posts.length, postsBefore, "steering item skips remove request");
  assert.deepEqual(log.given, []);

  // Known non-steerable runner queues directly without sending steer: true.
  await talk.send("下一条", agy);
  assert.equal("steer" in (posts.at(-1)?.body ?? {}), false);

  // Suggestions never send steer: true.
  await talk.send("继续", claude, [], true);
  assert.equal(posts.at(-1)?.body.suggestion, true);
  assert.equal("steer" in (posts.at(-1)?.body ?? {}), false);

  // Race: removing an item that started steering meanwhile syncs the 409 queue without giving text back.
  computer.queue = { items: [{ id: "qt_r", text: "race", steering: false }], paused: false };
  await talk.stop();
  computer.answers = [{
    status: 409,
    body: { ok: false, code: "steering", queue: { items: [{ id: "qt_r", text: "race", steering: true }], paused: false } },
  }];
  await talk.removeQueued("qt_r", true);
  assert.equal(talk.state.queue.items[0]?.steering, true);
  assert.deepEqual(log.given, []);
});

test("steer_refused maps to notices, clears once the turn ends, and settles doubt for steered turns", async () => {
  const claude = parseCard({ id: "p_1", session_active: true, receipt: { runner_id: "claude", provider: "claude", model: "opus" } });
  assert.ok(claude);

  const cases: [string, string][] = [
    ["release", "steerRelease"],
    ["new_settings", "steerSettings"],
    ["unsupported", "steerQueued"],
  ];
  for (const [refused, want] of cases) {
    const { computer, log, talk } = setup();
    computer.state = "running";
    talk.refresh();
    await settle();
    computer.answers = [{
      status: 200,
      body: { ok: true, mode: "queued", steer_refused: refused, queue: { items: [{ id: "qt_1", text: "msg" }], paused: false } },
    }];
    await talk.send("msg", claude);
    assert.deepEqual([talk.state.notice, log.taken], [want, ["msg"]], refused);
    computer.state = "completed";
    talk.refresh();
    await settle();
    assert.equal(talk.state.notice, null, `clears ${want} when turn finishes`);
  }

  // A steered message that lost its HTTP reply settles once it shows up in the same turn's `said`.
  const { computer, log, talk } = setup();
  computer.state = "running";
  computer.messages = [{ role: "user", turn: 1, text: "start" }];
  talk.refresh();
  await settle();
  computer.answers = [null];
  await talk.send("add this", claude);
  assert.equal(talk.state.notice, "unsure");
  computer.messages.push({ role: "user", turn: 1, text: "add this", steer: true });
  talk.refresh();
  await settle();
  assert.deepEqual([talk.state.notice, log.taken], [null, ["add this"]]);
});

test("files go out by name of their chat, with or without a text, and never into a running turn", async () => {
  const { computer, posts, talk } = setup();
  computer.state = "running";
  talk.refresh();
  await settle();
  const claude = parseCard({ id: "p_1", kind: "task_session", domain: "work", status: "executing", runner_id: "claude" });
  const sending = talk.send(" look ", claude, [PHOTO, NOTES]);
  assert.deepEqual(talk.state.outgoing, { text: "look", files: [PHOTO, NOTES] });
  await sending;
  const extra_inputs = [
    { session: "main", id: "1.jpg" },
    { session: "s_1", id: "2.md" },
  ];
  assert.deepEqual(posts.at(-1)?.body, { domain: "work", todo_id: "t_1", message: "look", extra_inputs });
  await talk.send("", claude, [PHOTO]);
  assert.deepEqual([posts.length, posts.at(-1)?.body.message], [2, ""]);
  await talk.send("", claude);
  assert.equal(posts.length, 2);
});

test("without an answer the files stay with the text, and other files make another message", async () => {
  const { computer, posts, log, talk } = setup();
  computer.answers = [null, null, null];
  await talk.send("look", null, [PHOTO]);
  await talk.send("look", null, [PHOTO]);
  await talk.send("look", null, [NOTES]);
  assert.deepEqual(posts.map((p) => p.sendId), ["id-1", "id-1", "id-2"]);
  assert.deepEqual(log.given, ["look|1.jpg", "look|1.jpg", "look|2.md"]);
});

test("a message with files that did arrive is known by them", async () => {
  // As the computer keeps it: the names below the text, or below words of its own.
  const cases: [string, string][] = [
    ["look", "look\n[附件：photo.jpg]"],
    ["", "Please inspect the attached files.\n[Attachments: photo.jpg]"],
  ];
  for (const [typed, kept] of cases) {
    const { computer, log, talk } = setup();
    computer.answers = [null];
    await talk.send(typed, null, [PHOTO]);
    computer.messages = [{ role: "user", turn: 1, text: "look" }];
    talk.refresh();
    await settle();
    assert.deepEqual([talk.state.notice, log.taken], ["unsure", []]);
    computer.messages = [{ role: "user", turn: 1, text: kept }];
    talk.refresh();
    await settle();
    assert.deepEqual([talk.state.notice, log.taken], [null, [`${typed}|1.jpg`]]);
  }
  const { computer, log, talk } = setup();
  computer.answers = [null];
  computer.queue = { items: [{ id: "qt_1", text: "Please inspect", inputs: [{ session: "main", id: "1.jpg" }] }] };
  await talk.send("", null, [PHOTO]);
  await settle();
  assert.deepEqual(log.taken, ["|1.jpg"]);
  computer.answers = [{ status: 200, body: { queue: { items: [] } } }];
  await talk.removeQueued("qt_1", true);
  assert.equal(log.given.at(-1), "Please inspect|1.jpg");
});
