import assert from "node:assert/strict";
import { test } from "node:test";
import type { Json } from "./model.ts";
import type { TrayWire } from "./files.ts";
import type { Reply } from "./results.ts";
import { TodoStore } from "./todoStore.ts";
import { findTodo, parseTodoData, todoKey, type Todo } from "./todos.ts";

const tick = async (n = 40) => {
  for (let i = 0; i < n; i++) await Promise.resolve();
};
const NO_FILES: TrayWire = { upload: async () => null, shrink: async () => null };
interface Post {
  path: string;
  body: Json;
  sendId: string | undefined;
  answer: (reply: Reply) => void;
}

/** A computer with two to-dos; each write waits until the test answers it. */
async function rig() {
  const stored: Record<string, Json> = {
    a: { id: "a", text: "A", line: 1 },
    b: { id: "b", text: "B", line: 2 },
  };
  const links: Json = {};
  const net = { version: "v1", down: false };
  const posts: Post[] = [];
  let ids = 0;
  const store = new TodoStore({
    load: async () =>
      net.down
        ? null
        : parseTodoData({
            todos: { work: Object.values(stored) },
            todo_versions: { work: net.version },
            todo_workbenches: { work: { ...links } },
          }),
    post: (path, body, sendId) => new Promise((answer) => posts.push({ path, body, sendId, answer })),
    newId: () => `send-id-${++ids}`,
    files: NO_FILES,
    loadDismissed: () => ({}),
    saveDismissed: () => {},
  });
  await store.reload();
  const get = (id: string): Todo => {
    const t = store.state.data && findTodo(store.state.data, { domain: "work", id });
    assert.ok(t);
    return t;
  };
  const save = (id: string, over: Json, version: string): Reply => {
    stored[id] = { ...stored[id], ...over };
    net.version = version;
    return { status: 200, body: { ok: true, todo: stored[id], version } };
  };
  const conflict = (version: string): Reply => {
    net.version = version;
    return { status: 409, body: { ok: false, code: "conflict", version, todos: Object.values(stored) } };
  };
  const last = () => posts.at(-1) as Post;
  return { store, posts, stored, links, net, get, save, conflict, last };
}
const DONE = { done: true };

test("shows a change at once, sends one at a time and chains the version", async () => {
  const r = await rig();
  void r.store.change(r.get("a"), DONE, "home", "done");
  void r.store.change(r.get("b"), DONE, "home", "done");
  await tick();
  assert.deepEqual([r.get("a").done, r.get("b").done, r.posts.length], [true, true, 1]);
  assert.deepEqual(r.last().body, { domain: "work", id: "a", version: "v1", done: true });
  r.last().answer(r.save("a", DONE, "v2"));
  await tick();
  assert.equal(r.posts.length, 2);
  assert.equal(r.last().body.version, "v2");
  assert.equal(r.get("b").done, true);
  r.last().answer(r.save("b", DONE, "v3"));
  await tick();
  assert.deepEqual([r.store.state.notice?.said, r.store.state.notice?.text], ["done", "B"]);
  r.store.state.notice?.undo?.();
  await tick();
  assert.deepEqual([r.last().body, r.get("b").done], [{ domain: "work", id: "b", version: "v3", done: false }, false]);
});

test("a refused change is taken back with the computer's words", async () => {
  const r = await rig();
  const going = r.store.change(r.get("a"), { due: "2026-12-24" }, "todo:a", null);
  await tick();
  assert.equal(r.get("a").due, "2026-12-24");
  r.last().answer({ status: 400, body: { ok: false, error: "no" } });
  assert.equal(await going, false);
  assert.equal(r.get("a").due, null);
  assert.deepEqual(r.store.state.notice?.failure, { problem: "failed", detail: "no" });
});

test("a conflict is tried once more when the to-do is still the same", async () => {
  const r = await rig();
  const going = r.store.change(r.get("a"), DONE, "home", "done");
  await tick();
  r.last().answer(r.conflict("v5"));
  await tick();
  assert.deepEqual([r.posts.length, r.last().body.version, r.get("a").done], [2, "v5", true]);
  r.last().answer(r.save("a", DONE, "v6"));
  assert.equal(await going, true);

  const second = r.store.change(r.get("b"), DONE, "home", "done");
  await tick();
  r.last().answer(r.conflict("v7"));
  await tick();
  r.last().answer(r.conflict("v8"));
  assert.equal(await second, false);
  assert.deepEqual([r.posts.length, r.get("b").done, r.store.state.notice?.failure?.problem], [4, false, "changed"]);
});

test("a conflict on a to-do that says something else now, or is gone, changes nothing", async () => {
  const r = await rig();
  const first = r.store.change(r.get("a"), DONE, "home", "done");
  await tick();
  r.stored.a = { ...r.stored.a, text: "A, but different" };
  r.last().answer(r.conflict("v2"));
  assert.equal(await first, false);
  assert.deepEqual([r.posts.length, r.get("a").text, r.get("a").done], [1, "A, but different", false]);
  assert.equal(r.store.state.notice?.failure?.problem, "changed");
  const second = r.store.change(r.get("b"), DONE, "home", "done");
  await tick();
  delete r.stored.b;
  r.last().answer(r.conflict("v3"));
  assert.equal(await second, false);
  assert.equal(r.store.state.notice?.failure?.problem, "gone");
});

test("without an answer a fresh look decides", async () => {
  const r = await rig();
  const landed = r.store.change(r.get("a"), DONE, "home", "done");
  await tick();
  r.save("a", DONE, "v2");
  r.last().answer(null);
  assert.equal(await landed, true);
  assert.deepEqual([r.get("a").done, r.store.state.notice?.said], [true, "done"]);

  const lost = r.store.change(r.get("b"), DONE, "home", "done");
  await tick();
  r.last().answer(null);
  assert.equal(await lost, false);
  assert.deepEqual([r.get("b").done, r.store.state.notice?.failure?.problem], [false, "unanswered"]);
  assert.equal(r.posts.length, 2);
});

test("a failed load keeps the old lists; a reset forgets them and late answers", async () => {
  const r = await rig();
  r.net.down = true;
  await r.store.reload();
  assert.deepEqual([r.store.state.failed, r.get("a").text], [true, "A"]);
  void r.store.change(r.get("a"), DONE, "home", "done");
  await tick();
  r.store.reset();
  r.last().answer(r.save("a", DONE, "v2"));
  await tick();
  assert.deepEqual([r.store.state.data, r.store.state.notice], [null, null]);
});

test("adding again after no answer keeps the id, and a repeat counts as added", async () => {
  const r = await rig();
  const item = { domain: "work", text: "New", due: null };
  const first = r.store.add(item, "home");
  r.last().answer(null);
  assert.equal((await first)?.problem, "unanswered");
  const second = r.store.add(item, "home");
  assert.equal(r.last().sendId, r.posts[0]?.sendId);
  r.last().answer({ status: 409, body: { code: "already_sent" } });
  assert.equal(await second, null);
  assert.equal(r.store.state.notice?.said, "added");
  void r.store.add(item, "home");
  assert.notEqual(r.last().sendId, r.posts[0]?.sendId);
});

test("a message to Zeno opens the card it started", async () => {
  const r = await rig();
  r.store.unsent.set("work:a", "do it");
  r.store.picked.set("work:a", { runnerId: "agy", provider: "agy", model: "neon", effortId: "", effort: "" });
  const going = r.store.start(r.get("a"), "do it");
  assert.equal(r.store.state.starts["work:a"], null);
  assert.equal(await r.store.start(r.get("a"), "do it"), null);
  assert.equal(r.posts.length, 1);
  r.last().answer({ status: 200, body: { ok: true, mode: "started", proposal: { id: "p1" } } });
  assert.deepEqual(await going, { id: "p1", card: { id: "p1" } });
  assert.deepEqual([r.last().body.runner_id, r.last().body.model], ["agy", "neon"]);
  assert.deepEqual([r.store.state.starts, r.store.unsent.size, r.store.picked.size], [{}, 0, 0]);

  const queued = r.store.start(r.get("b"), "x");
  r.links.b = { proposal_id: "p2" };
  r.last().answer({ status: 200, body: { ok: true, mode: "queued", proposal: null } });
  assert.deepEqual((await queued)?.id, "p2");
});

test("an action of the card is sent by its id and leaves what is typed alone", async () => {
  const r = await rig();
  r.store.unsent.set("work:a", "not done typing");
  const going = r.store.start(r.get("a"), { cardAction: "a1" });
  r.last().answer({ status: 200, body: { ok: true, mode: "started", proposal: { id: "p1" } } });
  assert.equal((await going)?.id, "p1");
  assert.deepEqual(r.last().body, { domain: "work", todo_id: "a", card_action: "a1" });
  assert.equal(r.store.unsent.get("work:a"), "not done typing");
});

test("a message that did not start anything says why and keeps the text", async () => {
  const r = await rig();
  const send = async (reply: Reply) => {
    r.store.unsent.set("work:a", "do it");
    const going = r.store.start(r.get("a"), "do it");
    r.last().answer(reply);
    const result = await going;
    return [result, r.store.state.starts["work:a"]?.problem, r.store.unsent.get("work:a")];
  };
  assert.deepEqual(await send({ status: 200, body: { ok: false, error: "no runner" } }), [null, "failed", "do it"]);
  assert.equal(r.store.state.starts["work:a"]?.detail, "no runner");
  assert.deepEqual(await send({ status: 409, body: { code: "queue_full" } }), [null, "queueFull", "do it"]);
  assert.deepEqual(await send(null), [null, "unanswered", "do it"]);
  assert.deepEqual(await send({ status: 409, body: { code: "already_sent" } }), [null, "starting", "do it"]);
  assert.equal(r.posts[2]?.sendId, r.posts[3]?.sendId);
  r.links.a = { proposal_id: "p1" };
  assert.deepEqual(await send(null), [{ id: "p1", card: null }, undefined, undefined]);
  assert.equal(r.posts[4]?.sendId, r.posts[2]?.sendId);
});

test("moveToTodos dismisses a finished turn with undo", async () => {
  const r = await rig();
  const link = { taskId: "p1", status: "executed", session: "completed", finishedAt: 100 };
  r.store.moveToTodos(r.get("a"), link, "detail");
  assert.equal(r.store.state.dismissed["work:a"], "p1:100");
  assert.equal(r.store.state.notice?.said, "moved");
  r.store.state.notice?.undo?.();
  assert.equal(r.store.state.dismissed["work:a"], undefined);
});

test("dismissed handoffs persist through TodoWire hooks and clear on reset", () => {
  let saved: Record<string, string> = { "work:a": "p0:50" };
  const store = new TodoStore({
    load: async () => null,
    post: async () => null,
    newId: () => "id1",
    files: NO_FILES,
    loadDismissed: () => saved,
    saveDismissed: (next) => {
      saved = next;
    },
  });
  assert.deepEqual(store.state.dismissed, { "work:a": "p0:50" });
  store.moveToTodos(
    {
      id: "b",
      domain: "work",
      version: "v1",
      line: 1,
      section: "triage",
      done: false,
      rejected: false,
      priority: "P1",
      isNew: false,
      text: "Check",
      shownText: "Check",
      tags: [],
      due: null,
      dueHasTime: false,
      overdue: false,
      snooze: null,
      snoozed: false,
      sourceIds: [],
      details: [],
    },
    { taskId: "p2", status: "executed", session: "completed", finishedAt: 200 },
    "detail",
  );
  assert.deepEqual(saved, { "work:a": "p0:50", "work:b": "p2:200" });
  store.putAside(":p3", "300");
  assert.deepEqual(saved, { "work:a": "p0:50", "work:b": "p2:200", ":p3": "300" });
  assert.equal(store.state.notice?.text, "Check");
  store.reset();
  assert.deepEqual(saved, {});
});

test("files go to Zeno with the to-do and stay in the input until it has them", async () => {
  const r = await rig();
  const key = todoKey(r.get("a"));
  const own = r.store.trayOf(key);
  own.giveBack([{ id: "1.jpg", name: "a.jpg", size: 1, kind: "image" }]);
  const refused = r.store.start(r.get("a"), "");
  assert.deepEqual(r.last().body, { domain: "work", todo_id: "a", message: "", extra_inputs: [{ session: "main", id: "1.jpg" }] });
  r.last().answer({ status: 429, body: {} });
  await refused;
  assert.equal(own.files.length, 1);
  const action = r.store.start(r.get("a"), { cardAction: "a1" });
  assert.equal("extra_inputs" in r.last().body, false);
  r.last().answer({ status: 429, body: {} });
  await action;
  const going = r.store.start(r.get("a"), "look");
  own.giveBack([{ id: "2.jpg", name: "b.jpg", size: 1, kind: "image" }]);
  r.last().answer({ status: 200, body: { ok: true, proposal: { id: "p_1" } } });
  assert.equal((await going)?.id, "p_1");
  assert.deepEqual(own.files.map((f) => f.id), ["2.jpg"], "added after it went out");
  r.store.reset();
  assert.deepEqual(r.store.trayOf(key).files, []);
});
