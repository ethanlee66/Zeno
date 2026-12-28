/// <reference types="node" />
/** The console's samples (web/tests/shared), which its own tests read too: both must agree on them. */
process.env.TZ = "Asia/Tokyo"; // The samples' offset; both sides show a to-do's own clock.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { stringsFor } from "../i18n.ts";
import { message, type Message } from "./chat.ts";
import { answerOf, joinAnswers, latestQuestion, pickedOptions, splitChoices, type Choice } from "./choice.ts";
import { pictureLine } from "./replyImages.ts";
import { actionTarget, cardLead, cardParts, parseTodoCard } from "./todoCard.ts";
import { dueState, isSnoozed, parseTodo, type Todo } from "./todos.ts";

const samples = (name: string) => JSON.parse(readFileSync(new URL(`../../../web/tests/shared/${name}.json`, import.meta.url), "utf8"));
const choice: {
  read: { name: string; text: string; streaming?: boolean; body: string; questions: Choice[] }[];
  answers: { name: string; text: string; picked: string[][]; notes: string[]; message: Record<"zh-CN" | "en", string>; readBack?: string[][] }[];
  latest: { name: string; messages: { role: "user" | "assistant" | "report"; text: string; running?: boolean }[]; open: number | null }[];
} = samples("choice");
const todo: {
  due: { name: string; todo: object; now: string; state: string | null }[];
  snoozed: { name: string; todo: object; now: string; snoozed: boolean }[];
} = samples("todo-due");
const pictures: { cases: { name: string; line: string; out: object | null }[] } = samples("reply-images");
const todoOf = (raw: object): Todo => parseTodo({ id: "t", ...raw }, "work")!;

for (const c of choice.read)
  test(`choice: ${c.name}`, () => {
    const { body, choices } = splitChoices(c.text, c.streaming ?? false);
    assert.deepEqual({ body, questions: choices }, { body: c.body, questions: c.questions });
  });

for (const c of choice.answers)
  for (const locale of ["zh-CN", "en"] as const)
    test(`answer (${locale}): ${c.name}`, () => {
      const words = stringsFor(locale).chat;
      const { choices } = splitChoices(c.text, false);
      const answers = choices.map((q, i) => answerOf(q, new Set(c.picked[i]), c.notes[i] ?? "", words));
      assert.equal(joinAnswers(choices, answers, words), c.message[locale]);
      assert.deepEqual(pickedOptions(c.message[locale], choices).map((o) => o.map((x) => x.id)), c.readBack ?? c.picked);
    });

for (const c of choice.latest)
  test(`open question: ${c.name}`, () => {
    const all: Message[] = c.messages.map((m, i) => message(m.role, m.text, { key: String(i), ...(m.running ? { state: "running" } : {}) }));
    assert.equal(latestQuestion(all)?.key ?? null, c.open === null ? null : String(c.open));
  });

for (const c of todo.due) test(`due: ${c.name}`, () => assert.equal(dueState(todoOf(c.todo), Date.parse(c.now)), c.state));

for (const c of todo.snoozed) test(`snoozed: ${c.name}`, () => assert.equal(isSnoozed(todoOf(c.todo), Date.parse(c.now)), c.snoozed));

for (const c of pictures.cases) test(`pictures: ${c.name}`, () => assert.deepEqual(pictureLine(c.line), c.out));

const card: {
  leads: { name: string; lead: object; now: string; out: object }[];
  parts: { name: string; card: object; out: object }[];
  targets: { name: string; action: object; out: object }[];
} = samples("todo-card");
const cardOf = (raw: object) => parseTodoCard({ body: "asks something", ...raw })!;

for (const c of card.leads)
  test(`card lead: ${c.name}`, () => assert.deepEqual(cardLead(cardOf({ lead: c.lead }), Date.parse(c.now)), c.out));

for (const c of card.parts) test(`card parts: ${c.name}`, () => assert.deepEqual(cardParts(cardOf(c.card)), c.out));

for (const c of card.targets)
  test(`card target: ${c.name}`, () => assert.deepEqual(actionTarget(cardOf({ actions: [c.action] }).actions[0]!), c.out));
