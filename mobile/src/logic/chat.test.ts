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
  partsOf,
  type Run,
} from "./chat.ts";
import { chosenOption, splitChoice } from "./choice.ts";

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
  assert.deepEqual(run.reply.steps, [{ id: "t1", tool: "Bash", detail: "ls", state: "ok" }]);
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

test("odd frames change nothing", () => {
  const run = play(start(), [["delta", null], ["tool", "x"], ["proposal", {}], ["task_group", []], ["later", 1]]);
  assert.equal(run.reply.text, "");
  assert.deepEqual([run.reply.cards.length, run.reply.groups.length], [0, 0]);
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

test("topics: the main chat first, then the newest", () => {
  const topics = parseTopics([
    { id: "s_1", updated_at: "2026-12-01T00:00:00Z" },
    { id: "main", updated_at: "2026-11-01T00:00:00Z", running: true },
    { id: "s_2", updated_at: "2026-12-02T00:00:00Z", pending_permission: true },
    {},
  ]);
  assert.deepEqual(topics.map((x) => x.id), ["main", "s_2", "s_1"]);
  assert.deepEqual([topics[0]?.running, topics[1]?.needsOwner], [true, true]);
});

test("the line of waiting messages", () => {
  const q = parseQueue({ items: [{ id: "q1", text: "a" }, { id: "q2", text: "", attachments: [{ id: "2.pdf", name: "b.pdf", kind: "file" }] }, {}], paused: true, pause_reason: "error" });
  assert.deepEqual(q, { items: [{ id: "q1", text: "a", files: [] }, { id: "q2", text: "", files: [{ id: "2.pdf", name: "b.pdf", size: null, kind: "file" }] }], paused: true, reason: "error" });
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

const block = '```zeno-choice\n{"question":"选哪个","options":[{"id":"A","label":"快"},{"id":"B","label":"稳","description":"慢些"}]}\n```';
test("a choice at the end becomes buttons, anything unreadable stays text", () => {
  const { body, choice } = splitChoice(`先看。\n\n${block}`, false);
  assert.equal(body, "先看。");
  assert.deepEqual(choice?.options.map((o) => o.label), ["快", "稳"]);
  assert.equal(chosenOption("选 B：稳", choice!), "B");
  assert.equal(chosenOption("Choose a: x", choice!), "A");
  assert.equal(chosenOption("都不要", choice!), null);
  assert.equal(splitChoice(`${block}\n后文`, false).choice, null);
  assert.equal(splitChoice("```zeno-choice\n{\n```", false).body, "```zeno-choice\n{\n```");
  assert.equal(splitChoice("先看。\n```zeno-ch", true).body, "先看。");
  assert.equal(splitChoice("先看。\n```zeno-choice\n{", true).body, "先看。");
});

test("new topics get an id the computer accepts", () => {
  assert.match(newSessionId(), /^s_[0-9a-f]{12}$/);
});
