import { useEffect, useMemo, useState } from "react";
import { Plus, RefreshCw, ShieldCheck } from "lucide-react";
import { isSingleSpace } from "../../domains";
import { useT } from "../../i18n";
import type { DomainConfig, DomainId } from "../../types";
import type { ToastFn } from "../../utils/useTodoActions";
import { cloneJson as clone, stableStringify } from "../../utils/common";
import { Button } from "../ui";
import { ConfigSaveBar, useConfigDraft } from "./ConfigDraftProvider";
import { ConfigLoadFallback, ConfigNotices } from "./ConfigNotices";
import { revealInScroller } from "./formBits";
import { AddWorkspaceDialog, EMPTY_USAGE, WorkspaceCard, WorkspaceEditDialog } from "./WorkspaceDialogs";
import { WorkspaceMergeDialog } from "./WorkspaceMergeDialog";

const cardEl = (id: DomainId) => document.querySelector<HTMLElement>(`[data-domain-card="${CSS.escape(id)}"]`);
const compilePattern = (p: string) => { if (!p) return null; try { return new RegExp(p); } catch { return null; } };

/** Settings → 隔离工作区: create / edit / remove workspaces (no source or routing editing here). */
export function WorkspacesConfigPanel({ onToast }: { onToast: ToastFn }) {
  const ctx = useConfigDraft();
  const { cfg, draft, edit, dirty, saving, saveError, save, confirm, reveal, setDefaultConfirmed, handleReload } = ctx;
  const tw = useT().settings.workspaces, td = useT().settings.domains;
  const [adding, setAdding] = useState(false), [editing, setEditing] = useState<DomainId | null>(null);
  const [merging, setMerging] = useState<DomainId | null>(null);
  const idPattern = useMemo(() => compilePattern(cfg?.id_pattern ?? ""), [cfg?.id_pattern]);

  useEffect(() => {
    if (!reveal) return;
    if (reveal.kind !== "domain") { setEditing(null); setAdding(false); setMerging(null); return; } // Sources takes over; no stacked dialogs
    setEditing(reveal.id);
    window.setTimeout(() => revealInScroller(cardEl(reveal.id)), 50);
  }, [reveal]);

  if (!cfg || !draft) return <ConfigLoadFallback />;

  const baselineIds = new Set(cfg.domains.map((d) => d.id));
  // Merge acts on the saved config: only saved workspaces that are not (and were not) the default space.
  const canMerge = (d: DomainConfig) => !d.is_default && baselineIds.has(d.id) && !cfg.domains.some((b) => b.id === d.id && b.is_default);
  const multi = !isSingleSpace(draft.domains);
  const connectionsOf = (id: DomainId) => draft.connections.filter((c) => c.workspace === id).length;
  const routesOf = (id: DomainId) => draft.routing.filter((r) => r.workspace === id).length;
  const isDomainDirty = (d: DomainConfig) => { const b = cfg.domains.find((x) => x.id === d.id); return !b || stableStringify(b) !== stableStringify(d); };
  const patchDomain = (id: DomainId, patch: Partial<DomainConfig>) => edit((n) => { n.domains = n.domains.map((d) => (d.id === id ? { ...d, ...patch } : d)); });
  const move = (id: DomainId, dir: -1 | 1) => edit((n) => {
    const i = n.domains.findIndex((d) => d.id === id), j = i + dir;
    if (i >= 0 && j >= 0 && j < n.domains.length) [n.domains[i], n.domains[j]] = [n.domains[j], n.domains[i]];
  });

  async function changeDefault(id: DomainId) {
    if (!draft || !cfg) return;
    const current = draft.domains.find((d) => d.is_default), target = draft.domains.find((d) => d.id === id);
    if (!target || current?.id === id) return;
    const baselineDefault = cfg.domains.find((d) => d.is_default)?.id;
    if (id !== baselineDefault) {
      const from = cfg.domains.find((d) => d.id === baselineDefault)?.label ?? current?.label ?? td.currentDefault;
      const to = target.label || id;
      if (!(await confirm({ title: td.defaultChange.title(to), description: td.defaultChange.description(from, to), confirmText: td.defaultChange.confirm }))) return;
      setDefaultConfirmed(true);
    } else setDefaultConfirmed(false);
    edit((n) => {
      n.domains = n.domains.map((d) => ({ ...d, is_default: d.id === id }));
      // The fallback WeChat rule must live in the default workspace; with none there the server's default-rule logic applies.
      const first = n.routing.findIndex((r) => r.workspace === id);
      n.routing = n.routing.map((r, i) => ({ ...r, is_default: i === first }));
    });
  }

  async function removeDomain(id: DomainId) {
    if (!draft) return;
    const idx = draft.domains.findIndex((d) => d.id === id), removed = draft.domains[idx];
    if (!removed) return;
    const routes = draft.routing.map((r, i) => [i, r] as const).filter(([, r]) => r.workspace === id);
    if (baselineIds.has(id) || routes.length > 0) {
      const ok = await confirm({ title: td.removeTitle(removed.label || id), description: td.removeDesc(routes.length), confirmText: td.removeConfirm, tone: "danger" });
      if (!ok) return;
    }
    edit((n) => { n.domains = n.domains.filter((d) => d.id !== id); n.routing = n.routing.filter((r) => r.workspace !== id); });
    onToast(td.removed(removed.label || id, routes.length), {
      label: td.undo,
      run: () => edit((n) => {
        if (n.domains.some((d) => d.id === id)) return;
        n.domains.splice(Math.min(idx, n.domains.length), 0, removed);
        const next = [...n.routing];
        for (const [i, r] of routes) if (!next.some((x) => x.key === r.key)) next.splice(Math.min(i, next.length), 0, clone(r));
        n.routing = next;
      }),
    });
  }

  const editingDomain = editing ? draft.domains.find((d) => d.id === editing) ?? null : null;
  const addDialog = adding && (
    <AddWorkspaceDialog domains={draft.domains} reserved={cfg.reserved_ids} idPattern={idPattern} idPatternText={cfg.id_pattern} usedColors={draft.domains.map((d) => d.color.toLowerCase())} onCancel={() => setAdding(false)}
      onAdd={(d) => { edit((n) => { n.domains = [...n.domains, d]; }); setAdding(false); setEditing(d.id); window.setTimeout(() => revealInScroller(cardEl(d.id)), 50); }} />
  );

  return (
    <div className="space-y-4">
      <ConfigNotices />
      {!multi ? (
        <div className="rounded-xl border border-stone-200/90 bg-white px-5 py-6 text-center">
          <ShieldCheck className="mx-auto h-6 w-6 text-stone-400" />
          <p className="mx-auto mt-2 max-w-md text-sm leading-relaxed text-stone-600">{tw.singleIntro}</p>
          <Button variant="primary" size="sm" className="mt-4" disabled={saving} onClick={() => setAdding(true)}><Plus className="h-3.5 w-3.5" />{tw.create}</Button>
        </div>
      ) : (
        // Frozen while a save is in flight: the reply replaces the draft (see `edit` in ConfigDraftProvider).
        <fieldset disabled={saving} className="m-0 min-w-0 space-y-4 border-0 p-0">
          <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-stone-500">
            <span>{tw.total(draft.domains.length)}</span>
            <Button variant="secondary" size="sm" onClick={() => void handleReload()}><RefreshCw className="h-3.5 w-3.5" />{td.reload}</Button>
          </div>
          <div className="space-y-3">
            {draft.domains.map((d, idx) => (
              <WorkspaceCard key={d.id} domain={d} index={idx} total={draft.domains.length} isNew={!baselineIds.has(d.id)} isDirty={isDomainDirty(d)} usage={cfg.usage?.[d.id] ?? EMPTY_USAGE}
                connections={connectionsOf(d.id)} routes={routesOf(d.id)} hasError={saveError?.domainId === d.id}
                onPatch={(patch) => patchDomain(d.id, patch)} onEdit={() => setEditing(d.id)} onMove={(dir) => move(d.id, dir)} onDelete={() => void removeDomain(d.id)}
                onMerge={canMerge(d) ? () => { setEditing(null); setMerging(d.id); } : undefined} />
            ))}
          </div>
          <button type="button" onClick={() => setAdding(true)} className="flex w-full items-center justify-center gap-1.5 rounded-xl border border-dashed border-stone-300/90 py-2.5 text-sm font-medium text-stone-500 transition hover:border-stone-400 hover:bg-stone-50 hover:text-stone-900"><Plus className="h-4 w-4" />{tw.create}</button>
        </fieldset>
      )}
      {editingDomain && (
        <WorkspaceEditDialog
          domain={editingDomain} isNew={!baselineIds.has(editingDomain.id)} isDirty={isDomainDirty(editingDomain)} anyDirty={dirty.any} saving={saving}
          baseline={cfg.domains.find((b) => b.id === editingDomain.id)} others={draft.domains.filter((o) => o.id !== editingDomain.id)} usage={cfg.usage?.[editingDomain.id] ?? EMPTY_USAGE}
          error={saveError && (!saveError.domainId || saveError.domainId === editingDomain.id) && !saveError.connectionId && !saveError.target ? saveError : null}
          onPatch={(patch) => patchDomain(editingDomain.id, patch)} onMakeDefault={() => void changeDefault(editingDomain.id)}
          onSave={async () => { if (await save()) setEditing(null); }} onClose={() => setEditing(null)}
        />
      )}
      {addDialog}
      {merging && <WorkspaceMergeDialog fromId={merging} onClose={() => setMerging(null)} />}
      <ConfigSaveBar />
    </div>
  );
}
