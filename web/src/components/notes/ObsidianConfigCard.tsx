import { useCallback, useEffect, useMemo, useState } from "react";
import { BookMarked, ChevronDown, ChevronRight, FolderOpen, RefreshCw } from "lucide-react";
import { DOM_CLS, domStyle, isSingleSpace, useDomains } from "../../domains";
import { useT } from "../../i18n";
import {
  DEFAULT_DOMAIN_NOTES, exportNotesMemoryView, fetchNotesConfig, pickLocalDirectory, saveNotesConfig,
  type DiscoveredVault, type DomainNotesConfig, type DomainNotesStatus, type NotesConfig,
} from "../../notesApi";
import type { DomainId } from "../../types";
import { cloneJson, errMsg, stableStringify } from "../../utils/common";
import { isWindowsPlatform } from "../../utils/shortcuts";
import type { ToastFn } from "../../utils/useTodoActions";
import { FieldError } from "../FormBits";
import { Badge, Button, Input, Skeleton, Switch, Tooltip } from "../ui";

/** Settings → Sources: per-workspace Obsidian vault configuration card. It owns its draft and save, so keep one mounted
 *  instance and narrow it with `only` (rows shown; saving still covers every workspace). */
export function ObsidianConfigCard({ onToast, only }: { onToast: ToastFn; only?: DomainId }) {
  const domains = useDomains();
  const tn = useT().notes;
  const [saved, setSaved] = useState<NotesConfig | null>(null);
  const [draft, setDraft] = useState<NotesConfig | null>(null);
  const [status, setStatus] = useState<Record<string, DomainNotesStatus>>({});
  const [discovered, setDiscovered] = useState<DiscoveredVault[]>([]);
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [pickingDomain, setPickingDomain] = useState<string | null>(null);
  const [exportingDomain, setExportingDomain] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<Record<string, boolean>>({});

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const res = await fetchNotesConfig();
      setSaved(res.config);
      setDraft(cloneJson(res.config));
      setStatus(res.status ?? {});
      setDiscovered(res.discovered_vaults ?? []);
      setExpanded((prev) => {
        if (Object.keys(prev).length > 0) return prev;
        const init: Record<string, boolean> = {};
        for (const [id, cfg] of Object.entries(res.config.domains ?? {})) {
          if (cfg.enabled) init[id] = true;
        }
        return init;
      });
    } catch (err) {
      setError(errMsg(err, tn.loadFailed));
    } finally {
      setLoading(false);
    }
  }, [tn.loadFailed]);

  useEffect(() => { void load(); }, [load]);

  const dirty = useMemo(
    () => Boolean(saved && draft && stableStringify(saved) !== stableStringify(draft)),
    [saved, draft],
  );

  const enabledCount = useMemo(
    () => domains.list.filter((d) => (!only || d.id === only) && draft?.domains[d.id]?.enabled).length,
    [domains.list, draft, only],
  );

  function cfgOf(domainId: string): DomainNotesConfig {
    return draft?.domains[domainId] ?? DEFAULT_DOMAIN_NOTES;
  }

  function updateDomain(domainId: string, patch: Partial<DomainNotesConfig>) {
    setDraft((cur) => {
      if (!cur) return cur;
      const prev = cur.domains[domainId] ?? { ...DEFAULT_DOMAIN_NOTES };
      return { ...cur, domains: { ...cur.domains, [domainId]: { ...prev, ...patch } } };
    });
    if (error) setError(null);
  }

  async function save() {
    if (!draft || saving) return;
    setSaving(true);
    setError(null);
    try {
      const res = await saveNotesConfig(draft);
      setSaved(res.config);
      setDraft(cloneJson(res.config));
      setStatus(res.status ?? {});
      if (res.discovered_vaults) setDiscovered(res.discovered_vaults);
      onToast(tn.saveSuccess);
      if (res.export_warnings?.length) onToast(res.export_warnings[0], { tone: "warning" });
    } catch (err) {
      const msg = errMsg(err, tn.saveFailed);
      setError(msg);
      onToast(msg, { tone: "error" });
    } finally {
      setSaving(false);
    }
  }

  async function pickFolder(domainId: string, label: string, currentPath: string) {
    if (pickingDomain) return;
    setPickingDomain(domainId);
    try {
      const res = await pickLocalDirectory(tn.fields.pickPrompt(label), currentPath.trim() || undefined);
      if (!res.ok) {
        onToast(res.error || tn.fields.pickFailed, { tone: "error" });
        return;
      }
      if (!res.canceled && res.path) {
        updateDomain(domainId, { root_dir: res.path, enabled: true });
      }
    } catch (err) {
      onToast(errMsg(err, tn.fields.pickFailed), { tone: "error" });
    } finally {
      setPickingDomain(null);
    }
  }

  async function exportNow(domainId: string) {
    if (exportingDomain) return;
    setExportingDomain(domainId);
    try {
      const res = await exportNotesMemoryView(domainId);
      const count = res.exported.reduce((sum, item) => sum + item.files_written, 0);
      onToast(tn.exportDone(count));
      await load();
    } catch (err) {
      onToast(errMsg(err, tn.exportFailed), { tone: "error" });
    } finally {
      setExportingDomain(null);
    }
  }

  return (
    <section className="overflow-hidden rounded-xl border border-stone-200/90 bg-white">
      <div className="flex flex-wrap items-start justify-between gap-2 border-b border-stone-100 px-4 py-3.5">
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            <BookMarked className="h-4 w-4 shrink-0 text-stone-700" aria-hidden="true" />
            <h3 className="text-sm font-semibold text-stone-900">{tn.title}</h3>
            {enabledCount > 0 && (
              <Badge tone="success" className="rounded-full px-2">{tn.configuredCount(enabledCount)}</Badge>
            )}
          </div>
          <p className="mt-1 text-xs leading-relaxed text-stone-500">{tn.desc}</p>
        </div>
      </div>

      <div className="divide-y divide-stone-100">
        {loading && (
          <div className="space-y-2.5 p-4">
            <Skeleton className="h-9 w-full" />
            <Skeleton className="h-9 w-full" />
          </div>
        )}

        {!loading && domains.list.filter((d) => !only || d.id === only).map((dom) => {
          const cfg = cfgOf(dom.id);
          const st = status[dom.id];
          const open = Boolean(expanded[dom.id]);
          const toggleOpen = () => setExpanded((m) => ({ ...m, [dom.id]: !m[dom.id] }));

          return (
            <div key={dom.id} style={domStyle(dom.color)} className="px-4 py-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <button
                  type="button"
                  onClick={toggleOpen}
                  aria-expanded={open}
                  className="flex min-w-0 flex-1 items-center gap-2 text-left"
                >
                  {open ? (
                    <ChevronDown className="h-3.5 w-3.5 shrink-0 text-stone-400" aria-hidden="true" />
                  ) : (
                    <ChevronRight className="h-3.5 w-3.5 shrink-0 text-stone-400" aria-hidden="true" />
                  )}
                  <span className={`h-2 w-2 shrink-0 rounded-full ${DOM_CLS.dot}`} aria-hidden="true" />
                  <span className="truncate text-sm font-medium text-stone-900">{dom.label}</span>
                  <span className="font-mono text-xs text-stone-400">{dom.id}</span>
                  {st?.enabled && (
                    st.exists ? (
                      <Badge tone="neutral" className="rounded-full px-2">{tn.noteCount(st.note_count)}</Badge>
                    ) : (
                      <Badge tone="warn" className="rounded-full px-2">{tn.dirMissing}</Badge>
                    )
                  )}
                </button>
                <Switch
                  checked={cfg.enabled}
                  aria-label={`${dom.label} ${tn.title}`}
                  onCheckedChange={(checked) => {
                    updateDomain(dom.id, { enabled: checked });
                    if (checked) setExpanded((m) => ({ ...m, [dom.id]: true }));
                  }}
                />
              </div>

              {open && (
                <div className="mt-3 space-y-3 border-t border-stone-100 pt-3 pl-5">
                  <div className="space-y-1.5">
                    <label htmlFor={`obs-root-${dom.id}`} className="block text-xs font-medium text-stone-600">
                      {tn.fields.rootDir}
                    </label>
                    <div className="flex items-center gap-2">
                      <Input
                        id={`obs-root-${dom.id}`}
                        size="sm"
                        value={cfg.root_dir}
                        placeholder={tn.fields.rootDirPlaceholder(isWindowsPlatform(window.zenoDesktop?.platform))}
                        wrapperClassName="min-w-0 flex-1"
                        className={cfg.root_dir ? "font-mono" : undefined}
                        onChange={(e) => updateDomain(dom.id, { root_dir: e.target.value })}
                      />
                      <Button
                        variant="secondary"
                        size="sm"
                        loading={pickingDomain === dom.id}
                        disabled={Boolean(pickingDomain)}
                        onClick={() => void pickFolder(dom.id, dom.label, cfg.root_dir)}
                      >
                        <FolderOpen className="h-3.5 w-3.5" aria-hidden="true" />
                        {tn.fields.browseDir}
                      </Button>
                    </div>
                    {discovered.length > 0 && (() => {
                      const usedByOthers = new Set(
                        domains.list
                          .filter((o) => o.id !== dom.id)
                          .map((o) => draft?.domains[o.id]?.root_dir.trim())
                          .filter((p): p is string => Boolean(p)),
                      );
                      const avail = discovered.filter((v) => !usedByOthers.has(v.path));
                      if (avail.length === 0) return null;
                      return (
                        <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
                          <span className="text-xs text-stone-400">{tn.fields.discoveredLabel}</span>
                          {avail.map((v) => {
                            const active = cfg.root_dir.trim() === v.path;
                            return (
                              <Tooltip key={v.path} content={v.path}>
                                <button
                                  type="button"
                                  onClick={() => updateDomain(dom.id, { root_dir: v.path, enabled: true })}
                                  className={`inline-flex items-center gap-1 rounded-md border px-2 py-0.5 text-xs transition ${
                                    active
                                      ? "border-stone-900 bg-stone-900 text-white"
                                      : "border-stone-200 bg-stone-50/70 text-stone-700 hover:border-stone-300 hover:bg-stone-100"
                                  }`}
                                >
                                  <span className="max-w-36 truncate">{v.name}</span>
                                </button>
                              </Tooltip>
                            );
                          })}
                        </div>
                      );
                    })()}
                    <p className="text-xs leading-relaxed text-stone-400">{!isSingleSpace(domains.list) ? tn.fields.rootDirHint : tn.fields.rootDirHintSingle}</p>
                  </div>

                  <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                    <div className="space-y-1">
                      <label htmlFor={`obs-vault-${dom.id}`} className="block text-xs font-medium text-stone-600">
                        {tn.fields.vaultName}
                      </label>
                      <Input
                        id={`obs-vault-${dom.id}`}
                        size="sm"
                        value={cfg.vault_name}
                        placeholder={tn.fields.vaultNamePlaceholder}
                        onChange={(e) => updateDomain(dom.id, { vault_name: e.target.value })}
                      />
                    </div>
                    <div className="space-y-1">
                      <label htmlFor={`obs-inbox-${dom.id}`} className="block text-xs font-medium text-stone-600">
                        {tn.fields.inboxSubdir}
                      </label>
                      <Input
                        id={`obs-inbox-${dom.id}`}
                        size="sm"
                        value={cfg.inbox_subdir}
                        placeholder={tn.fields.inboxSubdirPlaceholder}
                        className="font-mono"
                        onChange={(e) => updateDomain(dom.id, { inbox_subdir: e.target.value })}
                      />
                    </div>
                  </div>

                  <div className="space-y-2.5 pt-0.5">
                    <div className="flex items-center justify-between gap-3">
                      <span className="text-xs text-stone-700">{tn.fields.indexForSearch}</span>
                      <Switch
                        checked={cfg.index_for_search}
                        aria-label={tn.fields.indexForSearch}
                        onCheckedChange={(checked) => updateDomain(dom.id, { index_for_search: checked })}
                      />
                    </div>

                    <div className="flex items-start justify-between gap-3">
                      <div className="min-w-0">
                        <div className="text-xs text-stone-700">{tn.fields.allowAiWrite}</div>
                        <p className="text-xs text-stone-400">{tn.fields.allowAiWriteHint}</p>
                      </div>
                      <Switch
                        checked={cfg.allow_ai_write}
                        aria-label={tn.fields.allowAiWrite}
                        onCheckedChange={(checked) => updateDomain(dom.id, { allow_ai_write: checked })}
                      />
                    </div>

                    <div className="flex items-start justify-between gap-3">
                      <div className="min-w-0">
                        <div className="text-xs text-stone-700">{tn.fields.exportMemoryView}</div>
                        <p className="text-xs text-stone-400">{tn.fields.exportMemoryViewHint}</p>
                        {cfg.enabled && cfg.export_memory_view && st?.last_memory_export_at && (
                          <p className="mt-0.5 text-xs tabular-nums text-stone-400">
                            {tn.lastExported(st.last_memory_export_at.slice(0, 16).replace("T", " "))}
                          </p>
                        )}
                      </div>
                      <div className="flex shrink-0 items-center gap-2">
                        {cfg.enabled && cfg.export_memory_view && !dirty && st?.exists && (
                          <Button
                            variant="secondary"
                            size="xs"
                            loading={exportingDomain === dom.id}
                            disabled={Boolean(exportingDomain)}
                            onClick={() => void exportNow(dom.id)}
                          >
                            <RefreshCw className="h-3 w-3" aria-hidden="true" />
                            {tn.exportNow}
                          </Button>
                        )}
                        <Switch
                          checked={cfg.export_memory_view}
                          aria-label={tn.fields.exportMemoryView}
                          onCheckedChange={(checked) => updateDomain(dom.id, { export_memory_view: checked })}
                        />
                      </div>
                    </div>
                  </div>
                </div>
              )}
            </div>
          );
        })}
      </div>

      {(dirty || error) && (
        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-stone-200/80 bg-stone-50/70 px-4 py-2.5">
          <div className="min-w-0 flex-1">
            {error && <FieldError message={error} />}
          </div>
          {dirty && (
            <div className="flex items-center gap-2">
              <Button
                variant="secondary"
                size="xs"
                disabled={saving}
                onClick={() => { if (saved) setDraft(cloneJson(saved)); setError(null); }}
              >
                {tn.resetBtn}
              </Button>
              <Button variant="primary" size="xs" loading={saving} onClick={() => void save()}>
                <FolderOpen className="h-3 w-3" aria-hidden="true" />
                {tn.saveBtn}
              </Button>
            </div>
          )}
        </div>
      )}
    </section>
  );
}
