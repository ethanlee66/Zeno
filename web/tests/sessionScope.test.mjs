import assert from "node:assert/strict";
import { afterEach, test } from "node:test";
import { load } from "./load.mjs";

globalThis.window ??= { localStorage: { getItem: () => null, setItem() {} } };
globalThis.document ??= { documentElement: {} };
const api = await load("src/api.ts");
const { scopeFields, scopeKey } = await load("src/utils/sessionScope.ts");
const realFetch = globalThis.fetch;
afterEach(() => { globalThis.fetch = realFetch; });

const todo = { domain: "work", todoId: "t1" }, session = { domain: "work", proposalId: "p1" };

function record() {
  const calls = [];
  globalThis.fetch = async (url, init) => {
    calls.push({ url: String(url), body: init?.body ? JSON.parse(init.body) : null });
    return new Response(JSON.stringify({ ok: true, queue: null }), { headers: { "content-type": "application/json" } });
  };
  return calls;
}

test("a scope is sent as todo_id or proposal_id, never both", () => {
  assert.deepEqual(scopeFields(todo), { domain: "work", todo_id: "t1" });
  assert.deepEqual(scopeFields(session), { domain: "work", proposal_id: "p1" });
  assert.notEqual(scopeKey(todo), scopeKey(session));
});

test("send, queue and resume carry the scope", async () => {
  const calls = record();
  for (const scope of [todo, session]) {
    await api.sendSessionMessage({ scope, message: "继续" });
    await api.resumeSessionQueue(scope);
    await api.removeSessionQueueItem(scope, "q1");
    await api.fetchSessionQueue(scope);
  }
  const fields = calls.map(({ url, body }) => {
    const get = body ?? Object.fromEntries(new URL(url, "http://localhost").searchParams);
    assert.equal(get.scope, undefined);
    return [get.domain, get.todo_id ?? null, get.proposal_id ?? null];
  });
  assert.deepEqual(fields, [...Array(4).fill(["work", "t1", null]), ...Array(4).fill(["work", null, "p1"])]);
  assert.equal(calls[0].body.message, "继续");
});

test("a plan is approved by the hash that was read, and a chat is handed over by its id alone", async () => {
  const calls = record();
  await api.approveDesign("work", "p1", { expected_hash: "h1" });
  await api.handoffChatToSession("main");
  assert.equal(calls[0].body.expected_hash, "h1");
  assert.deepEqual(calls[1].body, { session_id: "main" });
});
