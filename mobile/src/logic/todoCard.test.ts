import assert from "node:assert/strict";
import { test } from "node:test";
import { cardTime, parseTodoCard } from "./todoCard.ts";

test("a card keeps the complete instruction of an action and when it was written", () => {
  const card = parseTodoCard({
    body: "asks something",
    written_at: "2026-12-24T14:29:10+09:00",
    actions: [
      { id: "a1", text: " Read it ", prompt: " Read the page.\nThen answer. ", repo: "portal", files: ["src/a.ts", 3], used_at: "2026-12-24T15:00:00+09:00" },
      { id: "a2", text: "Draft a reply" },
      { id: "", text: "No id" },
    ],
  })!;
  assert.deepEqual(card.actions, [
    { id: "a1", text: "Read it", prompt: "Read the page.\nThen answer.", repo: "portal", files: ["src/a.ts"], used: true },
    { id: "a2", text: "Draft a reply", prompt: "", repo: "", files: [], used: false },
  ]);
  assert.equal(card.writtenAt, "2026-12-24T14:29:10+09:00");
  assert.equal(cardTime(card.writtenAt, new Date(2026, 11, 24, 18).getTime()), "14:29");
  assert.equal(cardTime(card.writtenAt, new Date(2026, 11, 25, 9).getTime()), "12-24 14:29");
});

test("a card without a time has none to show", () => {
  const card = parseTodoCard({ body: "asks something" })!;
  assert.equal(cardTime(card.writtenAt, Date.now()), "");
});
