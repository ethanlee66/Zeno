import { useCallback, useEffect, useMemo, useState } from "react";
import { AlertTriangle, Check, ChevronDown, ChevronRight, Plus, RefreshCw, RotateCcw, Sparkles, Terminal, Trash2 } from "lucide-react";
import { fetchRunners, saveRunners } from "../api";
import { tr, useT } from "../i18n";
import type { ExternalRunnerConfig, RunnerModelsResponse, RunnersConfigResponse, TaskModelsConfig, TypeModelValue } from "../types";
import { errMsg } from "../utils/common";
import type { ToastFn } from "../utils/useTodoActions";
import { FieldError, LabeledField, StatusDot } from "./FormBits";
import { EMPTY_RUNNER_SELECTION, invalidateRunnerModelsCache, RunnerModelPicker, runnerModelLabel, toRunnerSelection, type RunnerModelSelection } from "./RunnerModelPicker";
import { type CarryOverSuggestion, MODEL_KEYS, type ModelKey, sameModel, staleModelKeys } from "./runnerModelDefaults";
import { PluginDropZone } from "./plugins/PluginDropZone";
import { PluginInstallDialog } from "./plugins/PluginInstallDialog";
import { RunnerPluginAdd } from "./plugins/RunnerPluginAdd";
import { useRunnerPlugin } from "./plugins/useRunnerPlugin";
import { Badge, Button, Collapsible, CopyIcon, Input, Skeleton, Switch, Tooltip, useConfirm } from "./ui";

/** Built-in runners with an owner `allow_spawn` switch in `task_runner.runners.<id>`, and its default when unset. */
const SPAWN_DEFAULTS: Record<string, boolean> = { codex: true, claude: true, agy: true, opencode: false };
const BUILTIN_BINARY_RUNNERS = [
  { id: "codex", label: "Codex CLI" },
  { id: "opencode", label: "OpenCode CLI" },
  { id: "agy", label: "Antigravity CLI" },
] as const;
const RUNNER_INSTALL_CMD: Record<string, string> = {
  codex: "npm install -g @openai/codex",
  opencode: "npm install -g opencode-ai",
};

const binaryPathsOf = (rc: RunnersConfigResponse["runners_config"]): Record<string, string> => Object.fromEntries(
  BUILTIN_BINARY_RUNNERS.map(({ id }) => [id, typeof rc?.[id]?.binary === "string" ? rc[id].binary : ""]),
);

const spawnFlagsOf = (rc: RunnersConfigResponse["runners_config"]) => Object.fromEntries(
  Object.entries(SPAWN_DEFAULTS).map(([id, def]) => {
    const v = rc?.[id]?.allow_spawn;
    return [id, typeof v === "boolean" ? v : def];
  }),
) as Record<string, boolean>;

/** Whole number within `[min, max]`? (inputs stay strings while typing) */
export const inRange = (raw: string, min: number, max: number) => {
  const t = raw.trim(), n = Number(t);
  return /^\d+$/.test(t) && n >= min && n <= max;
};

export const ErrorAlert = ({ text }: { text: string }) => (
  <div role="alert" className="rounded-lg border border-rose-200 bg-rose-50 px-3 py-2 text-xs text-rose-700">{text}</div>
);

/** Default-model rows (design task-sessions.md §16): picker value ↔ saved value helpers. */
const selOf = (v: TypeModelValue): RunnerModelSelection =>
  (v === null || v === "runner_default" ? EMPTY_RUNNER_SELECTION : toRunnerSelection(v.provider, v.model, v.options));

const valueOf = (key: ModelKey, s: RunnerModelSelection): TypeModelValue => {
  if (!s.provider && !s.model) return key === "default" ? null : "runner_default";
  return { provider: s.provider, model: s.model, options: s.optionId && s.optionValue ? { [s.optionId]: s.optionValue } : {} };
};

export const incompleteModel = (v: TypeModelValue) => v !== null && v !== "runner_default" && (!v.provider.trim() || !v.model.trim());

/** Settings → 执行器 → 任务执行器 (`config/runtime.json → task_runner`): choose built-in CLI runner or external plugin. */
export function TaskRunnerSection({ onToast, onSaved, onDirtyChange }: {
  onToast: ToastFn; onSaved: () => void; onDirtyChange?: (dirty: boolean) => void;
}) {
  const t = useT().settings.coding, tp = t.runnerPlugin;
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [errorText, setErrorText] = useState("");
  const [data, setData] = useState<RunnersConfigResponse | null>(null);
  const [active, setActive] = useState("codex");
  const [external, setExternal] = useState<Record<string, ExternalRunnerConfig>>({});
  const [spawnFlags, setSpawnFlags] = useState<Record<string, boolean>>(() => spawnFlagsOf(undefined));
  const [binaryPaths, setBinaryPaths] = useState<Record<string, string>>(() => binaryPathsOf(undefined));
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [advOpen, setAdvOpen] = useState(false);
  const [addOpen, setAddOpen] = useState(false);
  const { confirm, dialog: confirmDialog } = useConfirm();

  const apply = (res: RunnersConfigResponse) => {
    setData(res);
    setActive(res.active || "codex");
    setExternal(res.external ?? {});
    setSpawnFlags(spawnFlagsOf(res.runners_config));
    setBinaryPaths(binaryPathsOf(res.runners_config));
  };

  const load = useCallback(async () => {
    setLoading(true); setErrorText("");
    try {
      apply(await fetchRunners());
    } catch (err) {
      setErrorText(errMsg(err, tr().settings.coding.runnerLoadFailed));
    } finally {
      setLoading(false);
    }
  }, []);
  useEffect(() => { void load(); }, [load]);

  const savedSpawnFlags = useMemo(() => spawnFlagsOf(data?.runners_config), [data]);
  const savedBinaryPaths = useMemo(() => binaryPathsOf(data?.runners_config), [data]);
  const spawnFlagsChanged = Object.keys(SPAWN_DEFAULTS).some((id) => spawnFlags[id] !== savedSpawnFlags[id]);
  const binaryPathsChanged = BUILTIN_BINARY_RUNNERS.some(({ id }) => (binaryPaths[id] ?? "").trim() !== (savedBinaryPaths[id] ?? "").trim());
  const dirty = useMemo(() => {
    if (!data) return false;
    return active !== data.active || JSON.stringify(external) !== JSON.stringify(data.external ?? {})
      || spawnFlagsChanged || binaryPathsChanged;
  }, [data, active, external, spawnFlagsChanged, binaryPathsChanged]);
  useEffect(() => { onDirtyChange?.(dirty); }, [dirty, onDirtyChange]);

  const rows = useMemo(() => {
    const base = data?.runners ?? [];
    const byId = new Map(base.map((r) => [r.id, r]));
    const out = base.filter((r) => r.builtin || (r.id.startsWith("external:") && r.id.slice(9) in external));
    for (const [name, cfg] of Object.entries(external)) {
      const id = `external:${name}`;
      if (!byId.has(id)) {
        out.push({
          id, label: cfg.label || name, active: active === id, available: true, builtin: false,
          capabilities: { id, label: cfg.label || name, manages_worktree: false, supports_followup: false, supports_model_catalog: false, supports_open_external: false, supports_read_only: false },
        });
      }
    }
    return out;
  }, [data, external, active]);

  /** An installed or removed package is saved already: take the server's state, keep the rest of the draft. */
  function adoptPlugin(res: RunnersConfigResponse, name: string) {
    setData(res);
    setActive((cur) => (cur === data?.active ? res.active : cur));
    setExternal((prev) => {
      const next = { ...prev };
      if (res.external[name]) next[name] = res.external[name]; else delete next[name];
      return Object.fromEntries(Object.entries(next).sort(([a], [b]) => (a < b ? -1 : 1))); // server order, for `dirty`
    });
    invalidateRunnerModelsCache();
    onSaved();
  }
  const plugin = useRunnerPlugin(adoptPlugin, onToast);

  function addExternal(name: string, cfg: Pick<ExternalRunnerConfig, "command" | "args" | "label">) {
    // Keep fields the form does not edit (allow_spawn, start_timeout_secs, env…) when re-adding an existing name.
    setExternal((prev) => {
      const { args: _a, label: _l, ...rest } = prev[name] ?? { command: "" };
      return { ...prev, [name]: { ...rest, ...cfg } };
    });
    setAddOpen(false);
  }

  async function uninstallPlugin(id: string, label: string) {
    if (await confirm({ title: tp.uninstallTitle(label), description: tp.uninstallDesc, confirmText: tp.uninstallConfirm, tone: "danger" })) await plugin.uninstall(id, label);
  }

  function removeExternal(name: string) {
    setExternal((prev) => {
      const next = { ...prev };
      delete next[name];
      return next;
    });
    if (active === `external:${name}`) setActive("codex");
  }

  async function handleSave() {
    if (!dirty || saving) return;
    setSaving(true); setErrorText("");
    try {
      let runnersConfig: Record<string, Record<string, unknown>> | undefined;
      if (spawnFlagsChanged || binaryPathsChanged) {
        runnersConfig = { ...(data?.runners_config ?? {}) };
        for (const id of Object.keys(SPAWN_DEFAULTS)) {
          if (spawnFlags[id] !== savedSpawnFlags[id]) {
            runnersConfig[id] = { ...(runnersConfig[id] ?? {}), allow_spawn: spawnFlags[id] };
          }
        }
        for (const { id } of BUILTIN_BINARY_RUNNERS) {
          const nextBin = (binaryPaths[id] ?? "").trim();
          const prevBin = (savedBinaryPaths[id] ?? "").trim();
          if (nextBin !== prevBin) {
            const cur = { ...(runnersConfig[id] ?? {}) };
            if (nextBin) cur.binary = nextBin;
            else delete cur.binary;
            runnersConfig[id] = cur;
          }
        }
      }
      const res = await saveRunners({
        active, external,
        ...(runnersConfig ? { runners_config: runnersConfig } : {}),
      });
      apply(res);
      invalidateRunnerModelsCache();
      onSaved();
      onToast(t.runnerSaved);
    } catch (err) {
      setErrorText(errMsg(err, t.runnerSaveFailed));
    } finally {
      setSaving(false);
    }
  }

  return (
    <PluginDropZone busy={plugin.busy !== null} onFile={(file) => void plugin.inspect(file)} onProblem={plugin.setProblem}>{(pickButton) => (
    <section className="space-y-3 rounded-xl border border-stone-200/90 bg-white p-4">
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2">
            <Terminal className="h-4 w-4 text-stone-700" aria-hidden="true" />
            <h3 className="text-sm font-semibold text-stone-900">{t.runnerTitle}</h3>
          </div>
          <p className="mt-1 text-xs leading-relaxed text-stone-500">{t.runnerHelp}</p>
        </div>
        <Button variant="secondary" size="xs" loading={loading} onClick={() => void load()}>
          {!loading && <RefreshCw className="h-3 w-3" />}{t.runnerRefresh}
        </Button>
      </div>

      {errorText && <ErrorAlert text={errorText} />}
      {plugin.problem && <ErrorAlert text={plugin.problem} />}

      {loading && !data ? (
        <Skeleton className="h-28 w-full rounded-lg" />
      ) : (
        <>
          <div className="divide-y divide-stone-100 overflow-hidden rounded-lg border border-stone-200/80">
            {rows.map((r) => {
              const selected = active === r.id;
              const extKey = r.id.startsWith("external:") ? r.id.slice(9) : null;
              const spawnBuiltin = r.id in SPAWN_DEFAULTS;
              const inUse = selected || data?.active === r.id;
              let removeTip = t.runnerExternalRemove;
              if (r.package) removeTip = inUse ? tp.uninstallBlocked : tp.uninstall;
              const spawnOn = extKey ? Boolean(external[extKey]?.allow_spawn) : spawnBuiltin ? spawnFlags[r.id] : null;
              const setSpawn = (on: boolean) => {
                if (extKey) {
                  setExternal((prev) => {
                    if (!prev[extKey]) return prev;
                    const { allow_spawn: _s, ...rest } = prev[extKey];
                    return { ...prev, [extKey]: on ? { ...rest, allow_spawn: true } : rest };
                  });
                } else setSpawnFlags((prev) => ({ ...prev, [r.id]: on }));
              };
              return (
                <div key={r.id} className={`flex flex-wrap items-center gap-3 px-3 py-2.5 transition-colors ${selected ? "bg-indigo-50/45" : "hover:bg-stone-50/70"}`}>
                  <button
                    type="button"
                    onClick={() => setActive(r.id)}
                    className="flex min-w-0 flex-1 cursor-pointer items-start gap-2.5 text-left"
                  >
                    <span className={`mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center rounded-full border ${selected ? "border-indigo-600 bg-indigo-600 text-white" : "border-stone-300 bg-white"}`}>
                      {selected && <Check className="h-2.5 w-2.5 stroke-[3]" />}
                    </span>
                    <span className="min-w-0 flex-1 space-y-0.5">
                      <span className="flex flex-wrap items-center gap-1.5">
                        <span className="text-sm font-medium text-stone-900">{r.label}</span>
                        {!r.builtin && <Badge tone="indigo">{t.runnerExternal}</Badge>}
                        {r.package && <span className="text-xs tabular-nums text-stone-500">{r.package.version}</span>}
                        <StatusDot ok={r.available} warn={!r.available} />
                        {!r.available && <span className="text-xs text-amber-700">{t.runnerUnavailable}</span>}
                      </span>
                      {!r.available && r.error && <span className="block text-xs text-amber-700">{r.error}</span>}
                      {!r.available && r.builtin && RUNNER_INSTALL_CMD[r.id] && (
                        <span className="mt-1 inline-flex flex-wrap items-center gap-1.5 rounded-md border border-amber-200/80 bg-amber-50/70 px-2 py-0.5 font-mono text-2xs text-stone-700" onClick={(e) => e.stopPropagation()}>
                          <span className="font-sans text-amber-800">{t.runnerInstallPrefix}</span>
                          <code className="select-all">{RUNNER_INSTALL_CMD[r.id]}</code>
                          <button
                            type="button"
                            onClick={(e) => {
                              e.stopPropagation();
                              void navigator.clipboard?.writeText(RUNNER_INSTALL_CMD[r.id]);
                              setCopiedId(r.id);
                              window.setTimeout(() => setCopiedId((cur) => (cur === r.id ? null : cur)), 1500);
                            }}
                            className="inline-flex cursor-pointer items-center gap-1 font-sans text-2xs font-medium text-indigo-600 hover:text-indigo-700"
                          >
                            <CopyIcon copied={copiedId === r.id} className="h-3 w-3" />
                            <span>{copiedId === r.id ? t.runnerCopied : t.runnerCopyCmd}</span>
                          </button>
                        </span>
                      )}
                      {!r.available && r.id === "agy" && (
                        <span className="block text-2xs text-stone-500">{t.runnerAgyInstallHint}</span>
                      )}
                    </span>
                  </button>
                  {spawnOn !== null && (
                    <Tooltip content={t.runnerAllowSpawnTip}>
                      <span className="inline-flex shrink-0">
                        <Switch checked={spawnOn} onCheckedChange={setSpawn} label={t.runnerAllowSpawn} />
                      </span>
                    </Tooltip>
                  )}
                  {extKey && (
                    <Tooltip content={removeTip}>
                      <span className="inline-flex shrink-0">
                        <Button
                          variant="danger-ghost" size="icon-xs" aria-label={r.package ? tp.uninstall : t.runnerExternalRemove} disabled={plugin.busy !== null || (Boolean(r.package) && inUse)}
                          onClick={() => { if (r.package) void uninstallPlugin(extKey, r.label); else removeExternal(extKey); }}
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                        </Button>
                      </span>
                    </Tooltip>
                  )}
                </div>
              );
            })}
          </div>

          <div className="flex flex-wrap items-center justify-between gap-2 pt-0.5">
            <button
              type="button"
              onClick={() => setAdvOpen((o) => !o)}
              aria-expanded={advOpen}
              className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg px-1.5 py-1 text-xs font-medium text-stone-500 transition hover:bg-stone-100 hover:text-stone-800"
            >
              {advOpen ? <ChevronDown className="h-3.5 w-3.5 text-stone-400" /> : <ChevronRight className="h-3.5 w-3.5 text-stone-400" />}
              <span>{t.runnerAdvanced}</span>
            </button>
            <Button variant="ghost" size="xs" onClick={() => setAddOpen((o) => !o)} aria-expanded={addOpen} className="text-stone-500 hover:text-stone-800">
              <Plus className="h-3 w-3" />{t.runnerExternalAdd}
            </Button>
          </div>

          {!addOpen && <p className="text-2xs text-stone-500">{t.runnerPluginNote}</p>}

          {/* One block with its own spacing: closed, the two parts must not leave gaps. */}
          <div className="-mt-3">
            <Collapsible open={advOpen}>
              <div className="mt-3 space-y-2 border-t border-stone-100 pt-3">
                <div>
                  <div className="text-xs font-medium text-stone-700">{t.runnerBinaryTitle}</div>
                  <p className="mt-0.5 text-2xs text-stone-500">{t.runnerBinaryHint}</p>
                </div>
                <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
                  {BUILTIN_BINARY_RUNNERS.map(({ id, label }) => (
                    <LabeledField key={id} label={label}>
                      <Input
                        size="sm"
                        value={binaryPaths[id] ?? ""}
                        onChange={(e) => setBinaryPaths((prev) => ({ ...prev, [id]: e.target.value }))}
                        placeholder={t.runnerBinaryPlaceholder}
                        className="font-mono"
                      />
                    </LabeledField>
                  ))}
                </div>
              </div>
            </Collapsible>

            <Collapsible open={addOpen}><div className="pt-3"><RunnerPluginAdd pickButton={pickButton} onAddCommand={addExternal} /></div></Collapsible>
          </div>

          {dirty && (
            <div className="flex flex-wrap items-center justify-between gap-2 border-t border-stone-100 pt-2.5">
              <span className="inline-flex items-center gap-1.5 text-xs font-medium text-amber-700"><StatusDot warn />{t.unsaved}</span>
              <div className="flex items-center gap-1.5">
                <Button variant="secondary" size="xs" disabled={saving} onClick={() => { if (data) apply(data); setErrorText(""); }}>
                  <RotateCcw className="h-3 w-3" />{t.revert}
                </Button>
                <Button variant="primary" size="xs" loading={saving} onClick={() => void handleSave()}>
                  {saving ? t.saving : t.runnerSave}
                </Button>
              </div>
            </div>
          )}
        </>
      )}
      {plugin.pending && (
        <PluginInstallDialog
          inspection={plugin.pending.inspection} titles={tp} installing={plugin.busy === "install"} onCancel={plugin.cancel}
          onInstall={() => void plugin.install().then((ok) => { if (ok) setAddOpen(false); })}
        />
      )}
      {confirmDialog}
    </section>
    )}</PluginDropZone>
  );
}

/** Display label of a runner id (registry summary label, else the raw id). */
const runnerLabelOf = (rm: RunnerModelsResponse, id: string) =>
  rm.runners?.find((r) => r.id === id)?.label ?? (id === rm.runner_id ? rm.capabilities?.label : undefined) ?? id;

/** Settings → 执行器 → <runner> 默认模型 (design task-sessions.md §16). */
export function ModelsSection({ runnerModels, loadError, draft, saved, suggestion, onChange, onApplySuggestion, onDismissSuggestion }: {
  runnerModels: RunnerModelsResponse | null; loadError: string; draft: TaskModelsConfig; saved: TaskModelsConfig;
  suggestion: CarryOverSuggestion | null; onChange: (p: Partial<TaskModelsConfig>) => void;
  onApplySuggestion: () => void; onDismissSuggestion: () => void;
}) {
  const t = useT().settings.coding;
  const tp = useT().verify.picker;
  const rm = runnerModels;
  const runnerLabel = rm?.runner_id ? runnerLabelOf(rm, rm.runner_id) : null;
  const stale = rm ? staleModelKeys(rm, draft) : [];
  const globalSummary = draft.default ? runnerModelLabel(rm, draft.default.provider, draft.default.model) : tp.runnerDefault;
  function valueLabel(k: ModelKey, v: TypeModelValue): string {
    if (v === "runner_default") return tp.runnerDefault;
    if (v === null) return k === "default" ? tp.runnerDefault : t.followGlobal;
    return runnerModelLabel(rm, v.provider, v.model);
  }
  return (
    <section className="space-y-3 rounded-xl border border-stone-200/90 bg-white p-4">
      <div>
        <h3 className="text-sm font-semibold text-stone-900">{t.modelsTitle(runnerLabel)}</h3>
        <p className="mt-1 text-xs leading-relaxed text-stone-500">{t.modelsHelp}</p>
      </div>
      {!rm && loadError && <ErrorAlert text={loadError} />}
      {!rm && !loadError && <Skeleton className="h-36 w-full rounded-lg" />}
      {rm && !rm.runner_available && (
        <div role="note" className="flex items-start gap-2 rounded-lg border border-amber-200 bg-amber-50 px-3 py-2 text-xs text-amber-800">
          <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />{t.modelsRunnerUnavailable(runnerLabel ?? rm.runner_id ?? "")}
        </div>
      )}
      {rm?.runner_available && (
        <>
          {suggestion && runnerLabel && (
            <div role="note" className="flex flex-wrap items-start gap-x-3 gap-y-2 rounded-lg border border-indigo-200/80 bg-indigo-50/50 px-3 py-2 text-xs text-stone-700">
              <Sparkles className="mt-0.5 h-3.5 w-3.5 shrink-0 text-indigo-600" />
              <div className="min-w-0 flex-1 space-y-1">
                <p>{t.modelsSuggest(runnerLabel, suggestion.from ? runnerLabelOf(rm, suggestion.from) : t.modelsLegacySource)}</p>
                <ul className="flex flex-wrap gap-x-3 gap-y-0.5 text-stone-600">
                  {MODEL_KEYS.filter((k) => suggestion.models[k] !== null).map((k) => (
                    <li key={k}><span className="text-stone-500">{t.modelsRows[k]}</span> <span className="font-medium text-stone-800">{valueLabel(k, suggestion.models[k])}</span></li>
                  ))}
                </ul>
                {suggestion.unmatched.length > 0 && (
                  <p className="text-amber-700">{t.modelsSuggestUnmatched(suggestion.unmatched.map((u) => `${t.modelsRows[u.key]} · ${u.model}`), runnerLabel)}</p>
                )}
              </div>
              <div className="flex shrink-0 items-center gap-1.5">
                <Button variant="ghost" size="xs" onClick={onDismissSuggestion}>{t.modelsSuggestDismiss}</Button>
                <Button variant="secondary" size="xs" onClick={onApplySuggestion}>{t.modelsSuggestApply}</Button>
              </div>
            </div>
          )}
          <div className="divide-y divide-stone-100 overflow-hidden rounded-lg border border-stone-200/80">
            {MODEL_KEYS.map((k) => {
              const v = draft[k];
              const isStale = stale.includes(k) && sameModel(v, saved[k]);
              return (
                <div key={k} className="grid grid-cols-1 items-center gap-2 px-3 py-2.5 sm:grid-cols-[minmax(0,1fr)_minmax(0,1.4fr)]">
                  <div className="min-w-0">
                    <div className="text-sm font-medium text-stone-900">{t.modelsRows[k]}</div>
                    <p className="text-xs text-stone-400">{t.modelsRowHelp[k === "general" && rm.runner_id?.startsWith("external:") ? "generalPlugin" : k]}</p>
                  </div>
                  <div className="min-w-0 space-y-1">
                    <RunnerModelPicker
                      runnerModels={rm} value={selOf(v)} onChange={(sel) => onChange({ [k]: valueOf(k, sel) })}
                      inherit={k === "default" ? undefined : { label: t.followGlobal, summary: globalSummary, active: v === null, onPick: () => onChange({ [k]: null }) }}
                    />
                    <FieldError message={(isStale && t.modelStale) || (incompleteModel(v) && tp.pickModel) || null} />
                  </div>
                </div>
              );
            })}
          </div>
        </>
      )}
    </section>
  );
}
