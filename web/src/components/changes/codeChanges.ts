import type { ChangedFile, ChangedRepo, ChangesApp, DiffHunk } from "../../types";

/** A longer first file starts closed, so the list of files stays in view. */
const MAX_OPEN_LINES = 200;

export const fileKey = (repoId: string, file: ChangedFile): string => `${repoId}:${file.path}`;

export interface ChangesTotals { files: number; additions: number; deletions: number }

export function changesTotals(repos: ChangedRepo[]): ChangesTotals {
  const sum = (of: (r: ChangedRepo) => number) => repos.reduce((n, r) => n + of(r), 0);
  return { files: sum((r) => r.total_files), additions: sum((r) => r.additions), deletions: sum((r) => r.deletions) };
}

/** The files that start open: the first one that can be read here, unless it is long. */
export function openAtFirst(repos: ChangedRepo[]): string[] {
  for (const repo of repos) {
    const file = repo.files.find((f) => f.view === "text");
    if (file) return (file.additions ?? 0) + (file.deletions ?? 0) <= MAX_OPEN_LINES ? [fileKey(repo.id, file)] : [];
  }
  return [];
}

export function splitPath(path: string): { dir: string; name: string } {
  const cut = path.lastIndexOf("/") + 1;
  return { dir: path.slice(0, cut), name: path.slice(cut) };
}

/** The app of the main button: the last one chosen while it is still there, else an editor, else any. */
export const pickApp = (apps: ChangesApp[], lastId: string): ChangesApp | undefined =>
  apps.find((a) => a.id === lastId) ?? apps.find((a) => a.kind === "editor") ?? apps[0];

export type DiffRow =
  | { kind: "gap"; hidden: number; heading: string }
  | { kind: "line"; sign: " " | "-" | "+"; old: number | null; new: number | null; text: string };

/** Hunks as table rows with line numbers, and a row for the unchanged lines left out before a hunk. */
export function diffRows(hunks: DiffHunk[]): DiffRow[] {
  const rows: DiffRow[] = [];
  let oldNext = 1, newNext = 1;
  for (const hunk of hunks) {
    // git gives a side without lines the number of the line before it, so only a side with lines can be counted from.
    const hasOld = hunk.lines.some(([sign]) => sign !== "+");
    const hidden = Math.max(0, hasOld ? hunk.old_start - oldNext : hunk.new_start - newNext);
    if (hidden > 0 || rows.length > 0) rows.push({ kind: "gap", hidden, heading: hunk.heading });
    oldNext = hunk.old_start;
    newNext = hunk.new_start;
    for (const [sign, text] of hunk.lines) {
      rows.push({ kind: "line", sign, old: sign === "+" ? null : oldNext++, new: sign === "-" ? null : newNext++, text });
    }
    if (!hasOld) oldNext = hunk.old_start + 1;
    if (hunk.lines.every(([sign]) => sign === "-")) newNext = hunk.new_start + 1;
  }
  return rows;
}
