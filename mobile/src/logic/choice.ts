/** A question of Zeno's with buttons: a ```zeno-choice block at the very end of a reply. Same rules as the console. */

import { list, obj, str } from "./model.ts";

export interface Option {
  id: string;
  label: string;
  description: string;
}
export interface Choice {
  question: string;
  options: Option[];
}

const FENCE = "```zeno-choice";
const MAX_OPTIONS = 6;

function parseChoice(raw: string): Choice | null {
  let doc: unknown;
  try {
    doc = JSON.parse(raw);
  } catch {
    return null;
  }
  const options = list(obj(doc).options)
    .map(obj)
    .map((o) => ({ id: str(o.id).trim(), label: str(o.label).trim(), description: str(o.description).trim() }));
  const complete = options.every((o) => o.id && o.label);
  const distinct = new Set(options.map((o) => o.id)).size === options.length;
  if (!options.length || options.length > MAX_OPTIONS || !complete || !distinct) return null;
  return { question: str(obj(doc).question).trim(), options };
}

/** Splits the block off. A block that can't be read stays in the text; while the reply grows it is hidden. */
export function splitChoice(text: string, growing: boolean): { body: string; choice: Choice | null } {
  const at = text.lastIndexOf(FENCE);
  if (growing) {
    if (at >= 0) return { body: text.slice(0, at).trimEnd(), choice: null };
    const lineStart = text.lastIndexOf("\n") + 1;
    const tail = text.slice(lineStart);
    const mayBecomeOne = tail.startsWith("```") && FENCE.startsWith(tail);
    return { body: mayBecomeOne ? text.slice(0, lineStart).trimEnd() : text, choice: null };
  }
  if (at < 0) return { body: text, choice: null };
  const after = text.slice(at + FENCE.length);
  const close = after.indexOf("```");
  if (close < 0 || after.slice(close + 3).trim()) return { body: text, choice: null };
  const choice = parseChoice(after.slice(0, close));
  return choice ? { body: text.slice(0, at).trimEnd(), choice } : { body: text, choice: null };
}

/** The option an answer picked, in either language's wording. */
export function chosenOption(reply: string, choice: Choice): string | null {
  const wanted = /^(?:选|choose)\s*([^\s：:，,。.]+)/i.exec(reply.trim())?.[1]?.toLowerCase();
  return choice.options.find((o) => o.id.toLowerCase() === wanted)?.id ?? null;
}
