import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { BOT_COLORS, BOT_MATERIALS, BOT_SHAPES, BOT_WHITE, decodeBot, encodeBot } = await load("src/logo/botLook.ts");
const { botMarkup } = await load("src/logo/botDrawing.ts");
const { LOGO_PRESETS } = await load("src/logo/logoStyle.ts");
const { freshLook, leadLook, memberLook } = await load("src/components/ask/crews/crewLooks.ts");

test("a bot's look survives being kept as text, and other text is no look", () => {
  for (const shape of BOT_SHAPES) for (const material of BOT_MATERIALS) assert.deepEqual(decodeBot(encodeBot({ shape, color: "#2F6FD6", material, lead: true })), { shape, color: "#2f6fd6", material });
  assert.equal(encodeBot({ shape: "cat", color: "#2f6fd6", material: "smooth" }), "b1-cat-2f6fd6");
  for (const text of ["", "b1-dragon-2f6fd6", "b1-cat-2f6fd", "b1-cat-2f6fd6-", "b1-cat-2f6fd6-wood", "z3-ef4023"]) assert.equal(decodeBot(text), null, text);
});

test("a lead keeps its own colours and its own line, and what is usual is not written down", () => {
  const plain = { shape: "bear", color: "#7c5cf0", material: "smooth", lead: true };
  assert.equal(encodeBot({ ...plain, ...BOT_WHITE }), "b1-bear-7c5cf0");
  const inked = { ...plain, ink: "#1b1c21", skin: "#f4ca6c" };
  assert.equal(encodeBot(inked), "b1-bear-7c5cf0-smooth-1b1c21f4ca6c");
  const { lead: _, ...read } = inked;
  assert.deepEqual(decodeBot(encodeBot(inked)), read);
  const { line, bot } = LOGO_PRESETS.planet, text = encodeBot({ ...inked, drawn: { line, bot } }), back = decodeBot(text);
  // A ready-made line comes back as itself, with the part that passes in front.
  assert.equal(back.drawn.line, line);
  assert.equal(encodeBot(back), text);
  for (const bad of [text.slice(0, -1), `${text}0`, "b1-bear-7c5cf0-smooth-1b1c21", "b1-bear-7c5cf0-1b1c21f4ca6c"]) assert.equal(decodeBot(bad), null);
});

test("the line of a lead can pass in front of its body, that of a member is not drawn", () => {
  const { line, bot } = LOGO_PRESETS.planet, look = { shape: "cat", color: BOT_COLORS.teal, material: "fur", lead: true, drawn: { line, bot } };
  for (const detail of ["fine", "coarse"]) {
    const drawn = botMarkup(look, "x", detail, false, "blob:x");
    assert.doesNotMatch(drawn, /NaN|undefined/);
    assert.ok(drawn.indexOf("data-front") > drawn.indexOf("<image"));
  }
  assert.doesNotMatch(botMarkup({ ...look, lead: false }, "x", "fine", false, "blob:x"), /data-line|data-front/);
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
