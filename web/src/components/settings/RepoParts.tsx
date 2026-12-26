import { useEffect, useId, useState, type ReactNode } from "react";
import { FolderGit2, FolderOpen, Pencil, Plus, RefreshCw, Trash2, TriangleAlert, X } from "lucide-react";
import { ApiError, fetchDomainRepos, inspectLocalDirectory } from "../../api";
import { useT } from "../../i18n";
import { pickLocalDirectory } from "../../notesApi";
import type { DomainId, DomainRepo } from "../../types";
import { errMsg } from "../../utils/common";
import { FieldError, StatusDot } from "../FormBits";
import { StringListInput } from "../sources/CollectorBlock";
import { Badge, Button, Dialog, DialogContent, DialogDescription, DialogTitle, Input, SegmentedControl, Skeleton, Tooltip } from "../ui";
import type { SaveError } from "./ConfigDraftProvider";
import { CARD, ErrorAlert, LabelRow, TextField } from "./formBits";
import { isRepoDirty, pathName, repoPathError, repoPaths, type RepoDraft, type RepoFacts } from "./model";
import { TabSection } from "./WorkspaceTab";

// Local repositories of one workspace on the Sources page: the list (registered + found by scanning) and the edit dialog.

const REPO_ROWS = 6;
const factsOf = (r: RepoDraft) => (r.facts?.path === r.path ? r.facts : null);

/** `repos`: the draft's repositories of `workspace`. `version` changes whenever the saved config was (re)loaded, as its
 *  source folders may have changed; an unsaved workspace has nothing to scan. Mount with a key per workspace. */
export function WorkspaceRepos({ workspace, saved, version, repos, savedRepos, reposError, errorKey, disabled, onAdd, onEdit }: {
  workspace: DomainId; saved: boolean; version: unknown; repos: RepoDraft[]; savedRepos: Map<string, RepoDraft>; reposError?: string; errorKey?: string;
  disabled: boolean; onAdd: (prefill?: Partial<RepoDraft>) => void; onEdit: (key: string) => void;
}) {
  const t = useT(), tt = t.settings.workspaces.tab, tp = t.settings.workspaces.repo, ts = t.settings.sources;
  const [found, setFound] = useState<DomainRepo[] | null>(null), [error, setError] = useState("");
  const [retry, setRetry] = useState(0), [showAll, setShowAll] = useState(false);

  useEffect(() => {
    if (!saved) return;
    let cancelled = false;
    fetchDomainRepos(workspace)
      .then((res) => { if (!cancelled) { setFound(res.repos.filter((r) => r.source === "sources_scan")); setError(""); } })
      .catch((err) => { if (!cancelled) { setFound(null); setError(errMsg(err, tt.reposFailed)); } });
    return () => { cancelled = true; };
  }, [workspace, saved, version, retry]);

  const registered = new Set(repos.flatMap(repoPaths));
  const scanned = saved ? (found ?? []).filter((r) => !registered.has(r.path)) : [];
  const loading = saved && !found && !error, total = repos.length + scanned.length;
  const limit = showAll ? total : REPO_ROWS;
  const row = (key: string, name: string, about: string, path: string, badges: ReactNode, action: ReactNode, hasError = false) => (
    <li key={key} className={`flex items-center gap-2 px-4 py-2 ${hasError ? "bg-rose-50" : ""}`}>
      <FolderGit2 className="h-3.5 w-3.5 shrink-0 text-stone-400" aria-hidden="true" />
      <div className="flex min-w-0 flex-1 flex-col sm:flex-row sm:items-center sm:gap-2">
        <span className="truncate text-sm font-medium text-stone-900 sm:max-w-[45%] sm:shrink-0" title={name}>{name}</span>
        {about ? <span className="min-w-0 truncate text-xs text-stone-500" title={`${about}\n${path}`}>{about}</span>
          : <span className="min-w-0 truncate font-mono text-xs text-stone-500" title={path}>{path}</span>}
      </div>
      <div className="flex shrink-0 flex-wrap items-center justify-end gap-1.5">{badges}{action}</div>
    </li>
  );

  return (
    <div data-workspace-repos>
      <fieldset disabled={disabled} className="m-0 min-w-0 border-0 p-0">
      <TabSection title={tt.repos} action={<Button variant="secondary" size="sm" disabled={!!reposError} onClick={() => onAdd()}><Plus className="h-3.5 w-3.5" />{tp.add}</Button>}>
        <p className="text-xs text-stone-500">{tt.reposHint}</p>
        {reposError && <div className="flex items-start gap-2 rounded-xl bg-amber-50 px-3 py-2 text-xs text-amber-800 ring-1 ring-amber-200"><TriangleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" /><span className="min-w-0 break-words">{reposError}</span></div>}
        {total > 0 ? (
          <ul className={`${CARD} divide-y divide-stone-100`}>
            {repos.slice(0, limit).map((r) => row(
              r.key, r.name || pathName(r.path) || tp.addTitle, r.about, r.path,
              <>
                {r.stored_path === undefined ? <Badge tone="indigo">{ts.isNew}</Badge> : isRepoDirty(r, savedRepos.get(r.key)) && <Badge tone="warn">{ts.unsaved}</Badge>}
                {factsOf(r)?.exists === false && <Badge tone="warn">{t.notes.dirMissing}</Badge>}
              </>,
              <Button variant="secondary" size="xs" onClick={() => onEdit(r.key)} aria-label={tp.aria(r.name || r.path)}><Pencil className="h-3 w-3" />{ts.edit}</Button>,
              errorKey === r.key,
            ))}
            {scanned.slice(0, Math.max(0, limit - repos.length)).map((r) => row(
              r.path, r.name, "", r.path, <Tooltip content={tp.foundTip}><span className="inline-flex"><Badge>{tp.found}</Badge></span></Tooltip>,
              <Button variant="secondary" size="xs" aria-label={tp.registerAria(r.name)}
                onClick={() => onAdd({ name: r.name, path: r.path, cnb_repo: r.cnb_repo ?? null, facts: { path: r.path, exists: r.exists, is_git: r.is_git } })}><Plus className="h-3 w-3" />{tp.register}</Button>,
            ))}
          </ul>
        ) : !loading && !error && !reposError && <div className="rounded-xl border border-dashed border-stone-300/90 px-4 py-4 text-center text-xs text-stone-500">{tt.reposEmpty}</div>}
        {total > limit && <Button variant="ghost" size="xs" onClick={() => setShowAll(true)}>{tt.reposAll(total)}</Button>}
        {loading && !reposError && <Skeleton className="h-10 w-full rounded-xl" />}
        {error && !reposError && (
          <div className="flex flex-wrap items-center gap-2 text-xs text-rose-600" role="alert">
            <span className="min-w-0">{error}</span>
            <Button variant="secondary" size="xs" onClick={() => { setError(""); setRetry((n) => n + 1); }}><RefreshCw className="h-3 w-3" />{t.settings.domains.retry}</Button>
          </div>
        )}
      </TabSection>
      </fieldset>
    </div>
  );
}

export function RepoEditDialog({ repo, all, isDirty, anyDirty, saving, error, workspaceSelect, onEdit, onRemove, onSave, onClose }: {
  repo: RepoDraft; all: RepoDraft[]; isDirty: boolean; anyDirty: boolean; saving: boolean; error: SaveError | null; workspaceSelect?: ReactNode;
  /** Applied to the current draft entry: the folder picker resolves long after the render that opened it. */
  onEdit: (fn: (r: RepoDraft) => RepoDraft) => void; onRemove: () => void; onSave: () => void; onClose: () => void;
}) {
  const t = useT(), tp = t.settings.workspaces.repo, tg = t.settings.domains.dialog, ts = t.settings.sources;
  const pathId = useId(), keywordsId = useId(), aboutId = useId();
  const [picking, setPicking] = useState(false), [pickError, setPickError] = useState(""), [inspected, setInspected] = useState<RepoFacts | null>(null);
  const isNew = repo.stored_path === undefined, title = repo.name || pathName(repo.path) || tp.addTitle;
  const facts = inspected?.path === repo.path ? inspected : factsOf(repo);
  const local = repoPathError(repo, all);
  const errText = (f: string) => (error?.repoKey && error.field === f ? error.message : null);
  const pathError = errText("path") ?? errText("stored_path") ?? (local && local !== "required" ? tp.pathErrors[local] : null) ?? (pickError || null);

  /** Path entered or picked: fill an empty name and look at the folder. */
  async function settlePath(path: string) {
    const problem = repoPathError({ ...repo, path }, all);
    if (problem) return;
    if (!repo.name.trim()) onEdit((r) => (r.name.trim() ? r : { ...r, name: pathName(path) }));
    try { const { repo: dir } = await inspectLocalDirectory(path); setInspected({ path, exists: dir.exists, is_git: dir.is_git }); }
    catch (err) { setInspected(err instanceof ApiError && err.status === 400 ? { path, exists: false, is_git: false } : null); }
  }
  async function pick() {
    setPicking(true); setPickError("");
    try {
      const res = await pickLocalDirectory(tp.pickPrompt, repo.path.trim() || undefined);
      if (!res.ok) setPickError(res.error || t.notes.fields.pickFailed);
      else if (!res.canceled && res.path) {
        const path = res.path;
        onEdit((r) => ({ ...r, path }));
        await settlePath(path);
      }
    } catch (err) { setPickError(errMsg(err, t.notes.fields.pickFailed)); }
    finally { setPicking(false); }
  }

  return (
    <Dialog open onOpenChange={(next) => !next && onClose()}>
      <DialogContent overlayClassName="z-[60]" className="z-[60] flex max-h-[min(84vh,720px)] w-[calc(100vw-2rem)] max-w-xl flex-col" aria-label={tp.aria(title)}>
        <div data-repo-dialog className="flex min-h-0 flex-1 flex-col">
          <div className="flex shrink-0 flex-wrap items-center justify-between gap-3 border-b border-stone-100 px-5 py-3">
            <div className="flex min-w-0 flex-1 items-center gap-2.5">
              <FolderGit2 className="h-4 w-4 shrink-0 text-stone-400" />
              <DialogTitle className="truncate text-base font-semibold text-stone-900">{title}</DialogTitle>
              <DialogDescription className="sr-only">{tp.description}</DialogDescription>
              {isNew && <Badge tone="indigo">{ts.isNew}</Badge>}
            </div>
            <div className="flex shrink-0 items-center gap-2">
              <fieldset disabled={saving} className="m-0 flex min-w-0 border-0 p-0">{workspaceSelect}</fieldset>
              <Tooltip content={tg.close} shortcut="Esc"><Button variant="ghost" size="icon-sm" onClick={onClose} aria-label={tp.closeAria}><X className="h-4 w-4" /></Button></Tooltip>
            </div>
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto bg-white">
            {/* Frozen while a save is in flight: the reply replaces the draft. */}
            <fieldset disabled={saving} className="m-0 min-w-0 space-y-4 border-0 px-5 py-4">
              <FieldError message={errText("workspace")} />
              <div className="min-w-0">
                <LabelRow htmlFor={pathId} label={tp.path} required />
                <div className="flex items-center gap-1.5">
                  <Input id={pathId} size="sm" className="min-w-0 flex-1 font-mono" value={repo.path} placeholder={tp.pathPlaceholder} error={!!pathError} aria-invalid={!!pathError || undefined}
                    onChange={(e) => { const path = e.target.value; setPickError(""); onEdit((r) => ({ ...r, path })); }} onBlur={() => { if (!facts) void settlePath(repo.path); }} />
                  <Button variant="secondary" size="sm" className="shrink-0" loading={picking} onClick={() => void pick()}>{!picking && <FolderOpen className="h-3.5 w-3.5" />}{tp.pick}</Button>
                </div>
                <FieldError message={pathError} className="mt-1" />
                {!pathError && facts && (!facts.exists || !facts.is_git) && <p className="mt-1 text-xs text-amber-700">{facts.exists ? tp.notGit : t.notes.dirMissing}</p>}
              </div>
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <TextField label={tp.name} value={repo.name} onChange={(name) => onEdit((r) => ({ ...r, name }))} placeholder={pathName(repo.path)} error={!!errText("name")} errorText={errText("name")} />
                <TextField label={tp.remote} value={repo.cnb_repo ?? ""} onChange={(v) => onEdit((r) => ({ ...r, cnb_repo: v || null }))} placeholder="org/group/repo" mono error={!!errText("cnb_repo")} errorText={errText("cnb_repo")} />
              </div>
              <div className="min-w-0">
                <LabelRow htmlFor={aboutId} label={tp.about} tooltip={tp.aboutTip} />
                <Input id={aboutId} size="sm" value={repo.about} placeholder={tp.aboutPlaceholder} error={!!errText("about")} onChange={(e) => { const about = e.target.value; onEdit((r) => ({ ...r, about })); }} />
                <FieldError message={errText("about")} className="mt-1" />
              </div>
              <div className="min-w-0">
                <LabelRow htmlFor={keywordsId} label={tp.keywords} tooltip={tp.keywordsTip} />
                <StringListInput id={keywordsId} value={repo.keywords} error={!!errText("keywords")} onChange={(keywords) => onEdit((r) => ({ ...r, keywords }))} />
                <FieldError message={errText("keywords")} className="mt-1" />
              </div>
              <div className="min-w-0">
                <LabelRow label={tp.editMode} />
                <SegmentedControl value={repo.edit_mode === "direct" ? "direct" : "worktree"} onChange={(v) => onEdit((r) => ({ ...r, edit_mode: v === "direct" ? "direct" : null }))}
                  options={[{ value: "worktree", label: tp.worktree }, { value: "direct", label: tp.direct }]} />
                <p className="mt-1 text-xs leading-relaxed text-stone-500">{repo.edit_mode === "direct" ? tp.directHint : tp.worktreeHint}</p>
                <FieldError message={errText("edit_mode")} className="mt-1" />
              </div>
              {repo.has_verify && <p className="text-xs leading-relaxed text-stone-500">{tp.verifyKept(<code className="font-mono text-stone-600">config/repos.json</code>)}</p>}
            </fieldset>
          </div>
          <div className="shrink-0 border-t border-stone-100 bg-white px-5 py-3">
            {error && <ErrorAlert className="mb-2.5">{error.message}</ErrorAlert>}
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="flex flex-wrap items-center gap-2 text-xs text-stone-500">
                <Button variant="danger-ghost" size="sm" disabled={saving} onClick={onRemove}><Trash2 className="h-3.5 w-3.5" />{tp.remove}</Button>
                {isDirty ? <span className="inline-flex items-center gap-1.5 font-medium text-amber-700"><StatusDot warn />{tp.thisDirty}</span>
                  : anyDirty ? <span className="inline-flex items-center gap-1.5 text-amber-700"><span className="h-1.5 w-1.5 rounded-full bg-amber-400" />{tg.otherDirty}</span> : null}
              </span>
              <div className="flex items-center gap-1.5">
                <Button variant={anyDirty ? "secondary" : "primary"} size="sm" onClick={onClose}>{anyDirty ? tg.closeDraft : tg.done}</Button>
                {anyDirty && <Button variant="primary" size="sm" loading={saving} onClick={onSave}>{saving ? tg.saving : tg.saveChanges}</Button>}
              </div>
            </div>
          </div>
        </div>
      </DialogContent>
    </Dialog>
  );
}
