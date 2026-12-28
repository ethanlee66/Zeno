import { memo } from "react";
import { ChevronRight, TriangleAlert } from "lucide-react";
import { LineCounts } from "../components/changes/LineCounts";
import { useT, type Messages } from "../i18n";
import type { ChangedFile, ChangedRepo } from "../types";
import { cn } from "../utils/cn";
import { fileKey, openRows, type TreeRow } from "./files";

const ROW_CLS = "flex w-full items-center gap-1.5 rounded-md py-1 pr-2 text-left text-xs focus-visible:shadow-[inset_0_0_0_2px_var(--focus-outline)] focus-visible:outline-none";
const indent = (depth: number) => ({ paddingLeft: 8 + depth * 14 });

/** Brings the file on screen into view; the keyboard goes along when it is in the list. */
function followCurrent(row: HTMLElement | null) {
  if (!row) return;
  row.scrollIntoView({ block: "nearest" });
  if (document.activeElement?.closest("[data-file-tree]")) row.focus({ preventScroll: true });
}

/** Why a repository is listed without files. */
function noFilesNote(repo: ChangedRepo, t: Messages["changes"]): string | null {
  if (repo.merged) return repo.removed ? t.merged(repo.target) + t.removed : t.merged(repo.target);
  if (repo.error === "no_base") return t.noBase;
  return repo.error ? t.gitFailed : null;
}

export interface RepoFilesProps {
  repo: ChangedRepo;
  /** The files that match the filter, by folder. */
  rows: TreeRow[];
  current: string | null;
  /** Folders the owner closed, as `<repo id>:<path>`. */
  closed: string[];
  onPick: (key: string) => void;
  onToggleFolder: (key: string) => void;
}

/** One repository in the list: what it is compared with, and its changed files by folder. */
export const RepoFiles = memo(function RepoFiles({ repo, rows, current, closed, onPick, onToggleFolder }: RepoFilesProps) {
  const t = useT().changes;
  const target = repo.error || repo.merged ? null : repo.target;
  let branch = repo.branch;
  if (target) branch = branch ? t.branchAgainst(branch, target) : t.against(target);
  const notListed = repo.total_files - repo.files.length;
  const note = noFilesNote(repo, t);
  return (
    <section aria-label={repo.name} className="space-y-1.5">
      <div className="space-y-0.5 px-2 text-xs text-ink-3 [overflow-wrap:anywhere]">
        <h2 className="font-semibold text-ink">{repo.name}</h2>
        <p>{[branch, repo.uncommitted > 0 && t.uncommitted(repo.uncommitted)].filter(Boolean).join(" · ")}</p>
        {note && <p className="text-ink-2">{note}</p>}
        {!repo.isolated && !repo.error && (
          <p className="flex items-start gap-1.5 text-amber-700"><TriangleAlert className="mt-px h-3.5 w-3.5 shrink-0" aria-hidden="true" />{t.inPlace}</p>
        )}
      </div>
      <ul data-file-tree="">
        {openRows(rows, (folder) => closed.includes(`${repo.id}:${folder}`)).map((row) => {
          if (row.kind === "folder") {
            const key = `${repo.id}:${row.path}`, open = !closed.includes(key);
            return (
              <li key={row.path}>
                <button type="button" aria-expanded={open} onClick={() => onToggleFolder(key)} style={indent(row.depth)} className={cn(ROW_CLS, "text-ink-3 hover:bg-hover-2")}>
                  <ChevronRight className={cn("h-3 w-3 shrink-0 transition-transform motion-reduce:transition-none", open && "rotate-90")} aria-hidden="true" />
                  <span className="min-w-0 truncate" title={row.path}>{row.name}</span>
                </button>
              </li>
            );
          }
          const id = fileKey(repo.id, row.file);
          return <FileRow key={row.file.path} id={id} file={row.file} name={row.name} depth={row.depth} selected={id === current} onPick={onPick} />;
        })}
      </ul>
      {!repo.error && notListed > 0 && <p className="px-2 text-xs text-ink-3">{t.notListed(notListed)}</p>}
    </section>
  );
});

interface FileRowProps { id: string; file: ChangedFile; name: string; depth: number; selected: boolean; onPick: (id: string) => void }

/** Memoised: going from file to file changes two rows out of hundreds. */
const FileRow = memo(function FileRow({ id, file, name, depth, selected, onPick }: FileRowProps) {
  const t = useT().changes;
  return (
    <li>
      <button
        ref={selected ? followCurrent : undefined}
        type="button" aria-current={selected || undefined} onClick={() => onPick(id)} style={indent(depth + 1)}
        className={cn(ROW_CLS, selected ? "bg-pill font-medium text-ink" : "text-ink-2 hover:bg-hover-2")}
      >
        <span className={cn("min-w-0 flex-1 truncate", file.status === "deleted" && "line-through")} title={file.path}>{name}</span>
        {file.status !== "modified" && <span className="shrink-0 font-normal text-ink-3">{t.status[file.status]}</span>}
        {file.additions !== null && file.deletions !== null && <LineCounts additions={file.additions} deletions={file.deletions} />}
      </button>
    </li>
  );
});
