import assert from "node:assert/strict";
import { test } from "node:test";
import {
  adoptKeys,
  applyFrame,
  foundRun,
  newRun,
  newSessionId,
  parseQueue,
  parseSession,
  parseTopics,
  validKeys,
  partsOf,
  type Run,
} from "./chat.ts";

type Frame = [event: string, data: unknown];
const play = (run: Run, frames: Frame[]): Run =>
  frames.reduce((r, [event, data], i) => applyFrame(r, event, data, run.seq + i + 1), run);
const start = () => newRun("k", "你好", 1);

test("a reply grows with its frames and ends with the computer's full text", () => {
  const run = play(start(), [
    ["run_started", { run_id: "r1", user: { text: "你好" } }],
    ["meta", { session_id: "main" }],
    ["tool", { id: "t1", name: "Bash", status: "running", arguments: { command: "ls\npwd" } }],
    ["delta", { text: "第一" }],
    ["tool", { id: "t1", name: "Bash", status: "done", ok: true, summary: "x" }],
    ["delta", { text: "句" }],
  ]);
  assert.equal(run.id, "r1");
  assert.equal(run.reply.text, "第一句");
  assert.deepEqual(run.reply.steps, [
    { id: "t1", tool: "Bash", detail: "ls", state: "ok", args: { command: "ls\npwd" }, output: "x" },
  ]);
  const done = play(run, [["done", { full_text: "第一句。", steers: [{ steer_id: "a", text: "快点", steer_at: 2 }] }]]);
  assert.equal(done.phase, "ended");
  assert.equal(done.reply.text, "第一句。");
  assert.equal(done.reply.state, "done");
  assert.deepEqual(done.reply.added, [{ text: "快点", at: 2 }]);
});

test("frames seen before a break are not applied twice", () => {
  let run = applyFrame(start(), "delta", { text: "a" }, 3);
  run = applyFrame(run, "delta", { text: "a" }, 3);
  run = applyFrame(run, "delta", { text: "b" }, 4);
  assert.equal(run.reply.text, "ab");
  assert.equal(run.seq, 4);
});

test("an error says whether the message was stored", () => {
  const kept = play(start(), [["delta", { text: "半" }], ["error", { error: "断了", persisted: true }]]);
  assert.deepEqual([kept.kept, kept.reply.state, kept.reply.text, kept.reply.error], [true, "failed", "半", "断了"]);
  const lost = play(start(), [["error", { error: "忙", code: "session_busy" }]]);
  assert.deepEqual([lost.kept, lost.code], [false, "session_busy"]);
  const gone = play(start(), [["error", { code: "no_active_run" }]]);
  assert.equal(gone.phase, "gone");
});

test("nothing keeps running after the end", () => {
  const run = play(start(), [
    ["tool", { id: "t", name: "Read", status: "running" }],
    ["permission_request", { request_id: "p", tool: "Bash" }],
    ["done", { full_text: "好（已中止生成）", cancelled: true }],
    ["delta", { text: "晚到" }],
  ]);
  assert.equal(run.reply.steps[0]?.state, "stopped");
  assert.equal(run.reply.asks[0]?.open, false);
  assert.equal(run.reply.state, "stopped");
  assert.equal(run.reply.text, "好");
});

test("a permission is open until it is decided", () => {
  const run = play(start(), [["permission_request", { request_id: "p", tool: "Bash" }]]);
  assert.equal(run.reply.asks[0]?.open, true);
  assert.equal(play(run, [["permission_resolved", { request_id: "p" }]]).reply.asks[0]?.open, false);
});

test("chat frames capture thoughts, normalized tools and progress plans", () => {
  const run = play(start(), [
    ["thinking", { id: "th1", text: "## Plan\nCheck files first", order: 1 }],
    ["tool", { id: "t1", name: "run_command", status: "running", arguments: { CommandLine: "pnpm test" }, order: 2 }],
    ["tool", { id: "t1", name: "run_command", status: "done", ok: true, summary: "all passed", duration_ms: 3200 }],
    [
      "tool",
      {
        id: "t2",
        name: "update_steps",
        status: "done",
        ok: true,
        arguments: { steps: [{ title: "Run tests", status: "done" }] },
        order: 3,
      },
    ],
  ]);
  assert.equal(run.reply.steps[0]?.kind, "thinking");
  assert.equal(run.reply.steps[0]?.detail, "Plan");
  assert.equal(run.reply.steps[1]?.tool, "Bash");
  assert.equal(run.reply.steps[1]?.output, "all passed");
  assert.equal(run.reply.steps[1]?.durationMs, 3200);
  assert.deepEqual(run.reply.steps[2]?.plan?.items, [{ title: "Run tests", status: "done" }]);
});

test("odd frames change nothing", () => {
  const run = play(start(), [["delta", null], ["tool", "x"], ["proposal", {}], ["task_group", []], ["later", 1]]);
  assert.equal(run.reply.text, "");
  assert.deepEqual(run.reply.cards, []);
});

test("a run found on the computer brings its question", () => {
  assert.equal(foundRun(null), null);
  const run = foundRun({ run_id: "r", user: { text: "汇报", role: "subagent_report", attachments: [{ id: "1.pdf", name: "a.pdf", size: 3, kind: "file" }] } });
  assert.deepEqual([run?.id, run?.seq, run?.user.role, run?.user.files], ["r", 0, "report", [{ id: "1.pdf", name: "a.pdf", size: 3, kind: "file" }]]);
});

const stored = {
  id: "main",
  domain: "all",
  archived_count: 10,
  messages: [
    { role: "system_event", event_kind: "reminder", content: "藏" },
    { role: "user", content: "你好", at: "2026-12-24T10:00:00Z", attachments: [{ id: "1.png", name: "图.png" }, { name: "?" }] },
    { role: "user", content: "补一句", steer: true, steer_at: 1 },
    {
      role: "assistant",
      content: "一半\n\n⚠️ 本轮未完成：HTTP 500",
      error: "HTTP 500",
      tool_calls: [{ id: "1", name: "Grep", status: "error", arguments: { pattern: "x" } }],
    },
    { role: "robot", content: "?" },
  ],
};

test("the stored chat hides notes, folds what was added and drops the written ending", () => {
  const s = parseSession(stored);
  assert.deepEqual(s?.messages.map((m) => [m.key, m.role, m.text]), [
    ["m11", "user", "你好"],
    ["m13", "assistant", "一半"],
  ]);
  const reply = s?.messages[1];
  assert.deepEqual([reply?.state, reply?.error, reply?.added], ["failed", "HTTP 500", [{ text: "补一句", at: 1 }]]);
  assert.deepEqual(s?.messages[0]?.files, [
    { id: "1.png", name: "图.png", size: null, kind: "image" },
    { id: "", name: "?", size: null, kind: "file" },
  ]);
  assert.equal(parseSession({}), null);
});

test("a stored reply takes over the key of the one just heard", () => {
  const messages = parseSession(stored)?.messages ?? [];
  const heard = play(start(), [["delta", { text: "一半" }], ["error", { error: "HTTP 500", persisted: true }]]);
  const before = [heard.user, heard.reply];
  const keys = adoptKeys(before, messages, {});
  assert.deepEqual(keys, { m11: "k:u", m13: "k:a" });
  assert.deepEqual(adoptKeys([], messages, keys), keys);
  assert.deepEqual(adoptKeys([newRun("k", "别的", 1).user], messages, {}), {});
});

test("a key heard here is not used for the message that replaced it", () => {
  const session = (text: string, at: string) =>
    parseSession({ id: "s_1", messages: [{ role: "user", content: "a", at: "t1" }, { role: "user", content: text, at }] })?.messages ?? [];
  const known = { m0: "k1:u", m1: "k2:u" };
  assert.deepEqual(validKeys(known, session("b", "t2"), session("b, changed", "t3")), { m0: "k1:u" });
  assert.deepEqual(validKeys(known, session("b", "t2"), session("b", "t2")), known);
});

test("topics: the main chat first, then newest by active_at with pinned and queue metadata", () => {
  const topics = parseTopics([
    {
      id: "s_1",
      updated_at: "2026-12-01T00:00:00Z",
      active_at: "2026-12-03T00:00:00Z",
      pending_question: true,
      pinned: true,
      queue_count: 2,
    },
    { id: "main", is_main: true, updated_at: "2026-11-01T00:00:00Z", running: true },
    { id: "s_2", updated_at: "2026-12-02T00:00:00Z", pending_permission: true },
    {},
  ]);
  assert.deepEqual(topics.map((x) => x.id), ["main", "s_1", "s_2"]);
  assert.deepEqual(
    topics.map((x) => [x.isMain, x.pinned, x.queueCount, x.running, x.pendingPermission, x.pendingQuestion, x.needsOwner]),
    [
      [true, false, 0, true, false, false, false],
      [false, true, 2, false, false, true, true],
      [false, false, 0, false, true, false, true],
    ],
  );
  assert.equal(topics[1]?.activeAt, Date.parse("2026-12-03T00:00:00Z"));
  assert.equal(topics[2]?.activeAt, Date.parse("2026-12-02T00:00:00Z"));
  assert.deepEqual(topics.map((x) => x.children), [[], [], []]);
  const [parent] = parseTopics([{ id: "s_3", children: [{ id: "c1", parent_chat: "s_3" }] }]);
  assert.deepEqual(parent?.children.map((c) => [c.id, c.parent]), [["c1", "s_3"]]);
});

test("the line of waiting messages", () => {
  const q = parseQueue({
    items: [
      { id: "q0", text: "now", steering: true },
      { id: "q1", text: "a" },
      { id: "q2", text: "", attachments: [{ id: "2.pdf", name: "b.pdf", kind: "file" }] },
      {},
    ],
    paused: true,
    pause_reason: "error",
  });
  assert.deepEqual(q, {
    items: [
      { id: "q0", text: "now", files: [], steering: true },
      { id: "q1", text: "a", files: [], steering: false },
      { id: "q2", text: "", files: [{ id: "2.pdf", name: "b.pdf", size: null, kind: "file" }], steering: false },
    ],
    paused: true,
    reason: "error",
  });
  assert.deepEqual(parseQueue(null), { items: [], paused: false, reason: "" });
});

test("added messages never split a line or a code block", () => {
  assert.deepEqual(partsOf("一行\n二行", [{ text: "x", at: 1 }]), [
    { kind: "text", text: "一行\n" },
    { kind: "added", text: "x" },
    { kind: "text", text: "二行" },
  ]);
  const code = "a\n```\nb\nc\n```\nd";
  assert.deepEqual(partsOf(code, [{ text: "x", at: 7 }]).map((p) => p.text), ["a\n```\nb\nc\n```\n", "x", "d"]);
  assert.deepEqual(partsOf("😀\nb", [{ text: "x", at: 2 }]).map((p) => p.text), ["😀\n", "x", "b"]);
  assert.deepEqual(partsOf("", [{ text: "x", at: 5 }]).map((p) => p.text), ["x"]);
});

test("cards from before topics are kept as records, also those of a group", () => {
  const s = parseSession({
    id: "main",
    messages: [
      {
        role: "assistant",
        content: "好",
        proposals: [{ id: "p1", payload: { title: "一" } }],
        task_groups: [{ group: { id: "g" }, children: [{ id: "p2" }], review: { id: "p3" } }, null],
        spawns: [{ dispatch_id: "d1", child_id: "c1", title: "新" }, { proposal_id: "p4", title: "旧" }],
      },
      { role: "assistant", content: "空", proposals: [], task_groups: [] },
    ],
  });
  assert.deepEqual(s?.messages.map((m) => m.cards.map((c) => c.id)), [["p1", "p2", "p3"], []]);
  assert.deepEqual(s?.messages[0]?.helpers.map((h) => [h.id, h.childId]), [["d1", "c1"], ["p4", null]]);
});

test("new topics get an id the computer accepts", () => {
  assert.match(newSessionId(), /^s_[0-9a-f]{12}$/);
});

test("a reply brings the pictures its text refers to: stored, at its end, and after an error", () => {
  const images = [{ src: "/Users/me/a.png", id: "1.png" }, { src: "/Users/me/b.png", id: null }];
  const session = parseSession({
    id: "main",
    messages: [{ role: "assistant", content: "![a](/Users/me/a.png)", images: [...images, { id: "x" }, null] }, { role: "assistant", content: "x" }],
  });
  assert.deepEqual(session?.messages.map((m) => m.images), [images, []]);
  assert.deepEqual(play(start(), [["done", { full_text: "x", images }]]).reply.images, images);
  assert.deepEqual(play(start(), [["done", { full_text: "x" }]]).reply.images, []);
  assert.deepEqual(play(start(), [["error", { error: "x", persisted: true, images }]]).reply.images, images);
});
