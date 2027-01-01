import assert from "node:assert/strict";
import { test } from "node:test";
import { MAX_PINNED, PinStore } from "./pinStore.ts";

test("PinStore loads, persists, toggles with aliases, and resets cleanly", () => {
  let saved: Record<string, string> = {
    "card:old": "100",
    "": "200",
    "bad:nan": "nope",
    "bad:zero": "0",
  };
  let clock = 1000;
  const store = new PinStore({
    load: () => saved,
    save: (next) => {
      saved = next;
    },
    now: () => ++clock,
  });

  assert.deepEqual(store.state, { "card:old": 100 });
  let notifications = 0;
  const stop = store.subscribe(() => {
    notifications += 1;
  });

  assert.equal(store.toggle("chat:main"), true);
  assert.deepEqual(store.state, { "card:old": 100, "chat:main": 1001 });
  assert.deepEqual(saved, { "card:old": "100", "chat:main": "1001" });
  assert.equal(notifications, 1);

  // Toggling via a primary key with an already-pinned alias removes the alias instead of pinning twice.
  assert.equal(store.isPinned(["todo:work:a", "card:old"]), true);
  assert.equal(store.toggle("todo:work:a", ["card:old"]), false);
  assert.deepEqual(store.state, { "chat:main": 1001 });
  assert.deepEqual(saved, { "chat:main": "1001" });
  assert.equal(notifications, 2);

  // Unpinning a non-existent key does not notify.
  store.unpin(["card:missing"]);
  assert.equal(notifications, 2);

  store.reset();
  assert.deepEqual(store.state, {});
  assert.deepEqual(saved, {});
  assert.equal(notifications, 3);

  stop();
  store.pin("card:after");
  assert.equal(notifications, 3);
});

test("PinStore keeps only the newest MAX_PINNED entries", () => {
  let saved: Record<string, string> = {};
  let clock = 0;
  const store = new PinStore({
    load: () => saved,
    save: (next) => {
      saved = next;
    },
    now: () => ++clock,
  });

  for (let i = 1; i <= MAX_PINNED + 5; i += 1) {
    store.pin(`card:${i}`);
  }
  const keys = Object.keys(store.state);
  assert.equal(keys.length, MAX_PINNED);
  assert.equal(store.state["card:1"], undefined);
  assert.equal(store.state["card:5"], undefined);
  assert.equal(store.state["card:6"], 6);
  assert.equal(store.state[`card:${MAX_PINNED + 5}`], MAX_PINNED + 5);
  assert.equal(Object.keys(saved).length, MAX_PINNED);
});
