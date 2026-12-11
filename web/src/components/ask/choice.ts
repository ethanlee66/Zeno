import { tr } from "../../i18n";

export interface ChoiceOption { id: string; label: string; description?: string; }
export interface ChoiceSpec { question: string; options: ChoiceOption[]; }

const FENCE = "```zeno-choice";
const MAX_OPTIONS = 6;

function parseSpec(raw: string): ChoiceSpec | null {
  let doc: unknown;
  try { doc = JSON.parse(raw); } catch { return null; }
  if (!doc || typeof doc !== "object") return null;
  const d = doc as { question?: unknown; options?: unknown };
  if (!Array.isArray(d.options) || !d.options.length || d.options.length > MAX_OPTIONS) return null;
  const options: ChoiceOption[] = [];
  const ids = new Set<string>();
  for (const o of d.options) {
    if (!o || typeof o !== "object") return null;
    const { id, label, description } = o as Record<string, unknown>;
    if (typeof id !== "string" || typeof label !== "string") return null;
    const cleanId = id.trim(), cleanLabel = label.trim();
    if (!cleanId || !cleanLabel || ids.has(cleanId)) return null;
    ids.add(cleanId);
    options.push({ id: cleanId, label: cleanLabel, description: typeof description === "string" && description.trim() ? description.trim() : undefined });
  }
  return { question: typeof d.question === "string" ? d.question.trim() : "", options };
}

export function extractChoice(content: string, streaming: boolean): { body: string; choice: ChoiceSpec | null } {
  const at = content.lastIndexOf(FENCE);
  if (streaming) {
    if (at !== -1) return { body: content.slice(0, at).trimEnd(), choice: null };
    const lastNl = content.lastIndexOf("\n");
    const tail = content.slice(lastNl + 1);
    if (tail.startsWith("```") && FENCE.startsWith(tail)) return { body: content.slice(0, lastNl + 1).trimEnd(), choice: null };
    return { body: content, choice: null };
  }
  if (at === -1) return { body: content, choice: null };
  const after = content.slice(at + FENCE.length);
  const close = after.indexOf("```");
  if (close === -1 || after.slice(close + 3).trim() !== "") return { body: content, choice: null };
  const choice = parseSpec(after.slice(0, close).trim());
  return choice ? { body: content.slice(0, at).trimEnd(), choice } : { body: content, choice: null };
}

export const choiceReply = (option: ChoiceOption): string => tr().ask.choice.reply(option.id, option.label);

export function chosenOptionId(reply: string, choice: ChoiceSpec): string | null {
  // Accepts both locales' reply prefix (zh-CN 「选 A：…」, en "Choose A: …"), so history written in either still resolves.
  const m = reply.trim().match(/^(?:选|choose)\s*([^\s：:，,。.]+)/i); // i18n-ignore: matches the zh-CN reply prefix
  if (!m) return null;
  const want = m[1].toLowerCase();
  return choice.options.find((o) => o.id.toLowerCase() === want)?.id ?? null;
}
