import type { ChangedFile, ChangesApp, DiffHunk } from "../types";

export const fileKey = (repoId: string, file: ChangedFile): string => `${repoId}:${file.path}`;

export type TreeRow =
  | { kind: "folder"; path: string; name: string; depth: number }
  | { kind: "file"; file: ChangedFile; name: string; depth: number };

interface Folder { path: string; name: string; folders: Map<string, Folder>; files: ChangedFile[] }

/** Files as the rows of a folder tree, folders first. A folder that only holds another one shares its row. */
export function treeRows(files: ChangedFile[]): TreeRow[] {
  const top: Folder = { path: "", name: "", folders: new Map(), files: [] };
  for (const file of files) {
    let at = top;
    for (const name of file.path.split("/").slice(0, -1)) {
      let next = at.folders.get(name);
      if (!next) at.folders.set(name, next = { path: `${at.path}${name}/`, name, folders: new Map(), files: [] });
      at = next;
    }
    at.files.push(file);
  }
  const rows: TreeRow[] = [];
  const add = (folder: Folder, depth: number) => {
    for (let sub of folder.folders.values()) {
      let name = sub.name;
      while (sub.files.length === 0 && sub.folders.size === 1) {
        [sub] = sub.folders.values();
        name += `/${sub.name}`;
      }
      rows.push({ kind: "folder", path: sub.path, name, depth });
      add(sub, depth + 1);
    }
    for (const file of folder.files) rows.push({ kind: "file", file, name: splitPath(file.path).name, depth });
  };
  add(top, 0);
  return rows;
}

/** The rows left when the content of closed folders is hidden. */
export function openRows(rows: TreeRow[], isClosed: (folder: string) => boolean): TreeRow[] {
  let hiddenBelow = Infinity;
  return rows.filter((row) => {
    if (row.depth > hiddenBelow) return false;
    hiddenBelow = row.kind === "folder" && isClosed(row.path) ? row.depth : Infinity;
    return true;
  });
}

/** The files whose path, also the one before a rename, contains every word of `query`. */
export function filterFiles(files: ChangedFile[], query: string): ChangedFile[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return files;
  return files.filter((f) => {
    const text = `${f.path} ${f.old_path ?? ""}`.toLowerCase();
    return words.every((w) => text.includes(w));
  });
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
