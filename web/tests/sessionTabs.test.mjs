import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { tabOf, tabNews } = await load("src/components/ask/sessionTabs.ts");

const chat = (id, more = {}) => ({ id, children: [], ...more });
const lead = (id, more = {}) => chat(id, { crew: { id, name: id, logo: "", delivery: null }, ...more });
const child = (id, state, unseen = false) => ({ id, state, unseen });
const NONE = new Set();

test("what is open decides the list", () => {
  const sessions = [chat("a", { children: [child("a1", "running")] }), lead("shop", { children: [child("s1", "running")] })];
  assert.equal(tabOf(sessions, null, null), "chats");
  assert.equal(tabOf(sessions, "a", null), "chats");
  assert.equal(tabOf(sessions, "shop", null), "bots");
  assert.equal(tabOf(sessions, "a", { kind: "child", id: "s1" }), "bots");
  assert.equal(tabOf(sessions, "shop", { kind: "child", id: "a1" }), "chats");
  assert.equal(tabOf(sessions, "a", { kind: "member" }), "bots");
  assert.equal(tabOf([], "shop", null), "chats");
});

test("each list tells its own most urgent thing", () => {
  assert.deepEqual(tabNews([chat("a"), lead("shop")], NONE), { chats: null, bots: null });
  assert.deepEqual(tabNews([chat("a"), lead("shop")], new Set(["a"])), { chats: "result", bots: null });
  assert.deepEqual(tabNews([chat("a", { running: true }), chat("b", { pending_permission: true })], NONE), { chats: "needs_owner", bots: null });
  assert.deepEqual(tabNews([lead("shop", { running: true, children: [child("s1", "needs_owner")] })], NONE), { chats: null, bots: "needs_owner" });
  assert.deepEqual(tabNews([lead("shop", { children: [child("s1", "failed", true), child("s2", "completed", true)] })], NONE), { chats: null, bots: "failed" });
  assert.deepEqual(tabNews([lead("shop", { children: [child("s1", "failed"), child("s2", "completed")] })], NONE), { chats: null, bots: null });
  assert.deepEqual(tabNews([lead("shop", { children: [{ ...child("qa", "completed", true), member: { id: "qa", failed: true } }] })], NONE), { chats: null, bots: "failed" });
});
