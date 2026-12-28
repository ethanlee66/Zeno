import { useCallback, useMemo, useState, type ReactNode } from "react";
import { ChevronDown, ChevronUp, Search } from "lucide-react";
import { Toaster } from "sonner";
import { LineCounts } from "../components/changes/LineCounts";
import { changesTotals } from "../components/changes/totals";
import { useChangesFeed } from "../components/changes/useChangesFeed";
import { Button, Input, ResizeHandle, Skeleton, Tooltip, useResizableWidth } from "../components/ui";
import { useT } from "../i18n";
import type { ChangedFile, ChangedRepo } from "../types";
import { useAppearance } from "../utils/appearance";
import type { SessionScope } from "../utils/sessionScope";
import { isEditableTarget, isPlainSingleKey, useWindowKeydown } from "../utils/shortcuts";
import { FileDiff } from "./FileDiff";
import { fileKey, filterFiles, splitPath, treeRows, type TreeRow } from "./files";
import { RepoFiles } from "./FileTree";
import { OpenInApp } from "./OpenInApp";

/** Often while the agent works; else only to notice its next turn. A hidden or covered window does not ask. */
const pollMs = (running: boolean) => (running ? 5000 : 15_000);

interface Entry { key: string; repo: ChangedRepo; file: ChangedFile }

/** The files of a tree in its order, also those in closed folders. */
const entriesOf = (repo: ChangedRepo, rows: TreeRow[]): Entry[] =>
  rows.flatMap((row) => (row.kind === "file" ? [{ key: fileKey(repo.id, row.file), repo, file: row.file }] : []));
const toggled = (list: string[], item: string) => (list.includes(item) ? list.filter((x) => x !== item) : [...list, item]);
/** The place of the diff stays, and with it the keyboard focus: only what is in it goes back to the top. */
const toTop = (el: HTMLElement | null) => el?.parentElement?.scrollTo(0, 0);

/**
 * The code changes of one session in a window of their own (`/changes.html`): the files on the left, the diff of one
 * of them on the right. Read-only: merging and pushing are asked for in the conversation.
 */
export function ChangesWindowApp({ scope, title }: { scope: SessionScope | null; title: string }) {
  const t = useT().changes;
  const { theme } = useAppearance();
  const platform = window.zenoDesktop?.platform;
  return (
    <div className="beautiful-ui flex h-dvh flex-col overflow-hidden bg-surface text-ink">
      <Toaster theme={theme} position="top-center" richColors closeButton toastOptions={{ className: "text-xs font-medium" }} />
      {/* The title bar of the window on macOS and Windows; Linux and browsers have their own. */}
      {(platform === "darwin" || platform === "win32") && (
        <header className={`zeno-drag flex h-10 shrink-0 items-center border-b border-line bg-page select-none ${platform === "darwin" ? "justify-center px-20" : "pr-[140px] pl-4"}`}>
          <h1 className="truncate text-xs font-semibold text-ink-2">{title || t.changes}</h1>
        </header>
      )}
      {scope ? <Changes scope={scope} /> : <Message>{t.noSession}</Message>}
    </div>
  );
}

const Message = ({ children }: { children: ReactNode }) => (
  <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-3 p-8 text-center text-sm text-ink-3 [overflow-wrap:anywhere]">{children}</div>
);

function Changes({ scope }: { scope: SessionScope }) {
  const t = useT().changes;
  const { repos, apps, refresh, loaded, failed } = useChangesFeed(scope, pollMs);
  const [picked, setPicked] = useState<string | null>(null);
  const [filter, setFilter] = useState("");
  const [closed, setClosed] = useState<string[]>([]);
  const list = useResizableWidth({ storageKey: "zeno.changes.listWidth", defaultWidth: 320, min: 220, max: 560 });
  const toggleFolder = useCallback((folder: string) => setClosed((prev) => toggled(prev, folder)), []);

  const all = useMemo(() => repos.flatMap((repo) => entriesOf(repo, treeRows(repo.files))), [repos]);
  const shown = useMemo(() => repos.map((repo) => ({ repo, rows: treeRows(filterFiles(repo.files, filter)) })), [repos, filter]);
  const order = useMemo(() => shown.flatMap(({ repo, rows }) => entriesOf(repo, rows)), [shown]);
  const totals = useMemo(() => changesTotals(repos), [repos]);

  // The file on screen stays, whatever the filter hides and the agent adds before it.
  const current = all.find((e) => e.key === picked) ?? null;
  const first = all.find((e) => e.file.view === "text") ?? all[0];
  if (!current && first) setPicked(first.key);
  const at = current ? order.findIndex((e) => e.key === current.key) : -1;
  const step = (by: 1 | -1) => {
    const next = order[at < 0 ? 0 : at + by];
    if (next) setPicked(next.key);
  };

  // Nothing here can be changed by a slip of the finger, so J and K need no opt-in as in the console.
  useWindowKeydown((e) => {
    if (e.defaultPrevented || !isPlainSingleKey(e) || isEditableTarget(e.target)) return;
    const el = e.target instanceof Element ? e.target : null;
    if (el?.closest("[role=dialog], [role=separator]")) return;
    const inList = el?.closest("[data-file-tree]");
    if (e.code === "KeyJ" || (inList && e.key === "ArrowDown")) step(1);
    else if (e.code === "KeyK" || (inList && e.key === "ArrowUp")) step(-1);
    else return;
    e.preventDefault();
  });

  if (failed !== null) return <Message><p role="alert">{t.diffFailed(failed)}</p><Button size="sm" onClick={refresh}>{t.retry}</Button></Message>;
  if (loaded && repos.length === 0) return <Message>{t.none}</Message>;
  return (
    <div className="flex min-h-0 flex-1">
      <nav aria-label={t.fileList} style={{ width: list.width }} className="flex shrink-0 flex-col bg-page">
        <div className="shrink-0 space-y-2.5 px-3 pt-3 pb-2.5">
          {loaded
            ? <p className="px-1 text-sm"><span className="font-semibold">{t.files(totals.files)}</span> <LineCounts {...totals} /></p>
            : <div role="status" aria-label={t.loading}><Skeleton className="h-5 w-32" /></div>}
          <Input
            size="sm" value={filter} placeholder={t.filter} aria-label={t.filter} leftIcon={<Search className="h-3.5 w-3.5" aria-hidden="true" />} clearable
            onClear={() => setFilter("")} onChange={(e) => setFilter(e.target.value)} onKeyDown={(e) => { if (e.key === "Escape" && !e.nativeEvent.isComposing) setFilter(""); }}
          />
        </div>
        <div className="min-h-0 flex-1 space-y-5 overflow-y-auto px-2 pt-1 pb-4">
          {shown.map(({ repo, rows }) => (
            <RepoFiles key={repo.id} repo={repo} rows={rows} current={current?.key ?? null} closed={closed} onPick={setPicked} onToggleFolder={toggleFolder} />
          ))}
          {filter.trim() && order.length === 0 && <p className="px-2 text-xs text-ink-3">{t.noMatch}</p>}
        </div>
      </nav>
      <ResizeHandle {...list.handleProps} label={t.resizeList} />
      <main className="flex min-w-0 flex-1 flex-col">
        {current && (
          <>
            <div className="flex shrink-0 items-center gap-3 border-b border-line px-4 py-2">
              <FileTitle file={current.file} />
              <div className="flex shrink-0 items-center gap-0.5">
                {at >= 0 && <span className="mr-1 text-xs tabular-nums text-ink-3">{at + 1} / {order.length}</span>}
                <Tooltip content={t.previous} shortcut="K" side="bottom">
                  <Button variant="ghost" size="icon-xs" aria-label={t.previous} disabled={at === 0} onClick={() => step(-1)}><ChevronUp className="h-4 w-4" aria-hidden="true" /></Button>
                </Tooltip>
                <Tooltip content={t.next} shortcut="J" side="bottom">
                  <Button variant="ghost" size="icon-xs" aria-label={t.next} disabled={at === order.length - 1} onClick={() => step(1)}><ChevronDown className="h-4 w-4" aria-hidden="true" /></Button>
                </Tooltip>
              </div>
              <OpenInApp scope={scope} repo={current.repo.id} apps={apps} />
            </div>
            <div tabIndex={0} role="group" aria-label={current.file.path} className="min-h-0 flex-1 overflow-auto focus-visible:shadow-[inset_0_0_0_2px_var(--focus-outline)] focus-visible:outline-none">
              <div key={current.key} ref={toTop} className="h-full">
                {current.file.view === "text"
                  ? <FileDiff scope={scope} repo={current.repo.id} base={current.repo.base ?? ""} end={current.repo.end} path={current.file.path} oldPath={current.file.old_path} stamp={current.file.stamp} />
                  : <div className="flex h-full items-center justify-center p-8 text-center text-sm text-ink-3">{t.notShown[current.file.view]} · {t.notShownHint}</div>}
              </div>
            </div>
          </>
        )}
      </main>
    </div>
  );
}

function FileTitle({ file }: { file: ChangedFile }) {
  const t = useT().changes;
  const { dir, name } = splitPath(file.path);
  return (
    <h2 className="min-w-0 flex-1 text-sm font-normal [overflow-wrap:anywhere]">
      {file.old_path && <span className="text-ink-3">{file.old_path} → </span>}
      <span className="text-ink-3">{dir}</span><span className="font-medium text-ink">{name}</span>
      {file.status !== "modified" && <span className="ml-2 text-xs text-ink-2">{t.status[file.status]}</span>}
      {file.additions !== null && file.deletions !== null && <span className="ml-2"><LineCounts additions={file.additions} deletions={file.deletions} /></span>}
    </h2>
  );
}
