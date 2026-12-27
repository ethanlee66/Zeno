import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

let refreshed = 0;
globalThis.window ??= globalThis;
globalThis.zenoDesktop = { panel: { refresh: () => { refreshed += 1; } } };
const { ARC, arcPoint, arcTicks, dayFraction } = await load("src/tray/arcGeometry.ts");
const { answerQuestion, fitsWhole } = await load("src/tray/actions.ts");
const store = await load("src/tray/store.ts");
const read = store.trayState;
const waiting = (id, kind = "permission") => ({ kind, title: id, at: 1, action: { open: "chat", id }, domain: "all", proposalId: null, turn: null });
const attention = (...items) => ({ alerts: [], waiting: items, running: [], due: [] });

test("the orb stays on the crescent all day and moves to the right", () => {
  const xs = [0, 8, 12, 15.5, 22, 23.9].map((h) => arcPoint(dayFraction(h), ARC.orb));
  for (const [i, p] of xs.entries()) {
    assert.ok(p.x > ARC.orb && p.x < ARC.width - ARC.orb && p.y > 0 && p.y < ARC.height, JSON.stringify(p));
    if (i) assert.ok(p.x >= xs[i - 1].x);
  }
});

test("only to-dos with a time are on the crescent, in the order of the day", () => {
  const due = [{ title: "b", time: "17:30" }, { title: "day", time: null }, { title: "a", time: "09:00", overdue: true }];
  assert.deepEqual(arcTicks(due).map((k) => k.item.title), ["a", "b"]);
});

test("a long request is not decided from a part of it", () => {
  assert.ok(fitsWhole("git push origin main"));
  assert.ok(!fitsWhole("x".repeat(321)));
  assert.ok(!fitsWhole("a\n".repeat(9)));
});

test("an answered item folds at once, and comes back when it still asks later", () => {
  const item = waiting("c1");
  store.setAttention(attention(item, waiting("c2")));
  const before = read().hops;
  store.settle(item);
  assert.equal(refreshed, 1);
  assert.equal(read().hops, before + 1);
  assert.ok(read().settled[store.itemKey(item)]);
  store.setAttention(attention(item));
  assert.ok(read().settled[store.itemKey(item)], "the reading was still on its way");
  store.setAttention(attention(item), Date.now() + 5_000);
  assert.equal(read().settled[store.itemKey(item)], undefined);
  store.setAttention(null);
  assert.equal(read().attention.waiting.length, 1, "no answer is not an empty list");
});

test("an answer counts once the service took it, and a refusal is reported", async () => {
  const spec = { question: "Which data?", options: [{ id: "1", label: "Sample" }] };
  const reply = (frames) => async (_url, init) => {
    sent = JSON.parse(init.body);
    return new Response(frames.map(([e, d]) => `event: ${e}\ndata: ${JSON.stringify(d)}\n\n`).join(""), { status: 200 });
  };
  let sent;
  globalThis.fetch = reply([["run_started", { run_id: "r" }], ["error", { ok: false, error: "later" }]]);
  await answerQuestion("chat1", "work", spec, spec.options[0]);
  assert.equal(sent.session_id, "chat1");
  assert.match(sent.message, /1.*Sample/);
  globalThis.fetch = reply([["error", { ok: false, error: "busy" }]]);
  await assert.rejects(answerQuestion("chat1", "work", spec, spec.options[0]), /busy/);
});
