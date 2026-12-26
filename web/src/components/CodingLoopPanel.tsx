import { useCallback, useEffect, useMemo, useState } from "react";
import { RotateCcw } from "lucide-react";
import { ApiError, fetchCodingLoopConfig, saveCodingLoopConfig } from "../api";
import { tr, useT } from "../i18n";
import type {
  CodingLoopConfig, CodingLoopConfigResponse, CodingLoopPatch, DispatchQueueConfig,
  RunnerModelsResponse, TaskModelsConfig, TypeModelValue,
} from "../types";
import { errMsg } from "../utils/common";
import type { ToastFn } from "../utils/useTodoActions";
import { ErrorAlert, incompleteModel, inRange, ModelsSection, TaskRunnerSection } from "./CodingLoopRunnerSection";
import { LabeledField, StatusDot } from "./FormBits";
import { invalidateRunnerModelsCache, loadRunnerModelsCached } from "./RunnerModelPicker";
import { deriveCarryOver, effectiveRunnerModels, EMPTY_MODELS, MODEL_KEYS, modelsPatchRows, type ModelKey, sameModel, sameModels } from "./runnerModelDefaults";
import { SettingsTabBar } from "./settings/SettingsTabBar";
import { Button, Input, SegmentedControl, Skeleton, Switch } from "./ui";
import { WorktreeInventory } from "./WorktreeInventory";

type Tab = "settings" | "worktree";

/** `maxRunning` stays as typed until it is saved. */
interface QueueDraft { maxRunning: string; paused: boolean; }

interface Draft {
  queue: QueueDraft;
  autoDraftReply: boolean;
  models: TaskModelsConfig;
  modelsRunner: string | null;
}

const toDraft = (c: CodingLoopConfig): Draft => ({
  queue: { maxRunning: String(c.queue.max_running), paused: c.queue.paused },
  autoDraftReply: c.auto_draft_reply,
  models: { ...EMPTY_MODELS },
  modelsRunner: null,
});

function rebaseModels(saved: Draft, draft: Draft, config: CodingLoopConfig, rm: RunnerModelsResponse): { saved: Draft; draft: Draft } {
  const runner = rm.runner_id ?? null;
  const next = effectiveRunnerModels(config, rm).models;
  const models = { ...next };
  const sameRunner = draft.modelsRunner === null || draft.modelsRunner === runner;
  if (sameRunner) for (const k of MODEL_KEYS) if (!sameModel(draft.models[k], saved.models[k])) (models as Record<ModelKey, TypeModelValue>)[k] = draft.models[k];
  return { saved: { ...saved, models: next, modelsRunner: runner }, draft: { ...draft, models, modelsRunner: runner } };
}

function buildPatch(saved: Draft, d: Draft, config: CodingLoopConfig, rm: RunnerModelsResponse | null): CodingLoopPatch {
  const p: CodingLoopPatch = {};
  const q: Partial<DispatchQueueConfig> = {};
  if (d.queue.maxRunning !== saved.queue.maxRunning) q.max_running = Number(d.queue.maxRunning);
  if (d.queue.paused !== saved.queue.paused) q.paused = d.queue.paused;
  if (Object.keys(q).length) p.queue = q;
  if (d.autoDraftReply !== saved.autoDraftReply) p.auto_draft_reply = d.autoDraftReply;
  const rows = d.modelsRunner && rm?.runner_id === d.modelsRunner
    ? modelsPatchRows(rm, Boolean(config.models_by_runner?.[d.modelsRunner]), saved.models, d.models) : null;
  if (d.modelsRunner && rows) p.models_by_runner = { [d.modelsRunner]: rows };
  return p;
}

function QueueSection({ draft, meta, error, onChange }: {
  draft: QueueDraft; meta: CodingLoopConfigResponse; error?: string; onChange: (p: Partial<QueueDraft>) => void;
}) {
  const t = useT().settings.coding;
  const lim = meta.limits["queue.max_running"], st = meta.queue_status;
  return (
    <section className="space-y-3 rounded-xl border border-stone-200/90 bg-white p-4">
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div className="min-w-0">
          <h3 className="text-sm font-semibold text-stone-900">{t.queueTitle}</h3>
          <p className="mt-1 text-xs leading-relaxed text-stone-500">{t.queueHelp}</p>
        </div>
        {st && <span className="shrink-0 text-xs tabular-nums text-stone-500">{t.queueStatus(st.running, st.waiting)}</span>}
      </div>
      <LabeledField label={t.maxRunning} hint={lim ? t.range(lim.min, lim.max) : undefined} help={t.maxRunningHelp(draft.maxRunning)} error={error}>
        <Input size="sm" type="number" min={lim?.min} max={lim?.max} value={draft.maxRunning} error={Boolean(error)} className="w-28 font-mono"
          onChange={(e) => onChange({ maxRunning: e.target.value })} />
      </LabeledField>
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0">
          <div className="text-sm font-medium text-stone-900">{t.queuePaused}</div>
          <p className="text-xs text-stone-500">{t.queuePausedHelp}</p>
        </div>
        <Switch checked={draft.paused} onCheckedChange={(paused) => onChange({ paused })} aria-label={t.queuePaused} />
      </div>
    </section>
  );
}

function AutoDraftReplySection({ checked, onChange }: { checked: boolean; onChange: (checked: boolean) => void }) {
  const t = useT().settings.coding;
  return (
    <section className="flex items-center justify-between gap-3 rounded-xl border border-stone-200/90 bg-white p-4">
      <div className="min-w-0">
        <h3 className="text-sm font-semibold text-stone-900">{t.autoDraftReply}</h3>
        <p className="mt-1 text-xs leading-relaxed text-stone-500">{t.autoDraftReplyHelp}</p>
      </div>
      <Switch checked={checked} onCheckedChange={onChange} aria-label={t.autoDraftReply} />
    </section>
  );
}

/** Settings → 执行器: runner & models, queue, automatic reply drafts, and workspaces tab. */
export function CodingLoopPanel({ onToast, onDirtyChange }: {
  onToast: ToastFn; onDirtyChange?: (dirty: boolean) => void;
}) {
  const t = useT().settings.coding;
  const [tab, setTab] = useState<Tab>("settings");
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [errorText, setErrorText] = useState("");
  const [meta, setMeta] = useState<CodingLoopConfigResponse | null>(null);
  const [saved, setSaved] = useState<Draft | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [runnerDirty, setRunnerDirty] = useState(false);
  const [modelsRefreshKey, setModelsRefreshKey] = useState(0);
  const [runnerModels, setRunnerModels] = useState<RunnerModelsResponse | null>(null);
  const [runnerModelsError, setRunnerModelsError] = useState("");
  const [dismissedSuggest, setDismissedSuggest] = useState<string[]>([]);

  useEffect(() => {
    let cancelled = false;
    setRunnerModelsError("");
    loadRunnerModelsCached()
      .then((res) => { if (!cancelled) setRunnerModels(res); })
      .catch((err) => { if (!cancelled) setRunnerModelsError(errMsg(err, tr().settings.coding.modelsLoadFailed)); });
    return () => { cancelled = true; };
  }, [modelsRefreshKey]);

  const apply = (res: CodingLoopConfigResponse) => {
    setMeta(res);
    setSaved(toDraft(res.config));
    setDraft(toDraft(res.config));
  };

  const load = useCallback(async () => {
    setLoading(true); setErrorText("");
    try {
      apply(await fetchCodingLoopConfig());
    } catch (err) {
      setErrorText(errMsg(err, tr().settings.coding.loadFailed));
    } finally {
      setLoading(false);
    }
  }, []);
  useEffect(() => { void load(); }, [load]);

  useEffect(() => {
    if (!meta || !runnerModels || !saved || !draft) return;
    const next = rebaseModels(saved, draft, meta.config, runnerModels);
    if (JSON.stringify(next.saved) !== JSON.stringify(saved)) setSaved(next.saved);
    if (JSON.stringify(next.draft) !== JSON.stringify(draft)) setDraft(next.draft);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- only a new config / model list re-derives
  }, [meta, runnerModels]);

  const suggestion = useMemo(() => (meta && runnerModels ? deriveCarryOver(meta.config, runnerModels) : null), [meta, runnerModels]);
  const suggestionShown = Boolean(suggestion && draft && runnerModels?.runner_id && !dismissedSuggest.includes(runnerModels.runner_id)
    && draft.modelsRunner === runnerModels.runner_id && !sameModels(draft.models, suggestion.models));

  const dirty = useMemo(() => Boolean(saved && draft && JSON.stringify(saved) !== JSON.stringify(draft)), [saved, draft]);
  useEffect(() => { onDirtyChange?.(dirty || runnerDirty); }, [dirty, runnerDirty, onDirtyChange]);

  const queueError = useMemo(() => {
    const lim = meta?.limits["queue.max_running"];
    if (!draft || inRange(draft.queue.maxRunning, lim?.min ?? 1, lim?.max ?? 10)) return undefined;
    return t.outOfRange(lim?.min ?? 1, lim?.max ?? 10);
  }, [draft, meta, t]);
  const modelsInvalid = Boolean(draft && MODEL_KEYS.some((k) => incompleteModel(draft.models[k])));
  const invalid = modelsInvalid || queueError !== undefined;

  const patch = (p: Partial<Draft>) => setDraft((d) => (d ? { ...d, ...p } : d));
  const patchQueue = (p: Partial<QueueDraft>) => setDraft((d) => (d ? { ...d, queue: { ...d.queue, ...p } } : d));
  const patchModels = (p: Partial<TaskModelsConfig>) => setDraft((d) => (d ? { ...d, models: { ...d.models, ...p } } : d));

  async function handleSave() {
    if (!saved || !draft || !meta || invalid || saving) return;
    setSaving(true); setErrorText("");
    try {
      const patchBody = buildPatch(saved, draft, meta.config, runnerModels);
      apply(await saveCodingLoopConfig(patchBody, meta.version));
      if (patchBody.models_by_runner) { invalidateRunnerModelsCache(); setModelsRefreshKey((n) => n + 1); }
      onToast(t.saved);
    } catch (err) {
      if (err instanceof ApiError && err.status === 409) {
        onToast(t.conflict, { tone: "error" });
        await load();
      } else {
        setErrorText(errMsg(err, t.saveFailed));
      }
    } finally {
      setSaving(false);
    }
  }

  const header = (
    <SettingsTabBar tab={tab}><SegmentedControl size="md" value={tab} onChange={setTab} options={[
      { value: "settings", label: <span className="inline-flex items-center gap-1.5">{t.tabs.settings}{(dirty || runnerDirty) && <span className="h-1.5 w-1.5 rounded-full bg-amber-500" aria-label={t.unsaved} />}</span> },
      { value: "worktree", label: t.tabs.worktree },
    ]} /></SettingsTabBar>
  );

  if (tab === "worktree") {
    return (
      <div className="space-y-4">
        {header}
        <WorktreeInventory />
      </div>
    );
  }

  if (loading && !draft) {
    return (
      <div className="space-y-4">
        {header}
        <Skeleton className="h-20 w-full rounded-xl" />
        <Skeleton className="h-44 w-full rounded-xl" />
      </div>
    );
  }

  if (!draft || !meta) {
    return (
      <div className="space-y-4">
        {header}
        {errorText && <ErrorAlert text={errorText} />}
      </div>
    );
  }

  return (
    <div className="space-y-4">
      {header}
      {errorText && <ErrorAlert text={errorText} />}

      <TaskRunnerSection onToast={onToast} onSaved={() => setModelsRefreshKey((n) => n + 1)} onDirtyChange={setRunnerDirty} />
      <ModelsSection
        runnerModels={runnerModels} loadError={runnerModelsError} draft={draft.models} saved={saved?.models ?? draft.models}
        suggestion={suggestionShown ? suggestion : null} onChange={patchModels}
        onApplySuggestion={() => { if (suggestion) patch({ models: { ...suggestion.models } }); }}
        onDismissSuggestion={() => { const id = runnerModels?.runner_id; if (id) setDismissedSuggest((l) => [...l, id]); }}
      />
      <QueueSection draft={draft.queue} meta={meta} error={queueError} onChange={patchQueue} />
      <AutoDraftReplySection checked={draft.autoDraftReply} onChange={(autoDraftReply) => patch({ autoDraftReply })} />

      {dirty && (
        <div className="sticky -bottom-4 z-10 -mx-4 -mb-4 border-t border-stone-200/90 bg-white/95 px-4 py-2.5 backdrop-blur sm:-bottom-5 sm:-mx-5 sm:-mb-5 sm:px-5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="inline-flex items-center gap-1.5 text-xs font-medium text-amber-700"><StatusDot warn />{t.unsaved}</span>
            <div className="flex items-center gap-1.5">
              <Button variant="secondary" size="sm" disabled={saving} onClick={() => { if (saved) setDraft(saved); setErrorText(""); }}>
                <RotateCcw className="h-3.5 w-3.5" />{t.revert}
              </Button>
              <Button variant="primary" size="sm" loading={saving} disabled={invalid} onClick={() => void handleSave()}>{saving ? t.saving : t.save}</Button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
