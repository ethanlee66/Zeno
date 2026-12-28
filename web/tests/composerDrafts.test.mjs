import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const stored = new Map();
globalThis.window = { localStorage: { getItem: (k) => stored.get(k) ?? null, setItem: (k, v) => { stored.set(k, v); } } };
const drafts = await load("src/components/session/composerDrafts.ts");
const KEY = "zeno.todo.composerDrafts";
const texts = () => Object.fromEntries(Object.entries(JSON.parse(stored.get(KEY))).map(([k, v]) => [k, v.text]));

test("a draft written in another window is kept", () => {
  drafts.updateComposerDraft("work:1", () => ({ text: "mine" }));
  stored.set(KEY, JSON.stringify({ ...JSON.parse(stored.get(KEY)), "work:2": { text: "other window", at: Date.now() } }));
  drafts.updateComposerDraft("work:1", () => ({ text: "mine too" }));
  assert.deepEqual(texts(), { "work:1": "mine too", "work:2": "other window" });
  drafts.clearComposerDraft("work:1");
  assert.deepEqual(texts(), { "work:2": "other window" });
});

test("what is dictated while a message is being sent stays in the box", () => {
  const type = (text) => drafts.updateComposerDraft("work:3", () => ({ text }));
  type("sent, said meanwhile");
  drafts.clearComposerDraft("work:3", "sent,");
  assert.equal(drafts.getComposerDraft("work:3").text, "said meanwhile");
  type("sent");
  drafts.clearComposerDraft("work:3", "sent");
  assert.equal(drafts.getComposerDraft("work:3").text, "");
});

test("an action of the card takes the attachments and leaves the text", () => {
  const key = "work:4";
  const file = (name) => ({ key: name, name, size: 1, isImage: true, status: "ready", auto: false });
  drafts.updateComposerDraft(key, () => ({ text: "for later", attachments: [file("a"), file("meanwhile")], touched: true, removed: new Set(["x"]) }));
  drafts.dropSentAttachments(key, new Set(["a"]));
  const { text, attachments, touched, removed } = drafts.getComposerDraft(key);
  assert.deepEqual([text, attachments.map((a) => a.key), touched, removed.size], ["for later", ["meanwhile"], false, 0]);
});
