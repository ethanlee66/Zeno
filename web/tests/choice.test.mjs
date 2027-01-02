import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

globalThis.document ??= { documentElement: {} };
globalThis.fetch = async () => new Response("{}");
const { chosenOptionIds, choiceAnswerText, extractChoice, isApprovalWord, latestQuestion, optionForDigit } = await load("src/components/ask/choice.ts");
const { setLocale } = await load("src/i18n/index.tsx");
setLocale("zh-CN");

const block = (doc) => `\`\`\`zeno-choice\n${JSON.stringify(doc)}\n\`\`\``;
const list = (n) => Array.from({ length: n }, (_, i) => ({ id: String(i + 1), label: `第${i + 1}条`, selected: i < 2 }));
const single = { question: "放哪个工作区？", options: [{ id: "A", label: "工作" }, { id: "B", label: "个人" }] };

test("a single-choice block reads as before and keeps the cap of six", () => {
  const { body, choices } = extractChoice(`先看这个。\n\n${block(single)}\n`, false);
  assert.equal(body, "先看这个。");
  assert.equal(choices.length, 1);
  assert.equal(choices[0].multi, undefined);
  assert.equal(extractChoice(block({ options: list(6) }), false).choices.length, 1);
  assert.equal(extractChoice(block({ options: list(7) }), false).choices.length, 0);
  // `selected` means nothing without `multi`.
  assert.ok(extractChoice(block({ options: list(3) }), false).choices[0].options.every((o) => !o.selected));
});

test("a multi block has no cap and carries the options ticked from the start", () => {
  const [spec] = extractChoice(block({ question: "今天做哪些？", multi: true, options: list(12) }), false).choices;
  assert.equal(spec.multi, true);
  assert.equal(spec.options.length, 12);
  assert.deepEqual(spec.options.filter((o) => o.selected).map((o) => o.id), ["1", "2"]);
});

test("broken blocks stay in the text, and nothing is asked while the reply streams", () => {
  for (const doc of [{ options: [] }, { options: [{ id: "1" }] }, { options: [{ id: "1", label: "a" }, { id: "1", label: "b" }] }]) {
    const content = `x\n${block(doc)}`;
    assert.deepEqual(extractChoice(content, false), { body: content, choices: [] });
  }
  assert.deepEqual(extractChoice(`x\n${block(single)}`, true), { body: "x", choices: [] });
});

test("several blocks in a row are several questions, in order", () => {
  const { body, choices } = extractChoice(`正文\n${block(single)}\n\n${block({ question: "哪些？", multi: true, options: list(3) })}`, false);
  assert.equal(body, "正文");
  assert.deepEqual(choices.map((c) => c.question), ["放哪个工作区？", "哪些？"]);
});

test("the reply names numbers and titles, and reads back as the picked options", () => {
  const [one] = extractChoice(block(single), false).choices;
  const [many] = extractChoice(block({ question: "哪些？", multi: true, options: list(12) }), false).choices;

  const plain = choiceAnswerText([one], [{ ids: ["B"], note: "" }]);
  assert.match(plain, /B.*个人/);
  assert.deepEqual(chosenOptionIds(plain, [one]), ["B"]);

  const multi = choiceAnswerText([many], [{ ids: ["1", "11"], note: "先做第一条" }]);
  assert.match(multi, /1\. 第1条\n11\. 第11条/);
  assert.match(multi, /先做第一条/);
  assert.deepEqual(chosenOptionIds(multi, [many]), ["1", "11"]);

  assert.equal(choiceAnswerText([many], [{ ids: [], note: "都不做" }]), "都不做");
  assert.deepEqual(chosenOptionIds("都不做", [many]), []);

  const both = choiceAnswerText([one, many], [{ ids: ["A"], note: "" }, { ids: ["3"], note: "" }]);
  assert.ok(both.includes(one.question) && both.includes(many.question));
  assert.deepEqual(chosenOptionIds(both, [one, many], 0), ["A"]);
  assert.deepEqual(chosenOptionIds(both, [one, many], 1), ["3"]);
});

test("the open question is the latest one the owner has not written after", () => {
  const ask = { id: "a1", role: "assistant", content: block(single) };
  const user = { id: "u1", role: "user", content: "好" };
  const report = [{ id: "r1", role: "subagent_report", content: "" }, { id: "a2", role: "assistant", content: "有结果了" }];
  assert.equal(latestQuestion([user, ask])?.id, "a1");
  assert.equal(latestQuestion([ask, ...report])?.id, "a1");
  assert.equal(latestQuestion([ask, ...report], true), null);
  assert.equal(latestQuestion([...report, ask], true)?.id, "a1");
  assert.equal(latestQuestion([ask, user]), null);
  assert.equal(latestQuestion([{ ...ask, status: "running" }]), null);
});

test("digits pick by number first, by place only when no option is numbered", () => {
  const [one] = extractChoice(block(single), false).choices;
  assert.equal(optionForDigit(one, 2)?.id, "B");
  assert.equal(optionForDigit({ question: "", options: [{ id: "3", label: "x" }] }, 1), undefined);
});

test("a bare approval is recognised, an instruction is not", () => {
  for (const text of ["批准", "可以，做吧", "ok", "Approved!"]) assert.ok(isApprovalWord(text), text);
  for (const text of ["可以，但先别动数据库", "换成分页", ""]) assert.ok(!isApprovalWord(text), text);
});

test("a label that brings its number along does not show it twice", () => {
  const labels = [["1", "1. 修登录"], ["2", "2、写文案"], ["3", "3.5 折方案"], ["A", "A: 开始"], ["B", "B 方案"]];
  const { choices } = extractChoice(block({ question: "", multi: true, options: labels.map(([id, label]) => ({ id, label })) }), false);
  assert.deepEqual(choices[0].options.map((o) => o.label), ["修登录", "写文案", "3.5 折方案", "开始", "B 方案"]);
});
