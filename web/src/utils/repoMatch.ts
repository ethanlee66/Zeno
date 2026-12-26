import type { DomainRepo } from "../types";

const WORD = /[a-z0-9_-]/;

/** `term` stands in `text` (both lower case) on its own, not as part of a longer name such as a backup folder. */
function standsAlone(text: string, term: string): boolean {
  for (let i = text.indexOf(term); term && i >= 0; i = text.indexOf(term, i + 1)) {
    if (!WORD.test(text[i - 1] ?? " ") && !WORD.test(text[i + term.length] ?? " ")) return true;
  }
  return false;
}

/** The repository `text` names in full, by its remote or its name; keywords are too vague to count. Null when it names none, or several. */
export function namedRepo(text: string, repos: DomainRepo[]): DomainRepo | null {
  const hay = text.toLowerCase();
  const existing = repos.filter((r) => r.exists);
  const byRemote = existing.filter((r) => standsAlone(hay, r.cnb_repo?.trim().toLowerCase() ?? ""));
  const hits = byRemote.length ? byRemote : existing.filter((r) => standsAlone(hay, r.name.trim().toLowerCase()));
  return hits.length === 1 ? hits[0] : null;
}
