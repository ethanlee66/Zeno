/** Questions of Zeno's with options: ```zeno-choice blocks at the very end of a reply. */

import type { Message } from "./chat.ts";
import { list, obj, str } from "./model.ts";

export interface Option {
  id: string;
  label: string;
  description: string;
  /** Checked from the start; only for `multi`. */
  selected: boolean;
}
export interface Choice {
  question: string;
  options: Option[];
  /** Any number of them can be checked. */
  multi: boolean;
}
/** The words an answer is written in; the same as in the console, which reads them back from the history as well. */
export interface AnswerWords {
  choiceReply: (id: string, label: string) => string;
  /** The head of a list of picked options. */
  choicesReply: (n: number) => string;
  choiceNote: (note: string) => string;
  choiceQuestion: (index: number, question: string) => string;
  choice: string;
}

const TICKS = "```";
const FENCE = "```zeno-choice";
/** Of a question with one answer. */
const MAX_OPTIONS = 6;
const oneLine = (v: unknown): string => str(v).replace(/\s+/g, " ").trim();

/** The option's number is shown and sent in front of its label; a label that brings it along does not repeat it. */
function withoutNumber(id: string, label: string): string {
  const rest = label.startsWith(id) ? /^\s*[.．、:：)）]\s*(\D.*)$/.exec(label.slice(id.length))?.[1] : undefined;
  return rest ?? label;
}

function parseChoice(raw: string): Choice | null {
  let doc: unknown;
  try {
    doc = JSON.parse(raw);
  } catch {
    return null;
  }
  const multi = obj(doc).multi === true;
  const options = list(obj(doc).options)
    .map(obj)
    .map((o) => ({
      id: str(o.id).trim(),
      label: withoutNumber(str(o.id).trim(), oneLine(o.label)),
      description: str(o.description).trim(),
      selected: multi && o.selected === true,
    }));
  const complete = options.every((o) => o.id && o.label);
  const distinct = new Set(options.map((o) => o.id)).size === options.length;
  if (!options.length || (!multi && options.length > MAX_OPTIONS) || !complete || !distinct) return null;
  return { question: oneLine(obj(doc).question), options, multi };
}

/** The last block, if nothing but space follows it. */
function lastChoice(text: string): { body: string; choice: Choice } | null {
  const at = text.lastIndexOf(FENCE);
  if (at < 0) return null;
  const after = text.slice(at + FENCE.length);
  const close = after.indexOf(TICKS);
  if (close < 0 || after.slice(close + TICKS.length).trim()) return null;
  const choice = parseChoice(after.slice(0, close));
  return choice && { body: text.slice(0, at).trimEnd(), choice };
}

const NONE: Choice[] = [];
/** Splits the blocks off, in the order they were written. One that can't be read stays in the text; while the reply grows
 *  they are hidden. */
export function splitChoices(text: string, growing: boolean): { body: string; choices: Choice[] } {
  if (growing) {
    const at = text.indexOf(FENCE);
    if (at >= 0) return { body: text.slice(0, at).trimEnd(), choices: NONE };
    const lineStart = text.lastIndexOf("\n") + 1;
    const tail = text.slice(lineStart);
    const mayBecomeOne = tail.startsWith(TICKS) && FENCE.startsWith(tail);
    return { body: mayBecomeOne ? text.slice(0, lineStart).trimEnd() : text, choices: NONE };
  }
  let body = text;
  const choices: Choice[] = [];
  for (let last = lastChoice(body); last; last = lastChoice(body)) {
    choices.unshift(last.choice);
    body = last.body;
  }
  return { body, choices: choices.length ? choices : NONE };
}

export interface Asked {
  /** Of the message with the questions. */
  key: string;
  choices: Choice[];
}
/** The questions of the newest reply that asks any, unless the owner wrote something since. A report leaves them open. */
export function latestQuestion(messages: readonly Message[]): Asked | null {
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i]!;
    if (m.role === "user") return null;
    if (m.role !== "assistant" || m.state === "running") continue;
    const { choices } = splitChoices(m.text, false);
    if (choices.length) return { key: m.key, choices };
  }
  return null;
}
/** For each message what the owner wrote next, which answers its questions; reports in between do not matter. */
export function answersOf(messages: readonly Message[]): (string | null)[] {
  let next: string | null = null;
  const answers: (string | null)[] = [];
  for (const m of [...messages].reverse()) {
    answers.push(next);
    if (m.role === "user") next = m.text;
  }
  return answers.reverse();
}

export const preselected = (choice: Choice | undefined): ReadonlySet<string> =>
  new Set(choice?.options.filter((o) => o.selected).map((o) => o.id));

/** The answer to one question: what was picked, with numbers and titles because the block itself is not kept, then what
 *  was typed. Empty when it says nothing. */
export function answerOf(choice: Choice, picked: ReadonlySet<string>, typed: string, words: AnswerWords): string {
  const options = choice.options.filter((o) => picked.has(o.id));
  const note = typed.trim();
  const [first] = options;
  if (!first) return note;
  const said = choice.multi
    ? [words.choicesReply(options.length), ...options.map((o) => `${o.id}. ${o.label}`)]
    : [words.choiceReply(first.id, first.label)];
  return [...said, ...(note ? [words.choiceNote(note)] : [])].join("\n");
}

/** One message with the answers to all questions of a reply. */
export const joinAnswers = (choices: readonly Choice[], answers: readonly string[], words: AnswerWords): string =>
  choices.length < 2
    ? (answers[0] ?? "")
    : choices.map((c, i) => `${words.choiceQuestion(i + 1, c.question || words.choice)}\n${answers[i] ?? ""}`).join("\n\n");

function pickedIn(choice: Choice, reply: string): Option[] {
  if (choice.multi) {
    const lines = new Set(reply.split("\n").map((l) => l.trim()));
    return choice.options.filter((o) => lines.has(`${o.id}. ${o.label}`));
  }
  const wanted = /^(?:选|choose)\s*([^\s：:，,。.]+)/i.exec(reply.trim())?.[1]?.toLowerCase();
  return choice.options.filter((o) => o.id.toLowerCase() === wanted);
}
/** What an answer picked for each question, in either language's wording. */
export function pickedOptions(reply: string, choices: readonly Choice[]): Option[][] {
  const [only] = choices;
  if (choices.length === 1 && only) return [pickedIn(only, reply)];
  let from = 0;
  const starts = choices.map(({ question }) => {
    const at = question ? reply.indexOf(question, from) : -1;
    if (at < 0) return -1;
    from = at + question.length;
    return from;
  });
  return choices.map((c, i) => {
    const start = starts[i] ?? -1;
    if (start < 0) return [];
    const next = starts.slice(i + 1).find((s) => s >= 0);
    const part = reply.slice(start, next);
    return pickedIn(c, part.slice(part.indexOf("\n") + 1));
  });
}
