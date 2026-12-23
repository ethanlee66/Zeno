import type { Messages } from "../../i18n";
import type { FactKind, LearnedHabit, MemoryFact } from "../../memoryTypes";

/** Groups of the memory list, by what a line means to the owner; the order here is the display order. */
export const GROUP_IDS = ["ruling", "agreements", "commitments", "known", "archived"] as const;
export type GroupId = (typeof GROUP_IDS)[number];
export type MemoryRowItem =
  | { type: "fact"; fact: MemoryFact; index: number }
  | { type: "habit"; habit: LearnedHabit };
export interface MemoryGroup { id: GroupId; rows: MemoryRowItem[]; }

/** Kinds that must stay in the domain file (always injected); the backend refuses to split them. */
const STANDING: (FactKind | null)[] = ["pref", "rule", "commit", "conflict"];

export const factKey = (f: MemoryFact, i: number) => `${f.target}:${f.archived ? "a" : "l"}:${f.id ?? `#${i}`}`;
export const habitKey = (h: LearnedHabit) => `habit:${h.id}`;
export const splittable = (f: MemoryFact) => !!f.id && f.editable && !f.archived && !f.page && !f.link && !STANDING.includes(f.kind);

function groupOf(f: MemoryFact): GroupId {
  if (f.archived) return "archived";
  if (f.conflict || f.kind === "conflict") return "ruling";
  if (f.kind === "pref" || f.kind === "rule" || f.target === "soul" || f.target === "decisions") return "agreements";
  return f.kind === "commit" ? "commitments" : "known";
}

/** Non-empty groups in display order. Lines keep their file order, except that agreements start with the learned
 *  habits and end with the persona. */
export function buildGroups(facts: [MemoryFact, number][], habits: LearnedHabit[], stoppedHabits: LearnedHabit[]): MemoryGroup[] {
  const habitRows = (list: LearnedHabit[]): MemoryRowItem[] => list.map((habit) => ({ type: "habit", habit }));
  const factRows = (id: GroupId, keep: (f: MemoryFact) => boolean = () => true): MemoryRowItem[] =>
    facts.filter(([f]) => groupOf(f) === id && keep(f)).map(([fact, index]) => ({ type: "fact", fact, index }));
  const rows: Record<GroupId, MemoryRowItem[]> = {
    ruling: factRows("ruling"),
    agreements: [
      ...habitRows(habits),
      ...factRows("agreements", (f) => f.target !== "soul"),
      ...factRows("agreements", (f) => f.target === "soul"),
    ],
    commitments: factRows("commitments"),
    known: factRows("known"),
    archived: [...factRows("archived"), ...habitRows(stoppedHabits)],
  };
  return GROUP_IDS.map((id) => ({ id, rows: rows[id] })).filter((g) => g.rows.length > 0);
}

/** Text of a row. An index line starts with its page path (`[[people/…]]`), which the page toggle already stands for. */
export function rowText(f: MemoryFact): string {
  return (f.link && f.text.replace(/^\[\[[^\]]+\]\]\s*/, "")) || f.text;
}

/** Short label of the left column. */
export function shortKind(labels: Messages["memory"]["labels"]["shortKind"], f: MemoryFact): string {
  if (f.conflict || f.kind === "conflict") return labels.conflict;
  if (f.target === "soul") return labels.soul;
  if (f.kind === "pref" || f.kind === "rule" || f.kind === "commit") return labels[f.kind];
  if (f.section.trim().startsWith("基本档案")) return labels.profile; // i18n-ignore: fixed section header in memory files
  return labels[f.kind ?? (f.target === "decisions" ? "rule" : "fact")];
}

export interface PipeRecord { date: string; actor: string; main: string; detail?: string; }

/** Parse table-like decision log lines such as `2026-12-03 | System | main | detail`. */
export function parsePipeRecord(text: string): PipeRecord | null {
  if (!/^\d{4}-\d{2}-\d{2}\s*\|/.test(text)) return null;
  const parts: string[] = [];
  let cur = "", inCode = false;
  for (let i = 0; i < text.length; i++) {
    const ch = text[i];
    if (ch === "`") { inCode = !inCode; cur += ch; }
    else if (ch === "|" && !inCode) { parts.push(cur.trim()); cur = ""; }
    else cur += ch;
  }
  parts.push(cur.trim());
  if (parts.length < 3) return null;
  const [date, actor, main, ...rest] = parts;
  if (!main) return null;
  const detail = rest.filter(Boolean).join(" · ");
  return { date, actor, main, detail: detail || undefined };
}
