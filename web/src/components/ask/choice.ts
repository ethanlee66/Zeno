import { tr } from "../../i18n";

export interface ChoiceOption { id: string; label: string; description?: string; /** Ticked from the start (`multi` only). */ selected?: boolean; }
export interface ChoiceSpec { question: string; options: ChoiceOption[]; /** Several options can be picked and are sent together. */ multi?: boolean; }
/** The owner's answer to one question: picked options, own words, or both. */
export interface ChoiceAnswer { ids: string[]; note: string; }

const FENCE = "```zeno-choice";
/** Only for a question with one answer; a `multi` list may be as long as it needs to be. */
const MAX_SINGLE_OPTIONS = 6;

const oneLine = (raw: string) => raw.replace(/\s+/g, " ").trim();

/** The option's number is shown and sent in front of its label; a label that brings it along does not repeat it. */
function withoutNumber(id: string, label: string): string {
  const rest = label.startsWith(id) ? /^\s*[.．、:：)）]\s*(\D.*)$/.exec(label.slice(id.length))?.[1] : undefined; // i18n-ignore: list separators
  return rest ?? label;
}

function parseSpec(raw: string): ChoiceSpec | null {
  let doc: unknown;
  try { doc = JSON.parse(raw); } catch { return null; }
  if (!doc || typeof doc !== "object") return null;
  const d = doc as { question?: unknown; options?: unknown; multi?: unknown };
  const multi = d.multi === true;
  if (!Array.isArray(d.options) || !d.options.length || (!multi && d.options.length > MAX_SINGLE_OPTIONS)) return null;
  const options: ChoiceOption[] = [];
  const ids = new Set<string>();
  for (const o of d.options) {
    if (!o || typeof o !== "object") return null;
    const { id, label, description, selected } = o as Record<string, unknown>;
    if (typeof id !== "string" || typeof label !== "string") return null;
    const cleanId = id.trim(), cleanLabel = withoutNumber(cleanId, oneLine(label));
    if (!cleanId || !cleanLabel || ids.has(cleanId)) return null;
    ids.add(cleanId);
    options.push({
      id: cleanId, label: cleanLabel, description: typeof description === "string" && description.trim() ? description.trim() : undefined,
      ...(multi && selected === true ? { selected: true } : {}),
    });
  }
  return { question: typeof d.question === "string" ? oneLine(d.question) : "", options, ...(multi ? { multi } : {}) };
}

/** The question block `content` ends with, or null when it ends with anything else. */
function lastBlock(content: string): { body: string; choice: ChoiceSpec } | null {
  const at = content.lastIndexOf(FENCE);
  if (at === -1) return null;
  const after = content.slice(at + FENCE.length);
  const close = after.indexOf("```");
  if (close === -1 || after.slice(close + 3).trim() !== "") return null;
  const choice = parseSpec(after.slice(0, close).trim());
  return choice && { body: content.slice(0, at).trimEnd(), choice };
}

/** Splits a reply into its text and the questions it ends with (several blocks in a row = several questions). */
export function extractChoice(content: string, streaming: boolean): { body: string; choices: ChoiceSpec[] } {
  const choices: ChoiceSpec[] = [];
  let body = content;
  if (streaming) {
    const at = content.lastIndexOf(FENCE);
    if (at !== -1) body = content.slice(0, at).trimEnd();
    else {
      const lastNl = content.lastIndexOf("\n");
      const tail = content.slice(lastNl + 1);
      if (!tail.startsWith("```") || !FENCE.startsWith(tail)) return { body, choices };
      body = content.slice(0, lastNl + 1).trimEnd();
    }
  }
  for (let block = lastBlock(body); block; block = lastBlock(body)) {
    choices.unshift(block.choice);
    body = block.body;
  }
  return { body, choices: streaming ? [] : choices };
}

/**
 * The questions of the latest reply that asks any, unless the owner wrote something since. `lastReplyOnly`: a later reply
 * without one closes them, as in a crew, where every report of the lead says where the job is now.
 */
export function latestQuestion(messages: ReadonlyArray<{ id: string; role: string; content: string; status?: string }>, lastReplyOnly = false): { id: string; specs: ChoiceSpec[] } | null {
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i];
    if (m.role === "user") return null;
    if (m.role !== "assistant" || m.status === "running") continue;
    const choices = m.content.includes(FENCE) ? extractChoice(m.content, false).choices : [];
    if (choices.length) return { id: m.id, specs: choices };
    if (lastReplyOnly) return null;
  }
  return null;
}

export const choiceReply = (option: ChoiceOption): string => tr().ask.choice.reply(option.id, option.label);

function answerText(spec: ChoiceSpec, { ids, note }: ChoiceAnswer): string {
  const t = tr().ask.choice;
  const picked = spec.options.filter((o) => ids.includes(o.id));
  if (!picked.length) return note.trim();
  const head = spec.multi
    ? [t.replyMulti(picked.length), ...picked.map((o) => `${o.id}. ${o.label}`)].join("\n")
    : choiceReply(picked[0]);
  return note.trim() ? `${head}\n${t.replyNote(note.trim())}` : head;
}

/** The message sent for the answers. Question blocks are dropped from the history, so it names every number and title. */
export function choiceAnswerText(specs: ChoiceSpec[], answers: ChoiceAnswer[]): string {
  if (specs.length === 1) return answerText(specs[0], answers[0]);
  const t = tr().ask.choice;
  return specs.map((s, i) => `${t.replyQuestion(i + 1, s.question || t.fallbackQuestion)}\n${answerText(s, answers[i])}`).join("\n\n");
}

/** What `reply` picked for question `index` of `specs`; empty when it was answered in other words. */
export function chosenOptionIds(reply: string, specs: ChoiceSpec[], index = 0): string[] {
  const spec = specs[index];
  let part = reply;
  if (specs.length > 1) {
    // Read in order, because two questions may have the same title.
    let from = 0;
    const starts = specs.map(({ question }) => {
      const at = question ? reply.indexOf(question, from) : -1;
      if (at === -1) return -1;
      from = at + question.length;
      return from;
    });
    if (starts[index] === -1) return [];
    part = reply.slice(starts[index], starts.slice(index + 1).find((s) => s !== -1));
    part = part.slice(part.indexOf("\n") + 1);
  }
  if (spec.multi) {
    const lines = new Set(part.split("\n").map((l) => l.trim()));
    return spec.options.filter((o) => lines.has(`${o.id}. ${o.label}`)).map((o) => o.id);
  }
  // Accepts both locales' reply prefix (zh-CN 「选 A：…」, en "Choose A: …"), so history written in either still resolves.
  const m = part.trim().match(/^(?:选|choose)\s*([^\s：:，,。.]+)/i); // i18n-ignore: matches the zh-CN reply prefix
  if (!m) return [];
  const want = m[1].toLowerCase();
  return spec.options.filter((o) => o.id.toLowerCase() === want).map((o) => o.id);
}

/** Option for a pressed digit: the one carrying that number, else the one at that position. */
export function optionForDigit(spec: ChoiceSpec, digit: number): ChoiceOption | undefined {
  return spec.options.find((o) => o.id === String(digit)) ?? (spec.options.some((o) => /^\d+$/.test(o.id)) ? undefined : spec.options[digit - 1]);
}

/** A bare "ok" typed under a plan. It never approves: only the option does. */
export const isApprovalWord = (text: string): boolean =>
  /^(?:批准|同意|可以|没问题|好的?|行|通过|ok(?:ay)?|yes|approved?|lgtm|go(?: ahead)?)(?:[，,\s]*(?:按方案做|做吧|开始吧?|执行吧?|了|吧))?[\s。.!！~～]*$/i.test(text.trim()); // i18n-ignore: matches the owner's zh-CN wording
