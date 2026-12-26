import assert from "node:assert/strict";
import { afterEach, test } from "node:test";
import { load } from "./load.mjs";

const { polledLoader, reuseUnchanged } = await load("src/utils/polled.ts");
const realFetch = globalThis.fetch;
afterEach(() => { globalThis.fetch = realFetch; });

/** Every request waits until the test answers it. */
function server() {
  const calls = [];
  globalThis.fetch = (url, init) => new Promise((resolve, reject) => {
    calls.push({
      etag: init.headers["If-None-Match"], fail: reject,
      answer: (body, etag) => resolve(new Response(JSON.stringify(body), { headers: { etag } })),
      status: (status) => resolve(new Response(null, { status })),
    });
  });
  return calls;
}
const loader = () => polledLoader("/x", (_, status) => new Error(`HTTP ${status}`));

test("polls share one request; a reload after a change never gets the answer from before it", async () => {
  const calls = server(), get = loader();
  const poll = get(), joined = get(), reload = get(true), later = get();
  assert.equal(calls.length, 2);
  calls[0].answer({ v: "old" }, "1");
  calls[1].answer({ v: "new" }, "2");
  assert.deepEqual(await Promise.all([poll, joined, reload, later]), Array(4).fill({ v: "new" }));
});

test("an older answer that arrives last is dropped", async () => {
  const calls = server(), get = loader();
  const poll = get(), reload = get(true);
  calls[1].answer({ v: "new" }, "2");
  assert.deepEqual(await reload, { v: "new" });
  calls[0].answer({ v: "old" }, "1");
  assert.deepEqual(await poll, { v: "new" });
  const next = get();
  assert.equal(calls[2].etag, "2", "the ETag belongs to the kept answer");
  calls[2].status(304);
  assert.equal(await next, await reload);
});

test("a failed request is reported and does not block the next one", async () => {
  const calls = server(), get = loader();
  const first = get();
  calls[0].status(500);
  await assert.rejects(first, /HTTP 500/);
  const second = get();
  calls[1].fail(new TypeError("offline"));
  await assert.rejects(second, /offline/);
  const third = get();
  calls[2].answer({ v: 1 }, "1");
  assert.deepEqual(await third, { v: 1 });
});

test("unchanged parts keep their identity", () => {
  const prev = { a: { list: [{ id: "x", n: 1 }, { id: "y", n: 1 }] }, b: { n: 1 } };
  const copy = (v) => JSON.parse(JSON.stringify(v));
  assert.equal(reuseUnchanged(prev, copy(prev)), prev);
  const next = reuseUnchanged(prev, { a: { list: [{ id: "new", n: 1 }, { id: "x", n: 1 }, { id: "y", n: 2 }] }, b: { n: 1 } });
  assert.deepEqual(next, { a: { list: [{ id: "new", n: 1 }, { id: "x", n: 1 }, { id: "y", n: 2 }] }, b: { n: 1 } });
  assert.equal(next.b, prev.b);
  assert.equal(next.a.list[1], prev.a.list[0]);
  for (const [before, after] of [[{ a: 1, b: undefined }, { a: 1, c: undefined }], [[1, 2], [1]], [{ a: 1 }, null], [[], {}], [[{ id: "x" }, { id: "y" }], [{ id: "y" }, { id: "x" }]]]) {
    assert.deepEqual(reuseUnchanged(before, after), after);
  }
});
