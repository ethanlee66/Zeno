import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { groupTopics, rowTime } = await load("src/components/ask/topicGroups.ts");
const now = new Date(2026, 0, 3, 0, 30);
const at = (...parts) => new Date(...parts).toISOString();

test("topics are grouped by calendar day, not by 24 hours, also across a new year", () => {
  const topics = [
    ["future", at(2026, 0, 3, 0, 31)], ["today", at(2026, 0, 3, 0, 1)], ["yesterday", at(2026, 0, 2, 23, 59)],
    ["week", at(2025, 11, 28, 9)], ["earlier", at(2025, 11, 27, 9)], ["broken", ""],
  ].map(([id, updated_at]) => ({ id, updated_at }));
  assert.deepEqual(groupTopics(topics, now).map((g) => [g.group, g.items.map((x) => x.id)]), [
    ["today", ["future", "today"]], ["yesterday", ["yesterday"]], ["week", ["week"]], ["earlier", ["earlier", "broken"]],
  ]);
  assert.deepEqual(groupTopics([], now), []);
  const pinned = groupTopics(topics.map((x) => ({ ...x, pinned: x.id === "week" || x.id === "today" })), now);
  assert.deepEqual(pinned.map((g) => g.items.length), [2, 1, 1, 2]);
  assert.deepEqual([pinned[0].group, pinned[0].items.map((x) => x.id)], ["pinned", ["today", "week"]]);
});

test("a topic taken up again counts from the start of the running turn", () => {
  const topic = { id: "old", updated_at: at(2025, 11, 1), active_at: at(2026, 0, 3, 0, 20) };
  assert.deepEqual(groupTopics([topic], now).map((g) => g.group), ["today"]);
});

test("a row shows only what its group does not say", () => {
  assert.equal(rowTime(at(2026, 0, 3, 0, 1), now), "00:01");
  assert.equal(rowTime(at(2026, 0, 2, 23, 59), now, "yesterday"), "23:59");
  assert.equal(rowTime(at(2026, 0, 2, 23, 59), now, "pinned"), "01-02");
  assert.equal(rowTime(at(2025, 11, 28, 9), now), "12-28");
  assert.equal(rowTime(at(2024, 11, 28, 9), now), "2024");
  assert.equal(rowTime(at(2026, 0, 3), new Date(2026, 0, 9)), "01-03");
  assert.equal(rowTime("", now), "");
});
