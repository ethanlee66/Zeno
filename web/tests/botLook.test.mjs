import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { BOT_COLORS, BOT_MATERIALS, BOT_SHAPES, decodeBot, encodeBot } = await load("src/logo/botLook.ts");
const { botMarkup } = await load("src/logo/botDrawing.ts");
const { freshLook, leadLook, memberLook } = await load("src/components/ask/crews/crewLooks.ts");

test("a bot's look survives being kept as text, and other text is no look", () => {
  for (const shape of BOT_SHAPES) for (const material of BOT_MATERIALS) assert.deepEqual(decodeBot(encodeBot({ shape, color: "#2F6FD6", material, lead: true })), { shape, color: "#2f6fd6", material });
  assert.equal(encodeBot({ shape: "cat", color: "#2f6fd6", material: "smooth" }), "b1-cat-2f6fd6");
  for (const text of ["", "b1-dragon-2f6fd6", "b1-cat-2f6fd", "b1-cat-2f6fd6-", "b1-cat-2f6fd6-wood", "z3-ef4023"]) assert.equal(decodeBot(text), null, text);
});

test("a bot without a chosen look always gets the same one", () => {
  assert.equal(memberLook("m-1"), memberLook("m-1"));
  assert.equal(memberLook("m-1").lead, false);
  assert.deepEqual(leadLook("c-1", "b1-cat-2f6fd6-fur"), { shape: "cat", color: "#2f6fd6", material: "fur", lead: true });
});

test("new bots differ from those that are there, in shape and in colour", () => {
  const team = [];
  for (let i = 0; i < 6; i++) team.push(freshLook(team, false));
  assert.deepEqual([new Set(team.map((b) => b.shape)).size, new Set(team.map((b) => b.color)).size], [6, 6]);
  assert.ok(BOT_SHAPES.includes(freshLook(team, false).shape));
});

test("every bot can be drawn with and without its picture, and only a lead has a line", () => {
  for (const shape of BOT_SHAPES) for (const lead of [true, false]) for (const picture of ["blob:x", null]) {
    const drawn = botMarkup({ shape, color: BOT_COLORS.rose, material: "smooth", lead }, "x", "coarse", false, picture);
    assert.doesNotMatch(drawn, /NaN|undefined/);
    assert.deepEqual([drawn.includes("<image"), drawn.includes("data-line")], [Boolean(picture), lead], `${shape} ${lead}`);
  }
});
