import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const stored = new Map();
globalThis.window = { localStorage: { getItem: (k) => stored.get(k) ?? null, setItem: (k, v) => { stored.set(k, v); } } };
const { sendAction } = await load("src/components/composer/sendAction.ts");
const { beginEdit, contentWithoutTarget, isQueuedEditGone } = await load("src/components/composer/messageEdit.ts");
const drafts = await load("src/components/session/composerDrafts.ts");
const file = (key) => ({ key, name: key });

test("what Enter and ⌘/Ctrl+Enter do", () => {
  const both = (over) => [false, true].map((alt) => sendAction({ editing: false, running: true, steerLive: true, mode: "steer", hasAttachments: false, ...over }, alt));
  assert.deepEqual(both({ running: false }), ["send", "send"]);
  assert.deepEqual(both({ editing: true }), ["save", "save"]);
  assert.deepEqual(both({}), ["steer", "queue"]);
  assert.deepEqual(both({ mode: "queue" }), ["queue", "steer"]);
  assert.deepEqual(both({ hasAttachments: true }), ["queue", "queue"], "only text goes into a running reply");
  assert.deepEqual(both({ steerLive: false }), ["queue", "interrupt"], "the saved mode is only for engines that take messages live");
  assert.deepEqual(both({ steerLive: false, mode: "queue", hasAttachments: true }), ["queue", "interrupt"]);
});

test("the draft is put aside once, however many messages are opened", () => {
  const draft = { text: "draft", attachments: [file("a")] };
  const first = beginEdit(draft, undefined, { kind: "queued", id: "1" }, { text: "one", attachments: [] });
  const second = beginEdit({ text: "one changed", attachments: [] }, first, { kind: "queued", id: "2" }, { text: "two", attachments: [] });
  assert.deepEqual([first.aside, second.aside, second.original.text], [draft, draft, "two"]);
});

test("a queued message that was sent meanwhile leaves what was changed in the box", () => {
  const edit = beginEdit({ text: "draft", attachments: [file("a"), file("b")] }, undefined, { kind: "queued", id: "1" }, { text: "one", attachments: [file("b")] });
  assert.equal(isQueuedEditGone(edit, ["0", "1"]), false);
  assert.equal(isQueuedEditGone(edit, ["0"]), true);
  assert.equal(isQueuedEditGone(undefined, []), false);
  assert.equal(isQueuedEditGone({ ...edit, target: { kind: "sent", id: "1" } }, []), false);
  assert.deepEqual(contentWithoutTarget({ text: "one ", attachments: [file("b")] }, edit), { content: edit.aside, kept: false });
  const { content, kept } = contentWithoutTarget({ text: "one more", attachments: [file("b")] }, edit);
  assert.deepEqual([content.text, content.attachments.map((a) => a.key), kept], ["one more\n\ndraft", ["b", "a"], true]);
  assert.equal(contentWithoutTarget({ text: "one", attachments: [] }, edit).kept, true, "a removed file is a change too");
});

test("a session's draft comes back after a change, and only the draft is stored", () => {
  const texts = () => Object.values(JSON.parse(stored.get("zeno.todo.composerDrafts"))).map((v) => v.text);
  const now = () => { const { text, attachments, edit } = drafts.getComposerDraft("work:1"); return [text, attachments.map((a) => a.key), edit?.target.id]; };
  drafts.updateComposerDraft("work:1", () => ({ text: "draft", attachments: [file("a")] }));
  drafts.openComposerEdit("work:1", { kind: "queued", id: "q" }, { text: "queued", attachments: [] });
  drafts.updateComposerDraft("work:1", () => ({ text: "queued, changed" }));
  assert.deepEqual([now(), texts()], [["queued, changed", [], "q"], ["draft"]]);
  drafts.updateDraftAttachments("work:1", (list) => [...list, file("found")]);
  drafts.closeComposerEdit("work:1");
  assert.deepEqual([now(), texts()], [["draft", ["a", "found"], undefined], ["draft"]]);

  drafts.openComposerEdit("work:1", { kind: "queued", id: "q" }, { text: "queued", attachments: [] });
  drafts.updateComposerDraft("work:1", () => ({ text: "changed" }));
  assert.equal(drafts.dropComposerEdit("work:1"), true);
  assert.deepEqual([now()[0], texts()], ["changed\n\ndraft", ["changed\n\ndraft"]]);
});
