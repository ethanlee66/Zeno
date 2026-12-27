/// <reference types="node" />
import assert from "node:assert/strict";
import { test } from "node:test";
import { stringsFor } from "../i18n.ts";
import { message } from "./chat.ts";
import { answerOf, answersOf, joinAnswers, latestQuestion, pickedOptions, preselected, splitChoices, type Choice } from "./choice.ts";
import type { Json } from "./model.ts";

const zh = stringsFor("zh-CN").chat;
const en = stringsFor("en").chat;
const block = (doc: Json) => `\`\`\`zeno-choice\n${JSON.stringify(doc)}\n\`\`\``;
const options = (n: number, over: Json = {}) => Array.from({ length: n }, (_, i) => ({ id: String(i + 1), label: `事 ${i + 1}`, ...over }));
const single = block({ question: "选哪个", options: [{ id: "A", label: "快" }, { id: "B", label: "稳", description: "慢些" }] });
const read = (...blocks: string[]): Choice[] => splitChoices(blocks.join("\n\n"), false).choices;
const labels = (reply: string, choices: Choice[]) => pickedOptions(reply, choices).map((o) => o.map((x) => x.id));

test("a question at the end leaves the text, anything unreadable stays in it", () => {
  const { body, choices } = splitChoices(`先看。\n\n${single}`, false);
  assert.equal(body, "先看。");
  assert.deepEqual(choices[0]?.options.map((o) => [o.label, o.description, o.selected]), [["快", "", false], ["稳", "慢些", false]]);
  assert.deepEqual(splitChoices(`${single}\n后文`, false).choices, []);
  assert.equal(splitChoices("```zeno-choice\n{\n```", false).body, "```zeno-choice\n{\n```");
  assert.equal(splitChoices("先看。\n```zeno-ch", true).body, "先看。");
  assert.deepEqual(splitChoices(`先看。\n${single}`, true), { body: "先看。", choices: [] });
});

test("only a question with one answer is capped at six options", () => {
  assert.equal(read(block({ question: "q", options: options(7) })).length, 0);
  const [many] = read(block({ question: "q", multi: true, options: options(20) }));
  assert.deepEqual([many?.multi, many?.options.length], [true, 20]);
  assert.equal(read(block({ question: "q", multi: true, options: [{ id: "1", label: "a" }, { id: "1", label: "b" }] })).length, 0);
});

test("preselected options count only where several can be checked", () => {
  const picked = (multi: boolean) => [...preselected(read(block({ question: "q", multi, options: [...options(1, { selected: true }), { id: "2", label: "b" }] }))[0])];
  assert.deepEqual([picked(true), picked(false), [...preselected(undefined)]], [["1"], [], []]);
});

test("an answer names what was picked, with what was typed below it", () => {
  const [one] = read(single);
  const [many] = read(block({ question: "先做哪些", multi: true, options: options(4) }));
  assert.ok(one && many);
  assert.equal(answerOf(one, new Set(["B"]), "", zh), "选 B：稳");
  assert.equal(answerOf(one, new Set(["B"]), " 今天做 ", zh), "选 B：稳\n补充：今天做");
  assert.equal(answerOf(one, new Set(), "都不要", zh), "都不要");
  assert.equal(answerOf(many, new Set(["3", "1"]), "第三条先出方案", zh), "选 2 条：\n1. 事 1\n3. 事 3\n补充：第三条先出方案");
  assert.equal(answerOf(many, new Set(), " ", zh), "");
  assert.equal(answerOf(many, new Set(["1"]), "today", en), "Choose 1:\n1. 事 1\nAlso: today");
});

test("several questions go out as one message and are read back from it", () => {
  const choices = read(single, block({ question: "先做哪些", multi: true, options: options(3) }), block({ options: options(2) }));
  assert.equal(choices.length, 3);
  const answers = choices.map((c, i) => answerOf(c, new Set([["A"], ["1", "3"], []][i]), i === 2 ? "随便" : "", zh));
  const reply = joinAnswers(choices, answers, zh);
  assert.equal(reply, "1）选哪个\n选 A：快\n\n2）先做哪些\n选 2 条：\n1. 事 1\n3. 事 3\n\n3）请选择一个方案\n随便");
  assert.deepEqual(labels(reply, choices), [["A"], ["1", "3"], []]);
});

test("a single answer is read back in either language", () => {
  const one = read(single);
  assert.equal(joinAnswers(one, ["选 B：稳"], zh), "选 B：稳");
  assert.deepEqual(labels("选 B：稳", one), [["B"]]);
  assert.deepEqual(labels("Choose a: x", one), [["A"]]);
  assert.deepEqual(labels("都不要", one), [[]]);
});

test("a label that brings its number along does not show it twice", () => {
  const wanted = [["1", "1. 修登录"], ["2", "2、写文案"], ["3", "3.5 折方案"], ["A", "A: 开始"], ["B", "B 方案"]];
  const [choice] = read(block({ multi: true, options: wanted.map(([id, label]) => ({ id, label })) }));
  assert.deepEqual(choice?.options.map((o) => o.label), ["修登录", "写文案", "3.5 折方案", "开始", "B 方案"]);
});

const question = message("assistant", single, { key: "q" });
const report = message("report", "Done: One", { key: "r" });
const news = message("assistant", "One is done.", { key: "n" });

test("a report after a question leaves it open", () => {
  // Kept by the key of its own message, so what was picked so far stays when a report comes in.
  assert.deepEqual([[question], [question, report, news], [question, message("event", "x"), news]].map((all) => latestQuestion(all)?.key), ["q", "q", "q"]);
  assert.equal(latestQuestion([question, report, news])?.choices[0]?.question, "选哪个");
  const newer = message("assistant", single, { key: "q2" });
  assert.equal(latestQuestion([question, report, newer, news])?.key, "q2");
});

test("no question is open once the owner wrote something, or before the reply is complete", () => {
  assert.equal(latestQuestion([question, message("user", "选 A：快"), news]), null);
  assert.equal(latestQuestion([question, report, news, message("user", "Later")]), null);
  assert.equal(latestQuestion([{ ...question, state: "running" }]), null);
  assert.equal(latestQuestion([question, { ...question, key: "q2", state: "running" }])?.key, "q");
  assert.equal(latestQuestion([news]), null);
  assert.equal(latestQuestion([]), null);
});

test("a question finds its answer behind a report", () => {
  const all = [question, report, news, message("user", "选 B：稳"), question, message("user", "选 A：快"), news];
  assert.deepEqual(answersOf(all), ["选 B：稳", "选 B：稳", "选 B：稳", "选 A：快", "选 A：快", null, null]);
  assert.deepEqual(labels(answersOf(all)[0] ?? "", read(single)), [["B"]]);
  assert.deepEqual(answersOf([question, report, news]), [null, null, null]);
});
