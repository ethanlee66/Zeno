/// <reference types="node" />
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { BOT_FIGURES } from "../logo/botDrawing.ts";
import { BOT_COLORS, BOT_SHAPES, decodeBot } from "../logo/botLook.ts";
import { LOGO_PRESETS } from "../logo/logoStyle.ts";
import { parseTopics } from "./chat.ts";
import { leadLook, lengthOf, memberLook } from "./crewLooks.ts";
import { childrenNews, crewNews, crewRows, memberMark, partOf, topicsNews } from "./crews.ts";
import type { Json } from "./model.ts";

const child = (id: string, state: string, member: Json | null = null, over: Json = {}): Json => ({ id, state, member, ...over });
const crewOf = (children: Json[], members?: Json[], over: Json = {}): Json => ({
  id: "s_lead",
  title: "Lead chat",
  crew: { id: "cr_1", name: "Alpha", logo: "", ...(members && { members }) },
  children,
  ...over,
});
const only = (raw: Json) => crewRows(parseTopics([raw]))[0]!;

test("a crew has its members in the server's order, and other work apart", () => {
  const row = only(
    crewOf(
      [child("c_2", "running", { id: "m_2", name: "Two" }), child("c_x", "completed"), child("c_3", "completed")],
      [
        { id: "m_1", name: "One", logo: "", child_id: "" },
        { id: "m_2", name: "Two", logo: "b1-cat-2f6fd6", child_id: "c_2" },
        { id: "m_3", name: "Three", logo: "", child_id: "c_3" },
        { id: "m_4", name: "Four", logo: "", child_id: "c_gone" },
        {},
      ],
    ),
  );
  assert.deepEqual(row.members.map((m) => [m.name, m.childId, m.child?.id ?? null]), [
    ["One", null, null],
    ["Two", "c_2", "c_2"],
    ["Three", "c_3", "c_3"],
    ["Four", "c_gone", null],
  ]);
  assert.deepEqual(row.others.map((c) => c.id), ["c_x"]);
});

test("without a list of members those with a topic are known", () => {
  const row = only(crewOf([child("c_1", "running", { id: "m_1", name: "One" }), child("c_x", "running")]));
  assert.deepEqual(row.members.map((m) => [m.id, m.name, m.childId]), [["m_1", "One", "c_1"]]);
  assert.deepEqual(row.others.map((c) => c.id), ["c_x"]);
  assert.deepEqual(only(crewOf([], [])).members, []);
});

test("crews stand by name, whatever was active last; chats are none", () => {
  const rows = crewRows(
    parseTopics([
      { id: "s_1", active_at: "2026-12-24T10:00:00Z", crew: { id: "cr_b", name: "Beta" } },
      { id: "s_2", active_at: "2026-12-23T10:00:00Z", crew: { id: "cr_a", name: "Alpha" } },
      { id: "s_3", active_at: "2026-12-25T10:00:00Z" },
    ]),
  );
  assert.deepEqual(rows.map((r) => r.name), ["Alpha", "Beta"]);
});

test("what a member is at", () => {
  const markOf = (state: string, member: Json = {}, over: Json = {}) =>
    memberMark(only(crewOf([child("c", state, { id: "m", name: "One", ...member }, over)])).members[0]!.child);
  assert.equal(memberMark(null), null);
  assert.deepEqual(markOf("running", { note: "round 2" }), { status: "running", text: "round 2" });
  assert.deepEqual(markOf("queued"), { status: "queued", text: null });
  assert.deepEqual(markOf("needs_owner"), { status: "needs_owner", text: null });
  assert.deepEqual(markOf("failed"), { status: "failed", text: null });
  assert.deepEqual(markOf("completed", { failed: true, note: "not passed" }), { status: "failed", text: "not passed" });
  assert.deepEqual(markOf("completed", {}, { unseen: true }), { status: "result", text: null });
  assert.equal(markOf("completed"), null);
  assert.equal(markOf("stopped"), null);
});

test("a folded crew speaks of the member that matters most", () => {
  const states: [string, Json][] = [
    ["queued", {}],
    ["completed", { unseen: true }],
    ["failed", {}],
    ["running", {}],
    ["needs_owner", {}],
  ];
  const kids = states.map(([state, over], i) => child(`c_${i}`, state, { id: `m_${i}`, name: state }, over));
  for (let n = 1; n <= kids.length; n++) assert.equal(crewNews(only(crewOf(kids.slice(0, n))))?.member.name, states[n - 1]![0]);
  assert.equal(crewNews(only(crewOf([child("c", "completed", { id: "m", name: "One" })]))), null);
});

test("the dot of a list that is not shown", () => {
  const news = (...children: Json[]) => childrenNews(parseTopics([{ id: "s", children }])[0]!.children);
  const done = child("a", "completed", null, { unseen: true });
  const broken = child("b", "failed", null, { unseen: true });
  assert.equal(news(child("a", "completed"), child("b", "failed")), null);
  assert.equal(news(done), "result");
  assert.equal(news(done, broken), "failed");
  assert.equal(news(child("a", "completed", { id: "m", failed: true }, { unseen: true })), "failed");
  assert.equal(news(done, broken, child("c", "queued")), "running");
  assert.equal(news(done, broken, child("c", "queued"), child("d", "needs_owner")), "needs_owner");
  assert.equal(topicsNews(parseTopics([{ id: "a", running: true }, { id: "b" }])), "running");
  assert.equal(topicsNews(parseTopics([{ id: "a", running: true }, { id: "b", pending_question: true }])), "needs_owner");
  assert.equal(topicsNews([]), null);
});

test("the list that has what was opened last", () => {
  const topics = parseTopics([
    crewOf([child("c_1", "running", { id: "m_1", name: "One" }), child("c_x", "running")], [{ id: "m_2", child_id: "c_gone" }]),
    { id: "main", children: [child("c_2", "running")] },
  ]);
  assert.equal(partOf(topics, null), "chats");
  assert.equal(partOf(null, { kind: "chat", id: "s_lead" }), "chats");
  assert.equal(partOf(topics, { kind: "chat", id: "s_lead" }), "bots");
  for (const id of ["c_1", "c_x", "c_gone"]) assert.equal(partOf(topics, { kind: "child", id }), "bots", id);
  assert.equal(partOf(topics, { kind: "chat", id: "main" }), "chats");
  assert.equal(partOf(topics, { kind: "chat", id: "s_new" }), "chats");
  assert.equal(partOf(topics, { kind: "child", id: "c_2" }), "chats");
});

const consoleFile = (path: string) => new URL(`../../../web/src/${path}`, import.meta.url);

test("the phone knows every look the console can give a bot", async () => {
  const web = await import(consoleFile("logo/botLook.ts").href);
  assert.deepEqual({ shapes: BOT_SHAPES, colors: BOT_COLORS }, { shapes: web.BOT_SHAPES, colors: web.BOT_COLORS });
  for (const shape of BOT_SHAPES) for (const material of web.BOT_MATERIALS) assert.deepEqual(decodeBot(web.encodeBot({ shape, color: "#2f74f5", material })), { shape, color: "#2f74f5" });
  const own = web.encodeBot({ shape: "cat", color: "#2f74f5", material: "fur", ink: "#1b1c21", drawn: LOGO_PRESETS.planet });
  assert.deepEqual([own.length > 200, decodeBot(own)], [true, { shape: "cat", color: "#2f74f5" }]);
});

test("a bot without a chosen look gets the one the console gives it", () => {
  const pick = (source: string) => {
    const lines = source.split("\n").map((l) => l.trim());
    return [lines.find((l) => l.startsWith("const n = ")), lines.find((l) => l.startsWith("look = "))?.replace(', material: "smooth"', "")];
  };
  const own = pick(readFileSync(new URL("crewLooks.ts", import.meta.url), "utf8"));
  assert.ok(own.every(Boolean));
  assert.deepEqual(own, pick(readFileSync(consoleFile("components/ask/crews/crewLooks.ts"), "utf8")));
  assert.deepEqual(memberLook("m", "b1-cat-2f6fd6"), { shape: "cat", color: "#2f6fd6", lead: false });
  assert.equal(leadLook("cr_1"), leadLook("cr_1", ""));
  assert.equal(leadLook("cr_1").lead, true);
});

test("the dash that writes a bot is at least as long as its line", () => {
  assert.equal(lengthOf("M0 0L3 4L3-6"), 15);
  for (const { line } of Object.values(BOT_FIGURES)) assert.ok(lengthOf(line) > 150 && lengthOf(line) < 600);
});
