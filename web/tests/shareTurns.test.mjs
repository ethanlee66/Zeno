import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { messageRowId, shareMessagesOf } = await load("src/components/session/shareTurns.ts");
const { withQuestion } = await load("src/components/ask/useShareSelection.ts");
const { noteTitle } = await load("src/components/notes/noteTitle.ts");

const turn = (over = {}) => ({ turn: 1, userText: "go", saidBy: "owner", assistantText: "Done", before: [], toolCalls: [], thoughts: [], previewItems: [], ...over });
const part = (id, text, said) => ({ id, text, said, toolCalls: [], thoughts: [] });
const short = (list) => list.map((m) => [m.id, m.role, m.content]);

test("a turn is shared in the order it is shown, with the messages that joined it", () => {
  const before = [part("a", "Looking", "by month"), part("b", "", "and by team")];
  assert.deepEqual(short(shareMessagesOf("p:1", turn({ before }), { running: false })), [
    [messageRowId("p:1", "ask"), "user", "go"],
    [messageRowId("p:1", "answer", "a"), "assistant", "Looking"],
    [messageRowId("p:1", "ask", "a"), "user", "by month"],
    [messageRowId("p:1", "ask", "b"), "user", "and by team"],
    [messageRowId("p:1", "answer"), "assistant", "Done"],
  ]);
});

test("a reply that is still being written is left out, a failed one keeps its error", () => {
  assert.deepEqual(shareMessagesOf("p:1", turn(), { running: true }).map((m) => m.role), ["user"]);
  const [, failed] = shareMessagesOf("p:1", turn({ assistantText: "" }), { running: false, error: "Timed out" });
  assert.deepEqual([failed.status, failed.errorText], ["error", "Timed out"]);
});

test("files of a message are shared too, also without a text", () => {
  const previewItems = [
    { key: "1", name: "a.png", size: 1, localPreviewUrl: "blob:a" },
    { key: "2", name: "b.pdf", size: 2, localPreviewUrl: "blob:b" },
  ];
  const [asked] = shareMessagesOf("p:1", turn({ userText: "", previewItems }), { running: false });
  assert.deepEqual(asked.attachments.map((a) => [a.name, a.kind, a.url]), [["a.png", "image", "blob:a"], ["b.pdf", "file", ""]]);
});

test("sharing a reply starts with the message it answers", () => {
  const list = [
    ...shareMessagesOf("p:1", turn(), { running: false }),
    ...shareMessagesOf("p:2", turn({ saidBy: "event", userText: "Plan approved" }), { running: false }),
  ];
  const asks = (m) => m.role !== "assistant";
  assert.deepEqual(withQuestion(list, "p:2::answer", asks), ["p:2::ask", "p:2::answer"]);
  assert.deepEqual(withQuestion(list.slice(1), "p:1::answer", asks), ["p:1::answer"]);
  assert.deepEqual(withQuestion(list, "gone", asks), []);
});

test("a note is named after its first heading, then the to-do, then its first line", () => {
  assert.equal(noteTitle("Intro\n## Result\ntext", "To-do"), "Result");
  assert.equal(noteTitle("- text", undefined, " ", "To-do\nmore"), "To-do");
  assert.equal(noteTitle("\n- text\nmore"), "text");
});
