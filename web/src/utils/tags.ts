import type { TodoItem } from "../types";

// `#tag` labels are parsed by the backend (`todos::parse_tags`) into `TodoItem.tags`, and the title without them comes
// as `TodoItem.text_untagged`; the console never re-implements the grammar, it only filters by the labels.

export const sameTag = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();
export const hasTag = (t: Pick<TodoItem, "tags">, tag: string) => (t.tags ?? []).some((x) => sameTag(x, tag));

/** Distinct tags (first spelling wins) with how many of `todos` carry each, most used first. */
export function tagCounts(todos: Array<Pick<TodoItem, "tags">>): Array<{ tag: string; count: number }> {
  const m = new Map<string, { tag: string; count: number }>();
  for (const t of todos) {
    for (const tag of t.tags ?? []) {
      const k = tag.toLowerCase();
      const e = m.get(k);
      if (e) e.count++;
      else m.set(k, { tag, count: 1 });
    }
  }
  return [...m.values()].sort((a, b) => b.count - a.count || a.tag.localeCompare(b.tag));
}
