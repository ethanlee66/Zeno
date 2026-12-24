import { useEffect, useMemo, useState } from "react";
import { BookMarked, CheckCircle2, ExternalLink, X } from "lucide-react";
import { useDomains } from "../../domains";
import { useT } from "../../i18n";
import {
  fetchNotesConfig, openObsidianUri, saveNoteToObsidian,
  type NotesConfig, type SaveNoteResponse,
} from "../../notesApi";
import { errMsg } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import { FieldError } from "../FormBits";
import {
  Button, Checkbox, Dialog, DialogContent, DialogDescription, DialogTitle, Input, Select, Skeleton, Tooltip,
} from "../ui";

export interface SaveToObsidianSource {
  domain?: string;
  title: string;
  content?: string;
  sourceKind: "ask_zeno" | "task_session" | "artifact";
  todoId?: string;
  sourceIds?: string[];
  proposalId?: string;
  hasDeliverableFiles?: boolean;
  defaultTags?: string[];
}

interface SaveToObsidianDialogProps {
  open: boolean;
  source: SaveToObsidianSource | null;
  onClose: () => void;
  onToast?: ToastFn;
}

/** Modal for saving an Ask Zeno reply, Todo artifact, or Task Session delivery into a domain's Obsidian vault. */
export function SaveToObsidianDialog({ open, source, onClose, onToast }: SaveToObsidianDialogProps) {
  const domains = useDomains();
  const ts = useT().notes.saveDialog;
  const [config, setConfig] = useState<NotesConfig | null>(null);
  const [loading, setLoading] = useState(false);
  const [domain, setDomain] = useState("");
  const [title, setTitle] = useState("");
  const [subdir, setSubdir] = useState("");
  const [tagsText, setTagsText] = useState("");
  const [includeFiles, setIncludeFiles] = useState(true);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState<SaveNoteResponse | null>(null);

  const enabledDomains = useMemo(() => {
    if (!config) return [];
    return domains.list.filter((d) => config.domains[d.id]?.enabled && config.domains[d.id]?.root_dir.trim());
  }, [config, domains.list]);

  useEffect(() => {
    if (!open || !source) return;
    let cancelled = false;
    setLoading(true);
    setError(null);
    setSaved(null);
    setTitle(source.title.trim().slice(0, 80));
    setSubdir("");
    setTagsText((source.defaultTags ?? [source.sourceKind === "task_session" ? "zeno/delivery" : "zeno/draft"]).join(", "));
    setIncludeFiles(Boolean(source.hasDeliverableFiles));

    fetchNotesConfig()
      .then((res) => {
        if (cancelled) return;
        setConfig(res.config);
        const list = domains.list.filter((d) => res.config.domains[d.id]?.enabled && res.config.domains[d.id]?.root_dir.trim());
        const preferred = source.domain && source.domain !== "all" ? list.find((d) => d.id === source.domain) : null;
        setDomain(preferred?.id ?? list[0]?.id ?? "");
      })
      .catch((err) => { if (!cancelled) setError(errMsg(err, ts.saveFailed)); })
      .finally(() => { if (!cancelled) setLoading(false); });
    return () => { cancelled = true; };
  }, [open, source, domains.list, ts.saveFailed]);

  const inboxPlaceholder = (domain && config?.domains[domain]?.inbox_subdir) || ts.subdirPlaceholder;
  const domainOptions = useMemo(
    () => enabledDomains.map((d) => ({ value: d.id, label: d.label })),
    [enabledDomains],
  );

  async function submit() {
    if (!source || !domain || saving) return;
    const tags = tagsText.split(/[,\uFF0C]/).map((s) => s.trim()).filter(Boolean);
    setSaving(true);
    setError(null);
    try {
      const res = await saveNoteToObsidian(
        source.proposalId
          ? { domain, proposal_id: source.proposalId, subdir: subdir.trim() || undefined, tags, include_files: includeFiles }
          : {
              domain,
              title: title.trim() || source.title,
              content: source.content ?? "",
              subdir: subdir.trim() || undefined,
              tags,
              source_kind: source.sourceKind,
              todo_id: source.todoId,
              source_ids: source.sourceIds,
            },
      );
      setSaved(res);
      const extra = res.extra_saved?.length ?? 0;
      onToast?.(extra > 0 ? ts.savedMultiToast(res.path, extra) : ts.savedToast(res.path));
      if (res.warnings?.length) onToast?.(res.warnings[0], { tone: "warning" });
    } catch (err) {
      setError(errMsg(err, ts.saveFailed));
    } finally {
      setSaving(false);
    }
  }

  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()}>
      <DialogContent
        overlayClassName="z-[60]"
        className="z-[60] flex w-[calc(100vw-2rem)] max-w-lg flex-col"
        aria-label={ts.title}
      >
        <div className="flex shrink-0 items-center justify-between gap-3 border-b border-stone-100 px-5 py-3.5">
          <div className="flex min-w-0 items-center gap-2">
            <BookMarked className="h-4 w-4 shrink-0 text-stone-700" aria-hidden="true" />
            <div className="min-w-0">
              <DialogTitle className="text-base font-semibold text-stone-900">{ts.title}</DialogTitle>
              <DialogDescription className="sr-only">{ts.desc}</DialogDescription>
            </div>
          </div>
          <Tooltip content={ts.cancel} shortcut="Esc">
            <Button variant="ghost" size="icon-sm" onClick={onClose} aria-label={ts.cancel}>
              <X className="h-4 w-4" aria-hidden="true" />
            </Button>
          </Tooltip>
        </div>

        <div className="space-y-3.5 px-5 py-4">
          {loading ? (
            <div className="space-y-2.5">
              <Skeleton className="h-9 w-full" />
              <Skeleton className="h-9 w-full" />
            </div>
          ) : saved ? (
            <div className="space-y-3">
              <div className="flex items-start gap-2.5 rounded-lg border border-emerald-200/80 bg-emerald-50/60 px-3.5 py-3">
                <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0 text-emerald-600" aria-hidden="true" />
                <div className="min-w-0 flex-1 space-y-1">
                  <p className="text-sm font-medium text-emerald-950">{ts.savedDone(saved.path)}</p>
                  <p className="truncate font-mono text-xs text-emerald-800/80" title={saved.abs_path}>{saved.abs_path}</p>
                  {saved.warnings?.map((w, idx) => (
                    <p key={idx} className="text-xs text-amber-800">{w}</p>
                  ))}
                </div>
              </div>
            </div>
          ) : enabledDomains.length === 0 ? (
            <div className="space-y-1.5 rounded-lg border border-stone-200/80 bg-stone-50/70 px-3.5 py-3">
              <p className="text-sm font-medium text-stone-800">{ts.noVaultTitle}</p>
              <p className="text-xs leading-relaxed text-stone-500">{ts.noVaultHint}</p>
            </div>
          ) : (
            <>
              <p className="text-xs leading-relaxed text-stone-500">{ts.desc}</p>
              <div className="space-y-1">
                <label className="block text-xs font-medium text-stone-600">{ts.domain}</label>
                <Select
                  value={domain}
                  onValueChange={setDomain}
                  options={domainOptions}
                  aria-label={ts.domain}
                />
              </div>

              {!source?.proposalId && (
                <div className="space-y-1">
                  <label htmlFor="obs-save-title" className="block text-xs font-medium text-stone-600">{ts.titleField}</label>
                  <Input
                    id="obs-save-title"
                    size="sm"
                    value={title}
                    placeholder={ts.titlePlaceholder}
                    onChange={(e) => setTitle(e.target.value)}
                  />
                </div>
              )}

              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <div className="space-y-1">
                  <label htmlFor="obs-save-subdir" className="block text-xs font-medium text-stone-600">{ts.subdir}</label>
                  <Input
                    id="obs-save-subdir"
                    size="sm"
                    value={subdir}
                    placeholder={inboxPlaceholder}
                    className={subdir ? "font-mono" : undefined}
                    onChange={(e) => setSubdir(e.target.value)}
                  />
                </div>
                <div className="space-y-1">
                  <label htmlFor="obs-save-tags" className="block text-xs font-medium text-stone-600">{ts.tags}</label>
                  <Input
                    id="obs-save-tags"
                    size="sm"
                    value={tagsText}
                    placeholder={ts.tagsPlaceholder}
                    onChange={(e) => setTagsText(e.target.value)}
                  />
                </div>
              </div>

              {source?.proposalId && source.hasDeliverableFiles && (
                <label className="flex cursor-pointer items-center gap-2 pt-0.5 text-xs text-stone-700">
                  <Checkbox checked={includeFiles} onCheckedChange={setIncludeFiles} aria-label={ts.includeFiles} />
                  <span>{ts.includeFiles}</span>
                </label>
              )}
            </>
          )}
          {error && <FieldError message={error} />}
        </div>

        <div className="flex items-center justify-end gap-2 border-t border-stone-100 bg-stone-50/50 px-5 py-3">
          {saved ? (
            <>
              {saved.obsidian_uri && (
                <Button variant="secondary" size="sm" onClick={() => openObsidianUri(saved.obsidian_uri)}>
                  <ExternalLink className="h-3.5 w-3.5" aria-hidden="true" />
                  {ts.openInObsidian}
                </Button>
              )}
              <Button variant="primary" size="sm" onClick={onClose}>{ts.close}</Button>
            </>
          ) : (
            <>
              <Button variant="secondary" size="sm" onClick={onClose}>{ts.cancel}</Button>
              {enabledDomains.length > 0 && (
                <Button
                  variant="primary"
                  size="sm"
                  loading={saving}
                  disabled={!domain || (!source?.proposalId && !title.trim())}
                  onClick={() => void submit()}
                >
                  {saving ? ts.saving : ts.confirm}
                </Button>
              )}
            </>
          )}
        </div>
      </DialogContent>
    </Dialog>
  );
}
