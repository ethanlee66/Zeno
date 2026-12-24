import { useCallback, useEffect, useMemo, useState } from "react";
import { AlertTriangle, ChevronDown, ChevronRight, RotateCcw } from "lucide-react";
import { ApiError, fetchCodingLoopConfig, saveCodingLoopConfig } from "../api";
import { useDomains } from "../domains";
import { tr, useT } from "../i18n";
import type {
  AutoDomainMode, AutoModeConfig, CodingLoopConfig, CodingLoopConfigResponse, CodingLoopPatch,
  RunnerModelsResponse, TaskModelsConfig, TypeModelValue,
} from "../types";
import { errMsg } from "../utils/common";
import type { ToastFn } from "../utils/useTodoActions";
import { ErrorAlert, incompleteModel, inRange, ModelsSection, TaskRunnerSection } from "./CodingLoopRunnerSection";
import { LabeledField, StatusDot } from "./FormBits";
import { invalidateRunnerModelsCache, loadRunnerModelsCached } from "./RunnerModelPicker";
import { deriveCarryOver, effectiveRunnerModels, EMPTY_MODELS, MODEL_KEYS, modelsPatchRows, type ModelKey, sameModel, sameModels } from "./runnerModelDefaults";
import { SettingsTabBar } from "./settings/SettingsTabBar";
import { Badge, Button, Collapsible, Input, SegmentedControl, Skeleton, Switch, Tooltip } from "./ui";
import { WorktreeInventory } from "./WorktreeInventory";

type Tab = "settings" | "worktree";

type AutoNumKey = "max_running";
const AUTO_NUM_KEYS: AutoNumKey[] = ["max_running"];
interface AutoDraft { domains: Record<string, AutoDomainMode>; nums: Record<AutoNumKey, string>; paused: boolean; }

interface Draft {
  auto: AutoDraft;
  autoDraftReply: boolean;
  models: TaskModelsConfig;
  modelsRunner: string | null;
}

const toAuto = (a: AutoModeConfig): AutoDraft => ({
  domains: Object.fromEntries(Object.entries(a.domains).filter(([, m]) => m === "auto")), paused: a.paused,
  nums: { max_running: String(a.max_running) },
});
const toDraft = (c: CodingLoopConfig): Draft => ({
  auto: toAuto(c.auto_mode),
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
  const a: Partial<AutoModeConfig> = {}, sa = saved.auto, ad = d.auto;
  const modeOf = (x: AutoDraft, id: string): AutoDomainMode => x.domains[id] ?? "manual";
  const changedDomains = Array.from(new Set([...Object.keys(ad.domains), ...Object.keys(sa.domains)])).filter((id) => modeOf(ad, id) !== modeOf(sa, id));
  if (changedDomains.length) a.domains = Object.fromEntries(changedDomains.map((id) => [id, modeOf(ad, id)]));
  for (const k of AUTO_NUM_KEYS) if (ad.nums[k] !== sa.nums[k]) a[k] = Number(ad.nums[k]);
  if (ad.paused !== sa.paused) a.paused = ad.paused;
  if (Object.keys(a).length) p.auto_mode = a;
  if (d.autoDraftReply !== saved.autoDraftReply) p.auto_draft_reply = d.autoDraftReply;
  const rows = d.modelsRunner && rm?.runner_id === d.modelsRunner
    ? modelsPatchRows(rm, Boolean(config.models_by_runner?.[d.modelsRunner]), saved.models, d.models) : null;
  if (d.modelsRunner && rows) p.models_by_runner = { [d.modelsRunner]: rows };
  return p;
}

function AutoModeSection({ draft, meta, errors, onChange }: {
  draft: AutoDraft; meta: CodingLoopConfigResponse; errors: Partial<Record<AutoNumKey, string>>; onChange: (p: Partial<AutoDraft>) => void;
}) {
  const t = useT().settings.coding;
  const domains = useDomains();
  const [queueOpen, setQueueOpen] = useState(false);
  const st = meta.auto_status;
  const anyAuto = Object.values(draft.domains).some((m) => m === "auto");
  const hasQueueActivity = Boolean(st && (st.queued > 0 || st.running > 0));
  const showControls = anyAuto || draft.paused || hasQueueActivity || Object.keys(errors).length > 0;
  return (
    <section className="space-y-3 rounded-xl border border-stone-200/90 bg-white p-4">
      <div>
        <h3 className="text-sm font-semibold text-stone-900">{t.autoTitle}</h3>
        <p className="mt-1 text-xs leading-relaxed text-stone-500">{t.autoHelp}</p>
      </div>
      {anyAuto && (
        <div role="note" className="flex items-start gap-2 rounded-lg border border-amber-200 bg-amber-50 px-3 py-2 text-xs text-amber-800">
          <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />{t.autoWarning}
        </div>
      )}
      <div className="divide-y divide-stone-100 overflow-hidden rounded-lg border border-stone-200/80">
        {domains.list.map((d) => (
          <div key={d.id} className="flex items-center justify-between gap-3 px-3 py-2">
            <Badge color={d.color}>{d.label}</Badge>
            <SegmentedControl<AutoDomainMode> value={draft.domains[d.id] ?? "manual"} onChange={(m) => {
                const next = { ...draft.domains };
                if (m === "auto") next[d.id] = m; else delete next[d.id];
                onChange({ domains: next });
              }}
              options={(["manual", "auto"] as const).map((m) => ({ value: m, label: t.autoModes[m] }))} />
          </div>
        ))}
      </div>
      <Collapsible open={showControls}>
        <div className="space-y-3 border-t border-stone-100 pt-3">
          {(anyAuto || Object.keys(errors).length > 0) && AUTO_NUM_KEYS.map((k) => {
            const lim = meta.limits[`auto_mode.${k}`];
            return (
              <LabeledField key={k} label={t.maxRunning} hint={lim ? t.range(lim.min, lim.max) : undefined} help={t.maxRunningHelp(draft.nums[k])} error={errors[k]}>
                <Input size="sm" type="number" min={lim?.min} max={lim?.max} value={draft.nums[k]} error={Boolean(errors[k])} className="w-28 font-mono"
                  onChange={(e) => onChange({ nums: { ...draft.nums, [k]: e.target.value } })} />
              </LabeledField>
            );
          })}
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="min-w-0">
              <div className="text-sm font-medium text-stone-900">{t.autoPaused}</div>
              <p className="text-xs text-stone-500">{t.autoPausedHelp}</p>
            </div>
            <Switch checked={draft.paused} onCheckedChange={(paused) => onChange({ paused })} aria-label={t.autoPaused} />
          </div>
          {st && (anyAuto || hasQueueActivity) && (
            <div className="border-t border-stone-100 pt-2.5">
              <button type="button" onClick={() => setQueueOpen((o) => !o)} disabled={st.queue.length === 0}
                className="inline-flex items-center gap-1 text-xs font-medium text-indigo-600 transition hover:text-indigo-800 disabled:cursor-default disabled:text-stone-500">
                {st.queue.length > 0 && (queueOpen ? <ChevronDown className="h-3.5 w-3.5" /> : <ChevronRight className="h-3.5 w-3.5" />)}
                <span className="tabular-nums">{t.autoQueue(st.queued, st.running, st.max_running)}</span>
              </button>
              <Collapsible open={queueOpen && st.queue.length > 0}>
                <ol className="mt-2 space-y-1">
                  {st.queue.map((q, i) => (
                    <li key={q.id} className="flex items-center gap-2 text-xs text-stone-600">
                      <span className="w-4 shrink-0 text-right tabular-nums text-stone-400">{i + 1}</span>
                      <Badge color={domains.colorOf(q.domain)}>{domains.shortOf(q.domain)}</Badge>
                      <span className="min-w-0 truncate" title={q.title}>{q.title}</span>
                      {q.spawn && <Badge tone="indigo">{t.autoQueueSpawn}</Badge>}
                      {q.waiting_inputs && (
                        <Tooltip content={t.autoQueueWaitingTip([...q.waiting_inputs.files, ...(q.waiting_inputs.picks ?? [])])}>
                          <span className="shrink-0 rounded-full border border-amber-200 bg-amber-50 px-1.5 py-0.5 text-2xs font-medium text-amber-700">{t.autoQueueWaiting}</span>
                        </Tooltip>
                      )}
                    </li>
                  ))}
                </ol>
              </Collapsible>
            </div>
          )}
        </div>
      </Collapsible>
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

/** Settings → 任务会话: runner & models, full-auto, automatic reply drafts, and workspaces tab. */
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

  const autoErrors = useMemo(() => {
    const out: Partial<Record<AutoNumKey, string>> = {};
    if (!draft || !meta) return out;
    for (const k of AUTO_NUM_KEYS) {
      const lim = meta.limits[`auto_mode.${k}`];
      if (lim && !inRange(draft.auto.nums[k], lim.min, lim.max)) out[k] = t.outOfRange(lim.min, lim.max);
    }
    return out;
  }, [draft, meta, t]);
  const modelsInvalid = Boolean(draft && MODEL_KEYS.some((k) => incompleteModel(draft.models[k])));
  const invalid = modelsInvalid || Object.keys(autoErrors).length > 0;

  const patch = (p: Partial<Draft>) => setDraft((d) => (d ? { ...d, ...p } : d));
  const patchAuto = (p: Partial<AutoDraft>) => setDraft((d) => (d ? { ...d, auto: { ...d.auto, ...p } } : d));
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
      <AutoModeSection draft={draft.auto} meta={meta} errors={autoErrors} onChange={patchAuto} />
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
