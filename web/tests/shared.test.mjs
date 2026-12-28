// The samples in tests/shared are read by the phone's tests too (mobile/src/logic/shared.test.ts): both must agree on them.
process.env.TZ = "Asia/Tokyo"; // The samples' offset; both sides show a to-do's own clock.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { load } from "./load.mjs";

globalThis.document ??= { documentElement: {} };
globalThis.fetch = async () => new Response("{}");
const { chosenOptionIds, choiceAnswerText, extractChoice, latestQuestion } = await load("src/components/ask/choice.ts");
const { dueState, isDueTodayOpen, isSnoozedNow } = await load("src/utils/todoMeta.ts");
const { actionTarget, cardLead, cardParts } = await load("src/utils/todoCard.ts");
const { pictureLine } = await load("src/utils/replyImages.ts");
const { setLocale } = await load("src/i18n/index.tsx");

const samples = (name) => JSON.parse(readFileSync(new URL(`./shared/${name}.json`, import.meta.url), "utf8"));
const choice = samples("choice"), todo = samples("todo-due");

for (const c of choice.read) test(`choice: ${c.name}`, () => {
  const { body, choices } = extractChoice(c.text, c.streaming ?? false);
  const questions = choices.map((q) => ({
    question: q.question, multi: q.multi ?? false,
    options: q.options.map((o) => ({ id: o.id, label: o.label, description: o.description ?? "", selected: o.selected ?? false })),
  }));
  assert.deepEqual({ body, questions }, { body: c.body, questions: c.questions });
});

for (const c of choice.answers) for (const [locale, message] of Object.entries(c.message)) test(`answer (${locale}): ${c.name}`, () => {
  setLocale(locale);
  const specs = extractChoice(c.text, false).choices;
  assert.equal(choiceAnswerText(specs, c.picked.map((ids, i) => ({ ids, note: c.notes[i] }))), message);
  assert.deepEqual(specs.map((_, i) => chosenOptionIds(message, specs, i)), c.readBack ?? c.picked);
});

for (const c of choice.latest) test(`open question: ${c.name}`, () => {
  const messages = c.messages.map((m, i) => ({
    id: String(i), role: m.role === "report" ? "subagent_report" : m.role, content: m.text, status: m.running ? "running" : undefined,
  }));
  assert.equal(latestQuestion(messages)?.id ?? null, c.open === null ? null : String(c.open));
});

/** The console keeps "today" apart from the state and calls "later" "normal"; the phone has one word for each. */
function dueWord(item, now) {
  if (isDueTodayOpen(item, now)) return "today";
  const state = dueState(item, now);
  return state === "normal" ? "later" : state;
}

for (const c of todo.due) test(`due: ${c.name}`, () => {
  assert.equal(dueWord({ done: false, ...c.todo }, new Date(c.now)), c.state);
});

for (const c of todo.snoozed) test(`snoozed: ${c.name}`, () => {
  assert.equal(isSnoozedNow({ done: false, ...c.todo }, new Date(c.now)), c.snoozed);
});

for (const c of samples("reply-images").cases) test(`picture line: ${c.name}`, () => {
  assert.deepEqual(pictureLine(c.line), c.out);
});

const card = samples("todo-card");
for (const c of card.leads) test(`card lead: ${c.name}`, () => assert.deepEqual(cardLead({ lead: c.lead }, new Date(c.now)), c.out));
for (const c of card.parts) test(`card parts: ${c.name}`, () => assert.deepEqual(cardParts(c.card), c.out));
for (const c of card.targets) test(`card action target: ${c.name}`, () => assert.deepEqual(actionTarget(c.action), c.out));
