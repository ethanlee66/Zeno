import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { BOT_COLORS, BOT_SHAPES, decodeBot, encodeBot, inksOf } = await load("src/logo/botLook.ts");
const { contrast } = await load("src/logo/themeColors.ts");
const { freshLook, leadLook, memberLook } = await load("src/components/ask/crews/crewLooks.ts");

test("a bot's look survives being kept as text, and other text is no look", () => {
  for (const shape of BOT_SHAPES) assert.deepEqual(decodeBot(encodeBot({ shape, color: "#2F6FD6", lead: true })), { shape, color: "#2f6fd6" });
  for (const text of ["", "b1-dragon-2f6fd6", "b1-cat-2f6fd", "z3-ef4023"]) assert.equal(decodeBot(text), null);
});

test("a bot without a chosen look always gets the same one, and only a lead is filled", () => {
  assert.equal(memberLook("m-1"), memberLook("m-1"));
  assert.equal(memberLook("m-1").lead, false);
  assert.deepEqual(leadLook("c-1", "b1-cat-2f6fd6"), { shape: "cat", color: "#2f6fd6", lead: true });
});

test("new bots differ from those that are there, in shape and in colour", () => {
  const team = [];
  for (let i = 0; i < 6; i++) team.push(freshLook(team, false));
  assert.deepEqual([new Set(team.map((b) => b.shape)).size, new Set(team.map((b) => b.color)).size], [6, 6]);
  assert.ok(BOT_SHAPES.includes(freshLook(team, false).shape));
});

test("any colour can be seen by day and by night", () => {
  for (const color of [...Object.values(BOT_COLORS), "#ffffff", "#000000", "#ffee00", "#1a1d22"]) {
    const { day, night } = inksOf(color);
    assert.ok(contrast(day, "#ffffff") >= 3 && contrast(night, "#1b1c20") >= 4.5, color);
  }
});
