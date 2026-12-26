import assert from "node:assert/strict";
import { test } from "node:test";
import { Chatter, type Wire } from "./chatter.ts";
import type { Attachment } from "./files.ts";
import type { Json } from "./model.ts";
import type { Reply } from "./results.ts";

const ok = (body: Json = {}): Reply => ({ status: 200, body });
const tick = async (n = 30) => {
  for (let i = 0; i < n; i++) await Promise.resolve();
};
interface Call {
  path: string;
  body: Json;
  sendId: string | null;
  frame: (event: string, data: unknown, seq?: number) => void;
  end: (reply: Reply) => void;
  closed: boolean;
}

/** A computer that answers what the test tells it to. */
function rig(over: { get?: Record<string, () => Reply>; post?: Record<string, () => Reply> } = {}) {
  const streams: Call[] = [];
  const posts: { path: string; body: Json; sendId: string | undefined }[] = [];
  const back: string[] = [];
  const backFiles: Attachment[] = [];
  const gets: string[] = [];
  let ids = 0;
  const stored: Json[] = [];
  const answers: Record<string, () => Reply> = {
    "/api/chat/session": () => ok({ session: { id: "main", domain: "all", messages: [...stored] } }),
    "/api/chat/active": () => ok({ run: null }),
    "/api/chat/queue": () => ok({ queue: { items: [], paused: false } }),
    ...over.get,
  };
  const wire: Wire = {
    get: async (path) => {
      gets.push(path);
      return answers[path.split("?")[0] ?? ""]?.() ?? null;
    },
    post: async (path, body, sendId) => {
      posts.push({ path, body, sendId });
      return over.post?.[path]?.() ?? null;
    },
    stream: (path, body, sendId, onFrame) => {
      let end: (r: Reply) => void = () => {};
      const ended = new Promise<Reply>((resolve) => (end = resolve));
      let seq = 0;
      const call: Call = {
        path,
        body,
        sendId,
        frame: (event, data, at) => onFrame(event, data, (seq = at ?? seq + 1)),
        end,
        closed: false,
      };
      streams.push(call);
      return { ended, close: () => ((call.closed = true), end(null)) };
    },
    wait: () => tick(3),
    newId: () => `send-${++ids}`,
    now: () => 1,
  };
  const chat = new Chatter("main", "all", wire, () => {}, (text, files) => {
    back.push(text);
    backFiles.push(...files);
  });
  const last = () => streams.at(-1) as Call;
  return { chat, streams, posts, back, backFiles, gets, stored, answers, last };
}
const texts = (c: Chatter) => c.state.messages.map((m) => m.text);
const DONE = { full_text: "在", cancelled: false };

test("a message is sent, heard and taken over from the stored chat without a rebuild", async () => {
  const r = rig();
  await r.chat.load();
  r.chat.send(" 在吗 ");
  assert.deepEqual([r.last().path, r.last().body.message, r.last().sendId], ["/api/chat/ask", "在吗", "send-1"]);
  r.last().frame("run_started", { run_id: "r1", user: { text: "在吗" } });
  r.last().frame("delta", { text: "在" });
  assert.equal(r.chat.state.run?.reply.text, "在");
  r.stored.push({ role: "user", content: "在吗" }, { role: "assistant", content: "在" });
  r.last().frame("done", DONE);
  r.last().end(ok());
  await tick();
  assert.equal(r.chat.state.run, null);
  assert.deepEqual(texts(r.chat), ["在吗", "在"]);
  assert.deepEqual(r.chat.state.messages.map((m) => m.key), ["send-1:u", "send-1:a"]);
  assert.deepEqual(r.back, []);
});

test("without an answer the same message goes out again under the same id", async () => {
  const r = rig();
  r.chat.send("你好");
  r.last().end(null);
  await tick();
  assert.deepEqual(r.streams.map((s) => [s.path, s.sendId]), [["/api/chat/ask", "send-1"], ["/api/chat/ask", "send-1"]]);
  r.last().end({ status: 409, body: { code: "already_sent" } });
  r.answers["/api/chat/active"] = () => ok({ run: { run_id: "r1", user: { text: "你好" } } });
  await tick();
  assert.deepEqual([r.last().path, r.last().body.run_id, r.last().body.after_seq], ["/api/chat/attach", "r1", 0]);
  assert.deepEqual(r.back, []);
});

test("a message that never got through comes back, and keeps its id for the next try", async () => {
  const r = rig();
  r.chat.send("你好");
  for (let i = 0; i < 8; i++) {
    r.last().end(null);
    await tick();
  }
  assert.equal(r.streams.length, 8);
  assert.deepEqual([r.back, r.chat.state.run, r.chat.state.notice], [["你好"], null, "unreachable"]);
  r.chat.send("你好");
  assert.equal(r.last().sendId, "send-1");
  r.last().end({ status: 400, body: { error: "太长" } });
  await tick();
  assert.deepEqual([r.chat.state.notice, r.chat.state.detail], ["failed", "太长"]);
  r.chat.send("你好");
  assert.equal(r.last().sendId, "send-2");
});

test("a broken connection continues after the last frame", async () => {
  const r = rig();
  r.chat.send("你好");
  r.last().frame("run_started", { run_id: "r1" });
  r.last().frame("delta", { text: "一" });
  r.last().end(ok());
  await tick();
  assert.deepEqual(r.last().body, { session_id: "main", after_seq: 2, run_id: "r1" });
  r.last().end(null);
  await tick();
  assert.equal(r.chat.state.broken, true);
  r.last().frame("delta", { text: "二" }, 3);
  assert.deepEqual([r.chat.state.broken, r.chat.state.run?.reply.text], [false, "一二"]);
});

test("a reply that ended unheard is read from the stored chat", async () => {
  const r = rig();
  r.chat.send("你好");
  r.last().frame("run_started", { run_id: "r1" });
  r.last().end(null);
  await tick();
  r.stored.push({ role: "user", content: "你好" }, { role: "assistant", content: "好" });
  r.last().frame("error", { code: "no_active_run" }, 0);
  r.last().end(ok());
  await tick();
  assert.deepEqual([texts(r.chat), r.chat.state.run], [["你好", "好"], null]);
});

test("after a break the next reply may run already", async () => {
  const r = rig();
  r.chat.send("你好");
  r.last().frame("run_started", { run_id: "r1" });
  r.last().frame("delta", { text: "一" });
  r.last().end(null);
  await tick();
  r.stored.push({ role: "user", content: "你好" }, { role: "assistant", content: "一二" });
  r.last().frame("run_started", { run_id: "r2", user: { text: "下一条" } }, 1);
  r.last().frame("delta", { text: "三" }, 2);
  await tick();
  assert.deepEqual([texts(r.chat), r.chat.state.run?.user.text, r.chat.state.run?.reply.text], [["你好", "一二"], "下一条", "三"]);
});

test("a refused message comes back with the reason", async () => {
  const r = rig();
  r.chat.send("你好");
  r.last().frame("error", { code: "session_busy", error: "忙" }, 0);
  r.last().end(ok());
  await tick();
  assert.deepEqual([r.back, r.chat.state.notice, texts(r.chat)], [["你好"], "busy", []]);
});

test("a stored failure stays in the chat and does not come back", async () => {
  const r = rig();
  await r.chat.load();
  r.chat.send("你好");
  r.answers["/api/chat/session"] = () => null;
  r.last().frame("delta", { text: "半" });
  r.last().frame("error", { error: "断", persisted: true });
  r.last().end(ok());
  await tick();
  assert.deepEqual([r.back, texts(r.chat), r.chat.state.messages[1]?.state], [[], ["你好", "半"], "failed"]);
  assert.equal(r.chat.state.loaded, true);
});

const running = async (post: Record<string, () => Reply>) => {
  const r = rig({ post });
  r.chat.send("你好");
  r.last().frame("run_started", { run_id: "r1" });
  return r;
};

test("a second message goes into the running reply", async () => {
  const r = await running({ "/api/chat/steer": () => ok({ ok: true, steer_id: "s1" }) });
  r.chat.send("快点");
  assert.deepEqual(r.chat.state.adding, ["快点"]);
  await tick();
  assert.equal(r.posts[0]?.body.message, "快点");
  r.last().frame("steer", { steer_id: "s1", status: "delivered", steer_at: 3 });
  assert.deepEqual([r.chat.state.adding, r.chat.state.run?.reply.added], [[], [{ text: "快点", at: 3 }]]);
});

test("the news about an added message may come before its answer", async () => {
  const r = await running({ "/api/chat/steer": () => ok({ ok: true, steer_id: "s1" }) });
  r.chat.send("快点");
  r.last().frame("steer", { steer_id: "s1", status: "delivered", steer_at: 0 });
  await tick();
  assert.deepEqual([r.chat.state.adding, r.chat.state.run?.reply.added.length], [[], 1]);
});

test("what can't be added waits in line", async () => {
  const r = await running({
    "/api/chat/steer": () => ({ status: 409, body: { ok: false, code: "unsupported" } }),
    "/api/chat/queue": () => ok({ queue: { items: [{ id: "q1", text: "快点" }] } }),
  });
  r.chat.send("快点");
  await tick();
  assert.deepEqual(r.posts.map((p) => p.path), ["/api/chat/steer", "/api/chat/queue"]);
  assert.deepEqual([r.chat.state.queue.items.length, r.chat.state.notice, r.back], [1, null, []]);
});

test("added text that the reply never took comes back", async () => {
  const r = await running({ "/api/chat/steer": () => ok({ ok: true, steer_id: "s1" }) });
  r.chat.send("快点");
  await tick();
  r.last().frame("done", { ...DONE, cancelled: true });
  r.last().end(ok());
  await tick();
  assert.deepEqual([r.back, r.chat.state.adding, r.chat.state.notice], [["快点"], [], "notDelivered"]);
});

test("the next message in line is followed when it starts", async () => {
  const r = await running({});
  let asked = 0;
  r.answers["/api/chat/queue"] = () => ok({ queue: { items: [{ id: "q1", text: "下一条" }] } });
  r.answers["/api/chat/active"] = () => ok({ run: ++asked > 1 ? { run_id: "r2", user: { text: "下一条" } } : { run_id: "r1" } });
  r.last().frame("done", DONE);
  r.last().end(ok());
  await tick(60);
  assert.deepEqual([r.last().path, r.last().body.run_id, r.chat.state.run?.user.text], ["/api/chat/attach", "r2", "下一条"]);
});

test("stopping says so when it did not work", async () => {
  const r = await running({ "/api/chat/cancel": () => null });
  await r.chat.stop();
  assert.deepEqual([r.chat.state.stopping, r.chat.state.notice], [false, "stopFailed"]);
});

test("stopping before the computer has the message gives it back", async () => {
  const r = rig({ post: { "/api/chat/cancel": () => ok() } });
  r.chat.send("你好");
  await r.chat.stop();
  await tick();
  assert.deepEqual([r.back, r.chat.state.run, r.chat.state.stopping, r.streams.length], [["你好"], null, false, 1]);
});

test("a new topic is empty, not broken", async () => {
  const r = rig({ get: { "/api/chat/session": () => ({ status: 404, body: {} }) } });
  await r.chat.load();
  assert.equal(r.chat.state.loaded, true);
  const lost = rig({ get: { "/api/chat/session": () => null } });
  await lost.chat.load();
  assert.equal(lost.chat.state.loaded, false);
});

test("closing stops everything", async () => {
  const r = rig();
  r.chat.send("你好");
  r.chat.close();
  await tick();
  assert.deepEqual([r.streams.length, r.last().closed, r.back], [1, true, []]);
});

const PDF: Attachment = { id: "1.pdf", name: "a.pdf", size: 3, kind: "file" };

test("files go out by id, need no text, and come back with the message under the same send id", async () => {
  const r = rig();
  r.chat.send(" ", [PDF]);
  assert.deepEqual([r.last().body.message, r.last().body.attachment_ids], ["", ["1.pdf"]]);
  assert.deepEqual(r.chat.state.run?.user.files, [PDF]);
  for (let i = 0; i < 8; i++) {
    r.last().end(null);
    await tick();
  }
  assert.deepEqual([r.chat.state.notice, r.backFiles], ["unreachable", [PDF]]);
  r.chat.send("", [PDF]);
  assert.equal(r.last().sendId, "send-1");
  r.chat.send("");
  assert.equal(r.streams.length, 9);
});

test("while a reply runs, a message with files waits in line", async () => {
  const r = await running({
    "/api/chat/queue": () => ok({ queue: { items: [{ id: "q1", text: "看", attachments: [{ id: "1.pdf", name: "a.pdf", size: 3, kind: "file" }] }] } }),
    "/api/chat/queue/remove": () => ok({ queue: { items: [] } }),
  });
  r.chat.send("看", [PDF]);
  await tick();
  assert.deepEqual(r.posts.map((p) => [p.path, p.body.attachment_ids]), [["/api/chat/queue", ["1.pdf"]]]);
  await r.chat.removeQueued("q1", true);
  assert.deepEqual([r.back, r.backFiles], [["看"], [PDF]]);
});

test("a queued message without an answer keeps its id for the next try", async () => {
  const r = await running({});
  r.chat.send("看", [PDF]);
  await tick(60);
  assert.deepEqual([r.chat.state.notice, r.backFiles], ["notDelivered", [PDF]]);
  r.chat.send("看", [PDF]);
  await tick(60);
  assert.equal(new Set(r.posts.map((p) => p.sendId)).size, 1);
});

const said = (n: number): Json => ({ role: "user", content: `第 ${n} 句`, at: new Date(n * 60_000).toISOString() });
const range = (from: number, to: number): Json[] => Array.from({ length: to - from + 1 }, (_, i) => said(from + i));
const window = (from: number, to: number) => () => ok({ session: { id: "main", archived_count: from - 1, messages: range(from, to) } });
const HISTORY = "/api/chat/main/history";
const all = (c: Chatter) => [...c.state.older, ...c.state.messages];

test("the archive comes in page by page, without repeats, with keys that stay", async () => {
  const pages: Reply[] = [ok({ messages: range(4, 7), next_before: "2026-12:3" }), null, ok({ messages: range(1, 3), next_before: null })];
  const r = rig({ get: { "/api/chat/session": window(7, 9), [HISTORY]: () => pages.shift() ?? null } });
  await r.chat.load();
  assert.equal(r.chat.state.earlier, "more");
  const first = r.chat.loadEarlier();
  void r.chat.loadEarlier();
  assert.equal(r.chat.state.earlier, "loading");
  await first;
  assert.deepEqual(all(r.chat).map((m) => m.text), range(4, 9).map((m) => m.content));
  const keys = all(r.chat).map((m) => m.key);
  await r.chat.loadEarlier();
  assert.equal(r.chat.state.earlier, "failed");
  await r.chat.loadEarlier();
  assert.deepEqual([all(r.chat).length, r.chat.state.earlier], [9, "none"]);
  assert.deepEqual(all(r.chat).map((m) => m.key).slice(3), keys);
  assert.equal(new Set(all(r.chat).map((m) => m.key)).size, 9);
  assert.deepEqual(r.gets.filter((p) => p.startsWith(HISTORY)).map((p) => p.split("&")[1]), [undefined, "before=2026-12%3A3", "before=2026-12%3A3"]);
});

test("pages with nothing to show are skipped, an unusable cursor starts over", async () => {
  const pages: Reply[] = [
    ok({ messages: [{ role: "system_event", event_kind: "reminder", content: "藏" }], next_before: "2026-12:9" }),
    { status: 400, body: { code: "invalid_cursor" } },
    ok({ messages: range(4, 6), next_before: null }),
  ];
  const r = rig({ get: { "/api/chat/session": window(7, 9), [HISTORY]: () => pages.shift() ?? null } });
  await r.chat.load();
  await r.chat.loadEarlier();
  assert.equal(r.chat.state.earlier, "failed");
  await r.chat.loadEarlier();
  assert.deepEqual([all(r.chat).length, r.chat.state.earlier, r.gets.at(-1)], [6, "none", `${HISTORY}?limit=30`]);
});

test("what moves to the archive meanwhile stays where it is", async () => {
  const r = rig({ get: { "/api/chat/session": window(3, 6) } });
  await r.chat.load();
  const keys = all(r.chat).map((m) => m.key);
  r.answers["/api/chat/session"] = window(5, 8);
  await r.chat.load();
  assert.deepEqual([r.chat.state.older.length, all(r.chat).map((m) => m.key).slice(0, 4)], [2, keys]);
  // So much happened that some of it was never here.
  r.answers["/api/chat/session"] = window(20, 21);
  await r.chat.load();
  assert.deepEqual([r.chat.state.older, r.chat.state.earlier], [[], "more"]);
});

test("a chat that archived nothing has nothing earlier", async () => {
  const r = rig({ get: { "/api/chat/session": window(1, 2) } });
  await r.chat.load();
  assert.equal(r.chat.state.earlier, "none");
  await r.chat.loadEarlier();
  assert.equal(r.gets.some((p) => p.startsWith(HISTORY)), false);
});

test("a chosen model goes out with the next message, and the chat stays with it once the computer has it", async () => {
  const r = rig({ get: { "/api/chat/session": () => ok({ session: { id: "main", engine_pref: { engine: "local_cli", provider: "agy", model: "neon" } } }) } });
  await r.chat.load();
  assert.equal(r.chat.state.engine?.model, "neon");
  const opus = { runnerId: "claude", provider: "claude", model: "opus", effortId: "effort", effort: "high" };
  r.chat.pickModel(opus);
  r.chat.send("hi");
  assert.deepEqual([r.last().body.engine, r.last().body.provider, r.last().body.effort], ["local_cli", "claude", "high"]);
  assert.equal(r.chat.state.picked, opus);
  r.last().frame("run_started", { run_id: "r1" });
  assert.deepEqual([r.chat.state.engine, r.chat.state.picked], [opus, undefined]);
});

test("a chosen model stays chosen when the computer did not take the message", async () => {
  const r = rig();
  r.chat.pickModel(null);
  r.chat.send("hi");
  assert.equal(r.last().body.engine, "default");
  r.last().end({ status: 400, body: { error: "no" } });
  await tick();
  assert.deepEqual([r.chat.state.picked, r.back], [null, ["hi"]]);
});

test("a chat opened again shows what it had until the computer answers", async () => {
  const r = rig();
  r.stored.push({ role: "user", content: "一" }, { role: "assistant", content: "二" });
  await r.chat.load();
  const { messages, title, domain } = r.chat.state;
  const wire: Wire = {
    get: async (path) => (path.startsWith("/api/chat/session") ? ok({ session: { id: "main", messages: [...r.stored] } }) : null),
    post: async () => null,
    stream: () => ({ ended: Promise.resolve(null), close: () => {} }),
    wait: () => tick(3),
    newId: () => "send-x",
    now: () => 1,
  };
  const again = new Chatter("main", "all", wire, () => {}, () => {}, { messages, title, domain, engine: null });
  assert.deepEqual([texts(again), again.state.loaded], [["一", "二"], null]);
  r.stored.push({ role: "user", content: "三" });
  await again.load();
  assert.deepEqual([texts(again), again.state.loaded], [["一", "二", "三"], true]);
});
