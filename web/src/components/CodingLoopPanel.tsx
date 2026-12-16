import { useCallback, useEffect, useMemo, useState } from "react";
import { AlertTriangle, ChevronDown, ChevronRight, RotateCcw } from "lucide-react";
import { ApiError, fetchCodingLoopConfig, saveCodingLoopConfig } from "../api";
import { DOM_CLS, domStyle, useDomains } from "../domains";
import { tr, useT } from "../i18n";
import type {
  AutoDomainMode, AutoDraftConfig, AutoModeConfig, CodingLoopConfig, CodingLoopConfigResponse, CodingLoopGeneralConfig, CodingLoopPatch,
  RunnerModelsResponse, TaskModelsConfig, TypeModelValue,
} from "../types";
import { errMsg } from "../utils/common";
import type { ToastFn } from "../utils/useTodoActions";
import { ErrorAlert, incompleteModel, inRange, ModelsSection, TaskRunnerSection } from "./CodingLoopRunnerSection";
import { FieldError, LabeledField, StatusDot } from "./FormBits";
import { invalidateRunnerModelsCache, loadRunnerModelsCached } from "./RunnerModelPicker";
import { deriveCarryOver, effectiveRunnerModels, EMPTY_MODELS, MODEL_KEYS, modelsPatchRows, type ModelKey, sameModel, sameModels } from "./runnerModelDefaults";
import { Badge, Button, Checkbox, Collapsible, Input, SegmentedControl, Skeleton, Switch, Tooltip } from "./ui";
import { WorktreeInventory } from "./WorktreeInventory";

type Tab = "settings" | "worktree";
type Mode = "all" | "selected";
type NumKey = "max_fix_rounds" | "budget_minutes";
const NUM_KEYS: NumKey[] = ["max_fix_rounds", "budget_minutes"];

type AutoNumKey = "max_running";
const AUTO_NUM_KEYS: AutoNumKey[] = ["max_running"];
interface AutoDraft { domains: Record<string, AutoDomainMode>; nums: Record<AutoNumKey, string>; paused: boolean; }

type DraftNumKey = "expire_days";
const DRAFT_NUM_KEYS: DraftNumKey[] = ["expire_days"];

/** Domain scope as edited: everything minus `exclude`, or only `domains`. */
interface Scope { mode: Mode; domains: string[]; exclude: string[]; }
/** Non-code task review (`coding_loop.general`). */
interface GeneralDraft { enabled: boolean; scope: Scope; auto_rework: boolean; }
/** Triage auto-drafting (`auto_session_proposals`): one switch for code and non-code cards. */
interface TriageDraft { enabled: boolean; scope: Scope; nums: Record<DraftNumKey, string>; notify: boolean; }

/** Form state: numbers stay strings while typing so out-of-range input can be flagged instead of clamped. */
interface Draft {
  enabled: boolean; domainsMode: Mode; domains: string[]; exclude: string[]; reposMode: Mode; repos: string[];
  nums: Record<NumKey, string>; notify_on_harvest: boolean; auto_draft_reply: boolean; general: GeneralDraft;
  auto: AutoDraft; triage: TriageDraft;
  models: TaskModelsConfig; modelsRunner: string | null;
}

const toScope = (domains: string[], exclude: string[]): Scope => {
  const all = domains.length === 0 || domains.includes("*");
  return { mode: all ? "all" : "selected", domains: all ? [] : [...domains], exclude: [...exclude] };
};
const toGeneral = (g: CodingLoopGeneralConfig): GeneralDraft => ({
  enabled: g.enabled, scope: toScope(g.domains, g.exclude_domains), auto_rework: g.auto_rework,
});
const toAuto = (a: AutoModeConfig): AutoDraft => ({
  domains: Object.fromEntries(Object.entries(a.domains).filter(([, m]) => m === "auto")), paused: a.paused,
  nums: { max_running: String(a.max_running) },
});
const toTriage = (a: AutoDraftConfig): TriageDraft => ({
  enabled: a.enabled, scope: toScope(a.domains, a.exclude_domains), notify: a.notify,
  nums: { expire_days: String(a.expire_days) },
});
const toDraft = (c: CodingLoopConfig): Draft => {
  const scope = toScope(c.domains, c.exclude_domains);
  return {
    enabled: c.enabled, domainsMode: scope.mode, domains: scope.domains, exclude: scope.exclude,
    reposMode: c.repos === null ? "all" : "selected", repos: [...(c.repos ?? [])],
    nums: { max_fix_rounds: String(c.max_fix_rounds), budget_minutes: String(c.budget_minutes) },
    notify_on_harvest: c.notify_on_harvest, auto_draft_reply: c.auto_draft_reply, general: toGeneral(c.general),
    auto: toAuto(c.auto_mode), triage: toTriage(c.auto_draft), models: { ...EMPTY_MODELS }, modelsRunner: null,
  };
};

function rebaseModels(saved: Draft, draft: Draft, config: CodingLoopConfig, rm: RunnerModelsResponse): { saved: Draft; draft: Draft } {
  const runner = rm.runner_id ?? null;
  const next = effectiveRunnerModels(config, rm).models;
  const models = { ...next };
  const sameRunner = draft.modelsRunner === null || draft.modelsRunner === runner;
  if (sameRunner) for (const k of MODEL_KEYS) if (!sameModel(draft.models[k], saved.models[k])) (models as Record<ModelKey, TypeModelValue>)[k] = draft.models[k];
  return { saved: { ...saved, models: next, modelsRunner: runner }, draft: { ...draft, models, modelsRunner: runner } };
}

const sameSet = (a: string[], b: string[]) => a.length === b.length && a.every((x) => b.includes(x));
const toggle = (list: string[], id: string, on: boolean) => (on ? Array.from(new Set([...list, id])) : list.filter((x) => x !== id));

function buildPatch(saved: Draft, d: Draft, config: CodingLoopConfig, rm: RunnerModelsResponse | null): CodingLoopPatch {
  const p: CodingLoopPatch = {};
  if (d.enabled !== saved.enabled) p.enabled = d.enabled;
  if (d.domainsMode !== saved.domainsMode || !sameSet(d.domains, saved.domains)) p.domains = d.domainsMode === "all" ? ["*"] : d.domains;
  if (!sameSet(d.exclude, saved.exclude)) p.exclude_domains = d.exclude;
  if (d.reposMode !== saved.reposMode || !sameSet(d.repos, saved.repos)) p.repos = d.reposMode === "all" ? null : d.repos;
  for (const k of NUM_KEYS) if (d.nums[k] !== saved.nums[k]) p[k] = Number(d.nums[k]);
  if (d.notify_on_harvest !== saved.notify_on_harvest) p.notify_on_harvest = d.notify_on_harvest;
  if (d.auto_draft_reply !== saved.auto_draft_reply) p.auto_draft_reply = d.auto_draft_reply;
  const g: Partial<CodingLoopGeneralConfig> = {}, gs = saved.general, gd = d.general;
  if (gd.enabled !== gs.enabled) g.enabled = gd.enabled;
  if (gd.scope.mode !== gs.scope.mode || !sameSet(gd.scope.domains, gs.scope.domains)) g.domains = gd.scope.mode === "all" ? ["*"] : gd.scope.domains;
  if (!sameSet(gd.scope.exclude, gs.scope.exclude)) g.exclude_domains = gd.scope.exclude;
  if (gd.auto_rework !== gs.auto_rework) g.auto_rework = gd.auto_rework;
  if (Object.keys(g).length) p.general = g;
  const a: Partial<AutoModeConfig> = {}, sa = saved.auto, ad = d.auto;
  const modeOf = (x: AutoDraft, id: string): AutoDomainMode => x.domains[id] ?? "manual";
  const changedDomains = Array.from(new Set([...Object.keys(ad.domains), ...Object.keys(sa.domains)])).filter((id) => modeOf(ad, id) !== modeOf(sa, id));
  if (changedDomains.length) a.domains = Object.fromEntries(changedDomains.map((id) => [id, modeOf(ad, id)]));
  for (const k of AUTO_NUM_KEYS) if (ad.nums[k] !== sa.nums[k]) a[k] = Number(ad.nums[k]);
  if (ad.paused !== sa.paused) a.paused = ad.paused;
  if (Object.keys(a).length) p.auto_mode = a;
  const rows = d.modelsRunner && rm?.runner_id === d.modelsRunner
    ? modelsPatchRows(rm, Boolean(config.models_by_runner?.[d.modelsRunner]), saved.models, d.models) : null;
  if (d.modelsRunner && rows) p.models_by_runner = { [d.modelsRunner]: rows };
  const t: Partial<AutoDraftConfig> = {}, st = saved.triage, td = d.triage;
  if (td.enabled !== st.enabled) t.enabled = td.enabled;
  if (td.scope.mode !== st.scope.mode || !sameSet(td.scope.domains, st.scope.domains)) t.domains = td.scope.mode === "all" ? ["*"] : td.scope.domains;
  if (!sameSet(td.scope.exclude, st.scope.exclude)) t.exclude_domains = td.scope.exclude;
  for (const k of DRAFT_NUM_KEYS) if (td.nums[k] !== st.nums[k]) t[k] = Number(td.nums[k]);
  if (td.notify !== st.notify) t.notify = td.notify;
  if (Object.keys(t).length) p.auto_draft = t;
  return p;
}

function scopeSummary(scope: Scope, t: ReturnType<typeof useT>["settings"]["coding"]): string {
  if (scope.mode === "selected") return t.scopeSelectedSummary(scope.domains.length);
  return scope.exclude.length > 0 ? t.scopeExcludeSummary(scope.exclude.length) : t.scopeAllSummary;
}

/** Domain checkboxes: in "all" mode they pick exclusions, in "selected" mode the included domains. */
function DomainScopePicker({ scope, onChange, invalid }: {
  scope: Scope; onChange: (next: Scope) => void; invalid: boolean;
}) {
  const t = useT().settings.coding;
  const domains = useDomains();
  const excl = scope.mode === "all";
  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="text-xs font-medium text-stone-500">{excl ? t.exclude : t.scopeTitle}</span>
        <SegmentedControl<Mode> value={scope.mode} onChange={(mode) => onChange({ ...scope, mode })}
          options={[{ value: "all", label: t.domainsAll }, { value: "selected", label: t.domainsSelected }]} />
      </div>
      <div className="flex flex-wrap gap-2">
        {domains.list.map((d) => {
          const checked = excl ? scope.exclude.includes(d.id) : scope.domains.includes(d.id);
          return (
            <label key={d.id} style={domStyle(d.color)} className="flex cursor-pointer items-center gap-2 rounded-lg border border-stone-200/80 px-2.5 py-1.5 transition-colors hover:bg-stone-50">
              <Checkbox checked={checked} onCheckedChange={(on) => onChange(excl ? { ...scope, exclude: toggle(scope.exclude, d.id, on) } : { ...scope, domains: toggle(scope.domains, d.id, on) })} />
              <span className={`h-1.5 w-1.5 rounded-full ${DOM_CLS.dot}`} />
              <span className="text-xs font-medium text-stone-700">{d.label}</span>
            </label>
          );
        })}
      </div>
      <FieldError message={invalid ? t.domainsNone : null} />
    </div>
  );
}

/** Settings → 任务会话 → 分拣自动起草: collapses domain scope behind a 1-line summary until adjusted. */
function TriageDraftSection({ draft, invalidScope, onChange }: {
  draft: TriageDraft; invalidScope: boolean; onChange: (p: Partial<TriageDraft>) => void;
}) {
  const t = useT().settings.coding;
  const [scopeOpen, setScopeOpen] = useState(false);
  const expanded = scopeOpen || invalidScope;
  return (
    <section className="space-y-3 rounded-xl border border-stone-200/90 bg-white p-4">
      <div>
        <div className="flex flex-wrap items-center justify-between gap-3">
          <h3 className="text-sm font-semibold text-stone-900">{t.draftTitle}</h3>
          <Switch checked={draft.enabled} onCheckedChange={(enabled) => onChange({ enabled })} aria-label={t.draftTitle} />
        </div>
        <p className="mt-1 text-xs leading-relaxed text-stone-500">{t.draftHelp}</p>
      </div>
      <Collapsible open={draft.enabled}>
        <div className="space-y-2.5 border-t border-stone-100 pt-3">
          <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
            <span className="text-stone-500">{t.scopeTitle} · <span className="font-medium text-stone-700">{scopeSummary(draft.scope, t)}</span></span>
            <Button variant="ghost" size="xs" onClick={() => setScopeOpen((v) => !v)} className="text-stone-500 hover:text-stone-800">
              {expanded ? t.collapse : t.adjust}
            </Button>
          </div>
          <Collapsible open={expanded}>
            <div className="pt-1">
              <DomainScopePicker scope={draft.scope} invalid={invalidScope} onChange={(scope) => onChange({ scope })} />
            </div>
          </Collapsible>
        </div>
      </Collapsible>
    </section>
  );
}

/** Settings → 任务会话 → 按域全自动执行: hides concurrency / pause / queue until at least one domain or item is active. */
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

/** Settings → 任务会话 → 自动验收: merges code & non-code verification into one card with on-demand scope controls. */
function VerificationSection({ draft, meta, domainsInvalid, generalDomainsInvalid, onPatch, onPatchGeneral }: {
  draft: Draft; meta: CodingLoopConfigResponse; domainsInvalid: boolean; generalDomainsInvalid: boolean;
  onPatch: (p: Partial<Draft>) => void; onPatchGeneral: (p: Partial<GeneralDraft>) => void;
}) {
  const t = useT().settings.coding;
  const domains = useDomains();
  const [codeScopeOpen, setCodeScopeOpen] = useState(false);
  const [genScopeOpen, setGenScopeOpen] = useState(false);

  const codeScope: Scope = { mode: draft.domainsMode, domains: draft.domains, exclude: draft.exclude };
  const scopeDomains = draft.domainsMode === "all" ? domains.list.map((d) => d.id).filter((id) => !draft.exclude.includes(id)) : draft.domains;
  const repoRows = meta.repos.filter((r) => draft.repos.includes(r.path) || r.domains.some((d) => scopeDomains.includes(d)));
  const reposSummary = draft.reposMode === "all" ? t.reposAllSummary : t.reposSelectedSummary(draft.repos.length);
  const codeNeedsAttention = domainsInvalid || (draft.reposMode === "selected" && draft.repos.length === 0);
  const codeExpanded = codeScopeOpen || codeNeedsAttention;
  const genExpanded = genScopeOpen || generalDomainsInvalid;
  const gen = draft.general;

  return (
    <section className="space-y-3 rounded-xl border border-stone-200/90 bg-white p-4">
      <h3 className="text-sm font-semibold text-stone-900">{t.verifyTitle}</h3>

      <div className="space-y-2.5 border-t border-stone-100 pt-3">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="min-w-0">
            <div className="text-sm font-medium text-stone-900">{t.enable}</div>
            <p className="text-xs leading-relaxed text-stone-500">{t.enableHelp}</p>
          </div>
          <Switch checked={draft.enabled} onCheckedChange={(enabled) => onPatch({ enabled })} aria-label={t.enable} />
        </div>
        <Collapsible open={draft.enabled}>
          <div className="space-y-3 pt-1">
            <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
              <span className="text-stone-500">
                {t.scopeTitle} · <span className="font-medium text-stone-700">{scopeSummary(codeScope, t)} · {reposSummary}</span>
              </span>
              <Button variant="ghost" size="xs" onClick={() => setCodeScopeOpen((v) => !v)} className="text-stone-500 hover:text-stone-800">
                {codeExpanded ? t.collapse : t.adjust}
              </Button>
            </div>
            <Collapsible open={codeExpanded}>
              <div className="space-y-3 rounded-lg border border-stone-200/80 bg-stone-50/50 p-3">
                <DomainScopePicker scope={codeScope} invalid={domainsInvalid}
                  onChange={(s) => onPatch({ domainsMode: s.mode, domains: s.domains, exclude: s.exclude })} />
                <div className="space-y-2 border-t border-stone-200/70 pt-3">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <span className="text-xs font-medium text-stone-500">{t.reposTitle}</span>
                    <SegmentedControl<Mode> value={draft.reposMode} onChange={(reposMode) => onPatch({ reposMode })}
                      options={[{ value: "all", label: t.reposAll }, { value: "selected", label: t.reposSelected }]} />
                  </div>
                  {draft.reposMode === "selected" && (
                    <div className="space-y-2">
                      <p className="text-xs text-stone-500">{t.reposHelp}</p>
                      {draft.repos.length === 0 && (
                        <div role="alert" className="flex items-start gap-2 rounded-lg border border-amber-200 bg-amber-50 px-3 py-2 text-xs text-amber-800">
                          <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />{t.reposNone}
                        </div>
                      )}
                      {repoRows.length === 0 ? <p className="text-xs text-stone-400">{t.reposEmpty}</p> : (
                        <div className="divide-y divide-stone-100 overflow-hidden rounded-lg border border-stone-200/80 bg-white">
                          {repoRows.map((r) => (
                            <label key={r.path} className="flex cursor-pointer items-center gap-2.5 px-3 py-2 transition-colors hover:bg-stone-50/70">
                              <Checkbox checked={draft.repos.includes(r.path)} onCheckedChange={(on) => onPatch({ repos: toggle(draft.repos, r.path, on) })} />
                              <span className="min-w-0 flex-1">
                                <span className="block truncate text-sm font-medium text-stone-900">{r.name}</span>
                                <span className="block truncate font-mono text-xs text-stone-400" title={r.path}>{r.path}</span>
                              </span>
                              {r.auto_rework && <Tooltip content={t.autoReworkTip}><span className="inline-flex"><Badge tone="indigo">{t.autoRework}</Badge></span></Tooltip>}
                              {r.domains.length === 0 && <Badge>{t.unregistered}</Badge>}
                              {r.domains.map((d) => <Badge key={d} color={domains.colorOf(d)}>{domains.shortOf(d)}</Badge>)}
                            </label>
                          ))}
                        </div>
                      )}
                    </div>
                  )}
                </div>
              </div>
            </Collapsible>
          </div>
        </Collapsible>
      </div>

      <div className="space-y-2.5 border-t border-stone-100 pt-3">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="min-w-0">
            <div className="text-sm font-medium text-stone-900">{t.generalEnable}</div>
            <p className="text-xs leading-relaxed text-stone-500">{t.generalEnableHelp}</p>
          </div>
          <Switch checked={gen.enabled} onCheckedChange={(enabled) => onPatchGeneral({ enabled })} aria-label={t.generalEnable} />
        </div>
        <Collapsible open={gen.enabled}>
          <div className="space-y-2.5 pt-1">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="min-w-0">
                <div className="text-xs font-medium text-stone-700">{t.autoRework}</div>
                <p className="text-xs text-stone-400">{t.generalAutoReworkHelp}</p>
              </div>
              <Switch checked={gen.auto_rework} onCheckedChange={(auto_rework) => onPatchGeneral({ auto_rework })} aria-label={t.autoRework} />
            </div>
            <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
              <span className="text-stone-500">{t.scopeTitle} · <span className="font-medium text-stone-700">{scopeSummary(gen.scope, t)}</span></span>
              <Button variant="ghost" size="xs" onClick={() => setGenScopeOpen((v) => !v)} className="text-stone-500 hover:text-stone-800">
                {genExpanded ? t.collapse : t.adjust}
              </Button>
            </div>
            <Collapsible open={genExpanded}>
              <div className="rounded-lg border border-stone-200/80 bg-stone-50/50 p-3">
                <DomainScopePicker scope={gen.scope} invalid={generalDomainsInvalid} onChange={(scope) => onPatchGeneral({ scope })} />
              </div>
            </Collapsible>
          </div>
        </Collapsible>
      </div>
    </section>
  );
}

/** Settings → 任务会话: runner & models, auto-draft & full-auto, unified verification, advanced options, and workspaces tab. */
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
  const [advancedOpen, setAdvancedOpen] = useState(false);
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

  const numErrors = useMemo(() => {
    const out: Partial<Record<NumKey, string>> = {};
    if (!draft || !meta) return out;
    for (const k of NUM_KEYS) {
      const { min, max } = meta.limits[k];
      if (!inRange(draft.nums[k], min, max)) out[k] = t.outOfRange(min, max);
    }
    return out;
  }, [draft, meta, t]);
  const autoErrors = useMemo(() => {
    const out: Partial<Record<AutoNumKey, string>> = {};
    if (!draft || !meta) return out;
    for (const k of AUTO_NUM_KEYS) {
      const lim = meta.limits[`auto_mode.${k}`];
      if (lim && !inRange(draft.auto.nums[k], lim.min, lim.max)) out[k] = t.outOfRange(lim.min, lim.max);
    }
    return out;
  }, [draft, meta, t]);
  const draftErrors = useMemo(() => {
    const out: Partial<Record<DraftNumKey, string>> = {};
    if (!draft || !meta) return out;
    for (const k of DRAFT_NUM_KEYS) {
      const lim = meta.limits[`auto_draft.${k}`];
      if (lim && !inRange(draft.triage.nums[k], lim.min, lim.max)) out[k] = t.outOfRange(lim.min, lim.max);
    }
    return out;
  }, [draft, meta, t]);

  const triageDomainsInvalid = Boolean(draft && draft.triage.scope.mode === "selected" && draft.triage.scope.domains.length === 0);
  const domainsInvalid = Boolean(draft && draft.domainsMode === "selected" && draft.domains.length === 0);
  const generalDomainsInvalid = Boolean(draft && draft.general.scope.mode === "selected" && draft.general.scope.domains.length === 0);
  const modelsInvalid = Boolean(draft && MODEL_KEYS.some((k) => incompleteModel(draft.models[k])));
  const advInvalid = Object.keys(numErrors).length > 0 || Object.keys(draftErrors).length > 0;
  const invalid = modelsInvalid || domainsInvalid || generalDomainsInvalid || triageDomainsInvalid || advInvalid || Object.keys(autoErrors).length > 0;

  const patch = (p: Partial<Draft>) => setDraft((d) => (d ? { ...d, ...p } : d));
  const patchGeneral = (p: Partial<GeneralDraft>) => setDraft((d) => (d ? { ...d, general: { ...d.general, ...p } } : d));
  const patchAuto = (p: Partial<AutoDraft>) => setDraft((d) => (d ? { ...d, auto: { ...d.auto, ...p } } : d));
  const patchTriage = (p: Partial<TriageDraft>) => setDraft((d) => (d ? { ...d, triage: { ...d.triage, ...p } } : d));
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
        onToast(t.conflict);
        await load();
      } else {
        setErrorText(errMsg(err, t.saveFailed));
      }
    } finally {
      setSaving(false);
    }
  }

  const header = (
    <SegmentedControl size="md" value={tab} onChange={setTab} options={[
      { value: "settings", label: <span className="inline-flex items-center gap-1.5">{t.tabs.settings}{(dirty || runnerDirty) && <span className="h-1.5 w-1.5 rounded-full bg-amber-500" aria-label={t.unsaved} />}</span> },
      { value: "worktree", label: t.tabs.worktree },
    ]} />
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

  const advExpanded = advancedOpen || advInvalid;
  const expireLim = meta.limits["auto_draft.expire_days"];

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
      <TriageDraftSection draft={draft.triage} invalidScope={triageDomainsInvalid} onChange={patchTriage} />
      <AutoModeSection draft={draft.auto} meta={meta} errors={autoErrors} onChange={patchAuto} />
      <VerificationSection
        draft={draft} meta={meta} domainsInvalid={domainsInvalid} generalDomainsInvalid={generalDomainsInvalid}
        onPatch={patch} onPatchGeneral={patchGeneral}
      />

      <div className="overflow-hidden rounded-xl border border-stone-200/90 bg-white">
        <button type="button" onClick={() => setAdvancedOpen((o) => !o)} aria-expanded={advExpanded}
          className="flex w-full cursor-pointer items-center gap-1.5 px-4 py-2.5 text-left text-xs font-medium text-stone-600 transition hover:text-stone-900">
          {advExpanded ? <ChevronDown className="h-3.5 w-3.5 text-stone-400" /> : <ChevronRight className="h-3.5 w-3.5 text-stone-400" />}
          <span>{t.advanced}</span>
          {!advExpanded && (
            <span className="truncate font-normal tabular-nums text-stone-400">
              {t.advancedSummary(Number(draft.nums.max_fix_rounds), Number(draft.nums.budget_minutes), Number(draft.triage.nums.expire_days))}
            </span>
          )}
        </button>
        <Collapsible open={advExpanded}>
          <div className="space-y-3 border-t border-stone-100 p-4">
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
              {NUM_KEYS.map((k) => {
                const { min, max } = meta.limits[k];
                const label = { max_fix_rounds: t.maxFixRounds, budget_minutes: t.budgetMinutes }[k];
                return (
                  <LabeledField key={k} label={label} hint={t.range(min, max)} error={numErrors[k]}>
                    <Input size="sm" type="number" min={min} max={max} value={draft.nums[k]} error={Boolean(numErrors[k])} className="font-mono"
                      onChange={(e) => patch({ nums: { ...draft.nums, [k]: e.target.value } })} />
                  </LabeledField>
                );
              })}
              <LabeledField label={t.draftExpireDays} hint={expireLim ? t.draftExpireHint(expireLim.min, expireLim.max) : undefined} error={draftErrors.expire_days}>
                <Input size="sm" type="number" min={expireLim?.min} max={expireLim?.max} value={draft.triage.nums.expire_days} error={Boolean(draftErrors.expire_days)} className="font-mono"
                  onChange={(e) => patchTriage({ nums: { ...draft.triage.nums, expire_days: e.target.value } })} />
              </LabeledField>
            </div>
            <div className="flex flex-wrap gap-x-6 gap-y-2 border-t border-stone-100 pt-3">
              <Switch checked={draft.triage.notify} onCheckedChange={(notify) => patchTriage({ notify })} label={t.draftNotify} />
              <Switch checked={draft.notify_on_harvest} onCheckedChange={(notify_on_harvest) => patch({ notify_on_harvest })} label={t.notifyOnHarvest} />
              <Switch checked={draft.auto_draft_reply} onCheckedChange={(auto_draft_reply) => patch({ auto_draft_reply })} label={t.autoDraftReply} />
            </div>
          </div>
        </Collapsible>
      </div>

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
