/// <reference types="node" />
import assert from "node:assert/strict";
import { test } from "node:test";
import type { Json } from "./model.ts";
import type { Reply } from "./results.ts";
import { Talk, type SeenTalk, type TalkTask, type Unanswered } from "./talk.ts";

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
        taken: (text) => log.taken.push(text),
        give: (text) => log.given.push(text),
        card: (card) => log.cards.push(card.id),
      },
      unanswered,
      seen,
    );
  return { computer, gets, posts, waits, log, make, talk: make() };
}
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
  await talk.send(" and this ");
  assert.deepEqual(posts, [
    {
      path: "/api/sessions/send",
      body: { domain: "work", todo_id: "t_1", proposal_id: "p_1", message: "and this" },
      sendId: "id-1",
    },
  ]);
  assert.deepEqual([log.taken, talk.state.queue.items.length, talk.state.sent], [["and this"], 1, 1]);
  computer.answers = [{ status: 200, body: { ok: true, mode: "started", proposal: { id: "p_2" } } }];
  await talk.send("go");
  assert.deepEqual(log.cards, ["p_2"]);
});

test("without a to-do, or when it is gone, the session gets the message itself", async () => {
  const alone = setup(null);
  await alone.talk.send("more");
  assert.deepEqual(alone.posts.map((p) => p.path), ["/api/proposals/session/followup"]);
  const gone = setup();
  gone.computer.answers = [{ status: 404, body: {} }];
  await gone.talk.send("more");
  assert.deepEqual(gone.posts.map((p) => [p.path, p.sendId]), [
    ["/api/sessions/send", "id-1"],
    ["/api/proposals/session/followup", "id-1"],
  ]);
  assert.deepEqual(gone.log.taken, ["more"]);
});

test("no answer: the text stays and goes out again with the same id, also from a new screen", async () => {
  const { computer, posts, log, talk, make } = setup();
  computer.answers = [null, { status: 409, body: { ok: false, code: "already_sent" } }];
  await talk.send("hello");
  assert.deepEqual([talk.state.notice, log.taken, log.given], ["unsure", [], ["hello"]]);
  talk.close();
  const again = make();
  await again.send("hello");
  assert.deepEqual(posts.map((p) => p.sendId), ["id-1", "id-1"]);
  assert.deepEqual([again.state.notice, log.taken], [null, ["hello"]]);
  await again.send("hello");
  assert.equal(posts.at(-1)?.sendId, "id-2");
});

test("a message without an answer that did arrive leaves the input", async () => {
  const { computer, log, talk } = setup();
  computer.answers = [null];
  computer.messages = [{ role: "user", turn: 1, text: "hello" }];
  talk.refresh();
  await settle();
  await talk.send("hello");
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
    await talk.send("x");
    assert.deepEqual([talk.state.notice, talk.state.detail, log.taken, log.given], [notice, detail, [], ["x"]]);
    await talk.send("x");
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
