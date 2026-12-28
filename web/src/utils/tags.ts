import type { TodoItem } from "../types";

// `#tag` labels are parsed by the backend (`todos::parse_tags`) into `TodoItem.tags`, and the title without them comes
// as `TodoItem.text_untagged`; the console never re-implements the grammar, it only filters by the labels.

export const sameTag = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();
export const hasTag = (t: Pick<TodoItem, "tags">, tag: string) => (t.tags ?? []).some((x) => sameTag(x, tag));
