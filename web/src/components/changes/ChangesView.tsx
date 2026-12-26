import { memo, useCallback, useId, type ReactNode } from "react";
import { ChevronRight, TriangleAlert } from "lucide-react";
import { useT } from "../../i18n";
import type { ChangedFile, ChangedRepo } from "../../types";
import { cn } from "../../utils/cn";
import type { SessionScope } from "../../utils/sessionScope";
import type { ToastFn } from "../../utils/useTodoActions";
import { fileKey, splitPath } from "./codeChanges";
import { FileDiff } from "./FileDiff";
import { LineCounts } from "./LineCounts";
import { OpenInApp } from "./OpenInApp";
import type { CodeChanges } from "./useCodeChanges";

/** The changed files of a session, by repository. Read-only: merging and pushing are asked for in the message box. */
export function ChangesView({ changes, onToast }: { changes: CodeChanges; onToast?: ToastFn }) {
  const t = useT().changes;
  // Opened from the line in the conversation, which cannot hold the keyboard focus any more.
  const takeFocus = useCallback((el: HTMLDivElement | null) => {
    const at = document.activeElement;
    if (el && (!at || at === document.body || at.closest("[inert]"))) el.focus({ preventScroll: true });
  }, []);
  return (
    <div ref={takeFocus} tabIndex={-1} role="region" aria-label={t.changes} className="beautiful-ui absolute inset-0 overflow-y-auto px-4 py-5 focus-visible:outline-none sm:px-8">
      <div className="mx-auto max-w-[960px] space-y-7">
        {changes.repos.map((repo) => <RepoChanges key={repo.id} repo={repo} changes={changes} onToast={onToast} />)}
      </div>
    </div>
  );
}

function RepoChanges({ repo, changes, onToast }: { repo: ChangedRepo; changes: CodeChanges; onToast?: ToastFn }) {
  const t = useT().changes;
  if (repo.merged) {
    return (
      <p className="text-sm text-ink">
        {changes.repos.length > 1 && <span className="text-ink-3">{repo.name} · </span>}
        {t.merged(repo.target)}{repo.removed && t.removed}
      </p>
    );
  }
  const target = repo.error ? null : repo.target;
  let branch = repo.branch;
  if (target) branch = branch ? t.branchAgainst(branch, target) : t.against(target);
  const notListed = repo.total_files - repo.files.length;
  return (
    <section aria-label={repo.name} className="space-y-2.5">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
        <div className="min-w-0 flex-1 basis-60">
          {repo.error
            ? <p className="text-sm text-ink">{repo.error === "no_base" ? t.noBase : t.gitFailed}</p>
            : <p className="text-sm text-ink"><span className="font-semibold">{t.files(repo.total_files)}</span> <LineCounts additions={repo.additions} deletions={repo.deletions} /></p>}
          <p className="text-xs text-ink-3 [overflow-wrap:anywhere]">
            {[repo.name, branch, repo.uncommitted > 0 && t.uncommitted(repo.uncommitted)].filter(Boolean).join(" · ")}
          </p>
        </div>
        {!repo.removed && <OpenInApp scope={changes.scope} repo={repo.id} apps={changes.apps} onToast={onToast} />}
      </div>
      {!repo.isolated && !repo.error && (
        <p className="flex items-start gap-1.5 text-xs text-amber-700"><TriangleAlert className="mt-px h-3.5 w-3.5 shrink-0" aria-hidden="true" />{t.inPlace}</p>
      )}
      {repo.base !== null && repo.files.length > 0 && (
        <ul className="space-y-2">
          {repo.files.map((file) => {
            const id = fileKey(repo.id, file);
            return (
              <li key={file.path}>
                <FileChanges
                  id={id} scope={changes.scope} repo={repo.id} base={repo.base ?? ""} end={repo.end} file={file}
                  open={file.view === "text" && changes.openFiles.includes(id)} onToggle={changes.toggleFile}
                />
              </li>
            );
          })}
        </ul>
      )}
      {!repo.error && notListed > 0 && <p className="text-xs text-ink-3">{t.notListed(notListed)}</p>}
    </section>
  );
}

const ROW_CLS = "flex w-full items-start gap-2 px-3 py-2 text-left text-sm";

interface FileChangesProps {
  id: string; scope: SessionScope; repo: string; base: string; end: string | null;
  file: ChangedFile; open: boolean; onToggle: (id: string) => void;
}

/** Memoised: typing in the message box renders the view again, and there may be hundreds of files. */
const FileChanges = memo(function FileChanges({ id, scope, repo, base, end, file, open, onToggle }: FileChangesProps) {
  const t = useT().changes;
  const bodyId = useId();
  const readable = file.view === "text";

  const row: ReactNode = (
    <>
      <ChevronRight className={cn("mt-1 h-3 w-3 shrink-0 text-ink-3 transition-transform motion-reduce:transition-none", open && "rotate-90", !readable && "invisible")} aria-hidden="true" />
      <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">
        {file.old_path && <span className="text-ink-3">{file.old_path} → </span>}
        <PathText path={file.path} />
      </span>
      <span className="flex shrink-0 flex-wrap items-center justify-end gap-x-2 *:leading-5">
        {file.view !== "text" && <span className="text-xs text-ink-3">{t.notShown[file.view]}</span>}
        {file.status !== "modified" && <span className="text-xs text-ink-2">{t.status[file.status]}</span>}
        {file.additions !== null && file.deletions !== null && <LineCounts additions={file.additions} deletions={file.deletions} />}
      </span>
    </>
  );
  return (
    <div className="overflow-hidden rounded-xl border border-line bg-surface">
      {readable ? (
        <button
          type="button" aria-expanded={open} aria-controls={open ? bodyId : undefined} onClick={() => onToggle(id)}
          className={cn(ROW_CLS, "transition hover:bg-hover-2 focus-visible:shadow-[inset_0_0_0_2px_var(--focus-outline)] focus-visible:outline-none")}
        >
          {row}
        </button>
      ) : <div className={ROW_CLS}>{row}</div>}
      {open && (
        <div id={bodyId} className="border-t border-line">
          <FileDiff scope={scope} repo={repo} base={base} end={end} path={file.path} oldPath={file.old_path} stamp={file.stamp} />
        </div>
      )}
    </div>
  );
});

function PathText({ path }: { path: string }) {
  const { dir, name } = splitPath(path);
  return <><span className="text-ink-3">{dir}</span><span className="font-medium text-ink">{name}</span></>;
}
