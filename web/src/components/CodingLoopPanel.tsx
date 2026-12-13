import { useCallback, useEffect, useMemo, useState } from "react";
import { AlertTriangle, Check, ChevronDown, ChevronRight, Plus, RefreshCw, RotateCcw, Terminal, Trash2 } from "lucide-react";
import { ApiError, fetchCodingLoopConfig, fetchRunners, saveCodingLoopConfig, saveRunners } from "../api";
import { DOM_CLS, domStyle, useDomains } from "../domains";
import { tr, useT } from "../i18n";
import type {
  AutoDomainMode, AutoDraftConfig, AutoModeConfig, CodingLoopConfig, CodingLoopConfigResponse, CodingLoopGeneralConfig, CodingLoopPatch,
  ExternalRunnerConfig, RunnerModelsResponse, RunnersConfigResponse, TaskModelSel, TaskModelsConfig, TypeModelValue,
} from "../types";
import { errMsg } from "../utils/common";
import type { ToastFn } from "../utils/useTodoActions";
import { FieldError, LabeledField, StatusDot } from "./FormBits";
import { EMPTY_RUNNER_SELECTION, invalidateRunnerModelsCache, loadRunnerModelsCached, RunnerModelPicker, runnerModelLabel, toRunnerSelection, type RunnerModelSelection } from "./RunnerModelPicker";
import { Badge, Button, Checkbox, Collapsible, Input, SegmentedControl, Skeleton, Switch, Tooltip } from "./ui";
import { WorktreeInventory } from "./WorktreeInventory";

type Tab = "settings" | "worktree";
type Mode = "all" | "selected";
type NumKey = "max_fix_rounds" | "budget_minutes" | "max_llm_calls";
const NUM_KEYS: NumKey[] = ["max_fix_rounds", "budget_minutes", "max_llm_calls"];
/** `general.*` size caps (MB); `limits` keys are `general.<key>`. */
type MbKey = "max_input_mb" | "max_delivery_mb";
const MB_KEYS: MbKey[] = ["max_input_mb", "max_delivery_mb"];

/** `auto_mode.*` counters; `limits` keys are `auto_mode.<key>`. Only the concurrency cap: no daily quota (§15.1). */
type AutoNumKey = "max_running";
const AUTO_NUM_KEYS: AutoNumKey[] = ["max_running"];
/** Full-auto mode (`coding_loop.auto_mode`): per-domain mode, counters as strings while typing, global pause. */
interface AutoDraft { domains: Record<string, AutoDomainMode>; nums: Record<AutoNumKey, string>; paused: boolean; }

/** Triage auto-drafting (`auto_session_proposals`) counters; `limits` keys are `auto_draft.<key>`. No daily caps: the
 *  backend only has a fixed runaway guard (20 auto-drafted cards per domain per day). */
type DraftNumKey = "expire_days";
const DRAFT_NUM_KEYS: DraftNumKey[] = ["expire_days"];

/** `coding_loop.models` rows (design task-sessions.md §16): the global default, then one per task type. */
type ModelKey = keyof TaskModelsConfig;
const MODEL_KEYS: ModelKey[] = ["default", "code", "general"];

/** Same key order as the saved value, so re-picking the saved model is not a change. */
const normSel = (v: TaskModelSel): TaskModelSel => ({ provider: v.provider, model: v.model, options: { ...(v.options ?? {}) } });
const normModel = (v: TypeModelValue): TypeModelValue => (v === null || v === "runner_default" ? v : normSel(v));
const toModels = (m: TaskModelsConfig | undefined): TaskModelsConfig => ({
  default: m?.default ? normSel(m.default) : null, code: normModel(m?.code ?? null), general: normModel(m?.general ?? null),
});
const selOf = (v: TypeModelValue): RunnerModelSelection =>
  (v === null || v === "runner_default" ? EMPTY_RUNNER_SELECTION : toRunnerSelection(v.provider, v.model, v.options));
/** Picker value → saved value: an empty pick is the runner's default (`null` on the global row, `"runner_default"` on a type row). */
const valueOf = (key: ModelKey, s: RunnerModelSelection): TypeModelValue => {
  if (!s.provider && !s.model) return key === "default" ? null : "runner_default";
  return { provider: s.provider, model: s.model, options: s.optionId && s.optionValue ? { [s.optionId]: s.optionValue } : {} };
};
/** A provider picked without a model (custom id still empty) cannot be saved. */
const incompleteModel = (v: TypeModelValue) => v !== null && v !== "runner_default" && (!v.provider.trim() || !v.model.trim());

/** Domain scope as edited: everything minus `exclude`, or only `domains`. */
interface Scope { mode: Mode; domains: string[]; exclude: string[]; }
/** Non-code task review (`coding_loop.general`). */
interface GeneralDraft { enabled: boolean; scope: Scope; auto_rework: boolean; mb: Record<MbKey, string>; }

/** Triage auto-drafting (`auto_session_proposals`): one switch for code and non-code cards. */
interface TriageDraft { enabled: boolean; scope: Scope; nums: Record<DraftNumKey, string>; notify: boolean; }

/** Form state: numbers stay strings while typing so out-of-range input can be flagged instead of clamped. */
interface Draft {
  enabled: boolean; domainsMode: Mode; domains: string[]; exclude: string[]; reposMode: Mode; repos: string[];
  effort: string; nums: Record<NumKey, string>; notify_on_harvest: boolean; auto_draft_reply: boolean; general: GeneralDraft;
  auto: AutoDraft; models: TaskModelsConfig; triage: TriageDraft;
}

const toScope = (domains: string[], exclude: string[]): Scope => {
  const all = domains.length === 0 || domains.includes("*");
  return { mode: all ? "all" : "selected", domains: all ? [] : [...domains], exclude: [...exclude] };
};
const toGeneral = (g: CodingLoopGeneralConfig): GeneralDraft => ({
  enabled: g.enabled, scope: toScope(g.domains, g.exclude_domains), auto_rework: g.auto_rework,
  mb: { max_input_mb: String(g.max_input_mb), max_delivery_mb: String(g.max_delivery_mb) },
});

const toAuto = (a: AutoModeConfig): AutoDraft => ({
  // Only `auto` entries are kept (absent ⇒ manual), so switching back and forth leaves no phantom change.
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
    reposMode: c.repos === null ? "all" : "selected", repos: [...(c.repos ?? [])], effort: c.reviewer.effort,
    nums: { max_fix_rounds: String(c.max_fix_rounds), budget_minutes: String(c.budget_minutes), max_llm_calls: String(c.max_llm_calls) },
    notify_on_harvest: c.notify_on_harvest, auto_draft_reply: c.auto_draft_reply, general: toGeneral(c.general),
    auto: toAuto(c.auto_mode), models: toModels(c.models), triage: toTriage(c.auto_draft),
  };
};

const sameSet = (a: string[], b: string[]) => a.length === b.length && a.every((x) => b.includes(x));

/** Only the keys that differ from the saved config; the backend merges them into `coding_loop`. */
function buildPatch(saved: Draft, d: Draft): CodingLoopPatch {
  const p: CodingLoopPatch = {};
  if (d.enabled !== saved.enabled) p.enabled = d.enabled;
  if (d.domainsMode !== saved.domainsMode || !sameSet(d.domains, saved.domains)) p.domains = d.domainsMode === "all" ? ["*"] : d.domains;
  if (!sameSet(d.exclude, saved.exclude)) p.exclude_domains = d.exclude;
  if (d.reposMode !== saved.reposMode || !sameSet(d.repos, saved.repos)) p.repos = d.reposMode === "all" ? null : d.repos;
  if (d.effort !== saved.effort) p.reviewer = { effort: d.effort };
  for (const k of NUM_KEYS) if (d.nums[k] !== saved.nums[k]) p[k] = Number(d.nums[k]);
  if (d.notify_on_harvest !== saved.notify_on_harvest) p.notify_on_harvest = d.notify_on_harvest;
  if (d.auto_draft_reply !== saved.auto_draft_reply) p.auto_draft_reply = d.auto_draft_reply;
  const g: Partial<CodingLoopGeneralConfig> = {}, gs = saved.general, gd = d.general;
  if (gd.enabled !== gs.enabled) g.enabled = gd.enabled;
  if (gd.scope.mode !== gs.scope.mode || !sameSet(gd.scope.domains, gs.scope.domains)) g.domains = gd.scope.mode === "all" ? ["*"] : gd.scope.domains;
  if (!sameSet(gd.scope.exclude, gs.scope.exclude)) g.exclude_domains = gd.scope.exclude;
  if (gd.auto_rework !== gs.auto_rework) g.auto_rework = gd.auto_rework;
  for (const k of MB_KEYS) if (gd.mb[k] !== gs.mb[k]) g[k] = Number(gd.mb[k]);
  if (Object.keys(g).length) p.general = g;
  const a: Partial<AutoModeConfig> = {}, sa = saved.auto, ad = d.auto;
  const modeOf = (x: AutoDraft, id: string): AutoDomainMode => x.domains[id] ?? "manual";
  const changedDomains = Array.from(new Set([...Object.keys(ad.domains), ...Object.keys(sa.domains)])).filter((id) => modeOf(ad, id) !== modeOf(sa, id));
  if (changedDomains.length) a.domains = Object.fromEntries(changedDomains.map((id) => [id, modeOf(ad, id)]));
  for (const k of AUTO_NUM_KEYS) if (ad.nums[k] !== sa.nums[k]) a[k] = Number(ad.nums[k]);
  if (ad.paused !== sa.paused) a.paused = ad.paused;
  if (Object.keys(a).length) p.auto_mode = a;
  const m: Partial<TaskModelsConfig> = {};
  for (const k of MODEL_KEYS) if (JSON.stringify(d.models[k]) !== JSON.stringify(saved.models[k])) (m as Record<ModelKey, TypeModelValue>)[k] = d.models[k];
  if (Object.keys(m).length) p.models = m;
  const t: Partial<AutoDraftConfig> = {}, st = saved.triage, td = d.triage;
  if (td.enabled !== st.enabled) t.enabled = td.enabled;
  if (td.scope.mode !== st.scope.mode || !sameSet(td.scope.domains, st.scope.domains)) t.domains = td.scope.mode === "all" ? ["*"] : td.scope.domains;
  if (!sameSet(td.scope.exclude, st.scope.exclude)) t.exclude_domains = td.scope.exclude;
  for (const k of DRAFT_NUM_KEYS) if (td.nums[k] !== st.nums[k]) t[k] = Number(td.nums[k]);
  if (td.notify !== st.notify) t.notify = td.notify;
  if (Object.keys(t).length) p.auto_draft = t;
  return p;
}

/** Whole number within `[min, max]`? (inputs stay strings while typing) */
const inRange = (raw: string, min: number, max: number) => {
  const t = raw.trim(), n = Number(t);
  return /^\d+$/.test(t) && n >= min && n <= max;
};

const ErrorAlert = ({ text }: { text: string }) => (
  <div role="alert" className="rounded-lg border border-rose-200 bg-rose-50 px-3 py-2 text-xs text-rose-700">{text}</div>
);

const toggle = (list: string[], id: string, on: boolean) => (on ? Array.from(new Set([...list, id])) : list.filter((x) => x !== id));

/** Domain checkboxes: in "all" mode they pick exclusions, in "selected" mode the included domains. */
function DomainScopePicker({ scope, onChange, invalid, excludeHelp }: {
  scope: Scope; onChange: (next: Scope) => void; invalid: boolean; excludeHelp?: string;
}) {
  const t = useT().settings.coding;
  const domains = useDomains();
  const excl = scope.mode === "all";
  return (
    <div className="space-y-1.5">
      {excl && <div className="text-xs font-medium text-stone-500">{t.exclude}</div>}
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
      {excl && <p className="text-xs text-stone-400">{excludeHelp ?? t.excludeHelp}</p>}
      <FieldError message={invalid ? t.domainsNone : null} />
    </div>
  );
}

const ScopeModeControl = ({ value, onChange }: { value: Mode; onChange: (m: Mode) => void }) => {
  const t = useT().settings.coding;
  return <SegmentedControl<Mode> value={value} onChange={onChange} options={[{ value: "all", label: t.domainsAll }, { value: "selected", label: t.domainsSelected }]} />;
};

/** Group label separating code-task, non-code-task and shared settings. */
const GroupLabel = ({ children }: { children: string }) => (
  <div className="flex items-center gap-2 pt-1 text-xs font-medium text-stone-500">
    <span className="shrink-0">{children}</span><span aria-hidden="true" className="h-px flex-1 bg-stone-200/80" />
  </div>
);

/** Settings → 任务会话 → 分拣自动起草 (`auto_session_proposals`): the one switch for triage drafting code and non-code cards,
 *  its domain scope, card expiry and the drafting notification (no daily caps; the backend has a fixed runaway guard). */
function TriageDraftSection({ draft, meta, errors, invalidScope, onChange }: {
  draft: TriageDraft; meta: CodingLoopConfigResponse; errors: Partial<Record<DraftNumKey, string>>; invalidScope: boolean; onChange: (p: Partial<TriageDraft>) => void;
}) {
  const t = useT().settings.coding;
  const labels: Record<DraftNumKey, string> = { expire_days: t.draftExpireDays };
  const off = draft.enabled ? "" : "opacity-65";
  return (
    <section className="space-y-3 rounded-xl border border-stone-200/90 bg-white p-4">
      <div>
        <div className="flex flex-wrap items-center justify-between gap-3">
          <h3 className="text-sm font-semibold text-stone-900">{t.draftTitle}</h3>
          <Switch checked={draft.enabled} onCheckedChange={(enabled) => onChange({ enabled })} aria-label={t.draftTitle} />
        </div>
        <p className="mt-1 text-xs leading-relaxed text-stone-500">{t.draftHelp}</p>
      </div>
      <div className={`space-y-3 border-t border-stone-100 pt-3 transition-opacity ${off}`}>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="text-sm font-medium text-stone-900">{t.scopeTitle}</div>
          <ScopeModeControl value={draft.scope.mode} onChange={(mode) => onChange({ scope: { ...draft.scope, mode } })} />
        </div>
        <DomainScopePicker scope={draft.scope} invalid={invalidScope} excludeHelp={t.draftExcludeHelp} onChange={(scope) => onChange({ scope })} />
        <div className="space-y-3">
          {DRAFT_NUM_KEYS.map((k) => {
            const lim = meta.limits[`auto_draft.${k}`];
            const hint = lim ? t.draftExpireHint(lim.min, lim.max) : undefined;
            return (
              <LabeledField key={k} label={labels[k]} hint={hint} error={errors[k]}>
                <Input size="sm" type="number" min={lim?.min} max={lim?.max} value={draft.nums[k]} error={Boolean(errors[k])} className="w-28 font-mono"
                  onChange={(e) => onChange({ nums: { ...draft.nums, [k]: e.target.value } })} />
              </LabeledField>
            );
          })}
        </div>
        <div className="border-t border-stone-100 pt-3">
          <Switch checked={draft.notify} onCheckedChange={(notify) => onChange({ notify })} label={t.draftNotify} />
        </div>
      </div>
    </section>
  );
}

/** Settings → 任务会话 → 全自动执行 (design task-sessions.md §15): per-domain manual / full-auto, the concurrency cap
 *  (the only throttle; no daily quota), the global pause, and the live queue (counts; the queued cards on demand). */
function AutoModeSection({ draft, meta, errors, onChange }: {
  draft: AutoDraft; meta: CodingLoopConfigResponse; errors: Partial<Record<AutoNumKey, string>>; onChange: (p: Partial<AutoDraft>) => void;
}) {
  const t = useT().settings.coding;
  const domains = useDomains();
  const [queueOpen, setQueueOpen] = useState(false);
  const st = meta.auto_status;
  const labels: Record<AutoNumKey, string> = { max_running: t.maxRunning };
  const helps: Record<AutoNumKey, string> = { max_running: t.maxRunningHelp(draft.nums.max_running) };
  const anyAuto = Object.values(draft.domains).some((m) => m === "auto");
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
      <div className="space-y-3">
        {AUTO_NUM_KEYS.map((k) => {
          const lim = meta.limits[`auto_mode.${k}`];
          return (
            <LabeledField key={k} label={labels[k]} hint={lim ? t.range(lim.min, lim.max) : undefined} help={helps[k]} error={errors[k]}>
              <Input size="sm" type="number" min={lim?.min} max={lim?.max} value={draft.nums[k]} error={Boolean(errors[k])} className="w-28 font-mono"
                onChange={(e) => onChange({ nums: { ...draft.nums, [k]: e.target.value } })} />
            </LabeledField>
          );
        })}
      </div>
      <div className="flex flex-wrap items-center justify-between gap-3 border-t border-stone-100 pt-3">
        <div className="min-w-0">
          <div className="text-sm font-medium text-stone-900">{t.autoPaused}</div>
          <p className="text-xs leading-relaxed text-stone-500">{t.autoPausedHelp}</p>
        </div>
        <Switch checked={draft.paused} onCheckedChange={(paused) => onChange({ paused })} aria-label={t.autoPaused} />
      </div>
      {st && (
        <div className="border-t border-stone-100 pt-3">
          <div className="flex flex-wrap items-center gap-2">
            <button type="button" onClick={() => setQueueOpen((o) => !o)} disabled={st.queue.length === 0}
              className="inline-flex items-center gap-1 text-xs font-medium text-indigo-600 transition hover:text-indigo-800 disabled:cursor-default disabled:text-stone-500">
              {st.queue.length > 0 && (queueOpen ? <ChevronDown className="h-3.5 w-3.5" /> : <ChevronRight className="h-3.5 w-3.5" />)}
              <span className="tabular-nums">{t.autoQueue(st.queued, st.running, st.max_running)}</span>
            </button>
          </div>
          <Collapsible open={queueOpen && st.queue.length > 0}>
            <ol className="mt-2 space-y-1">
              {st.queue.map((q, i) => (
                <li key={q.id} className="flex items-center gap-2 text-xs text-stone-600">
                  <span className="w-4 shrink-0 text-right tabular-nums text-stone-400">{i + 1}</span>
                  <Badge color={domains.colorOf(q.domain)}>{domains.shortOf(q.domain)}</Badge>
                  <span className="min-w-0 truncate" title={q.title}>{q.title}</span>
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
    </section>
  );
}

// Mirrors backend `runners::valid_runner_name`: 1–48 chars of a–z, 0–9, -, _, not starting with "-".
const EXT_NAME_RE = /^[a-z0-9_][a-z0-9_-]{0,47}$/;
// Mirrors backend `put_api` / `managed_cli::timeout_secs` clamp.
const TIMEOUT_MIN = 60;
const TIMEOUT_MAX = 7200;

/** Settings → 任务会话 → 任务执行器 (`config/runtime.json → task_runner`): choose built-in CLI runner or external plugin. */
function TaskRunnerSection({ onToast, onSaved }: { onToast: ToastFn; onSaved: () => void }) {
  const t = useT().settings.coding;
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [errorText, setErrorText] = useState("");
  const [data, setData] = useState<RunnersConfigResponse | null>(null);
  const [active, setActive] = useState("codex");
  const [timeoutStr, setTimeoutStr] = useState("1800");
  const [external, setExternal] = useState<Record<string, ExternalRunnerConfig>>({});
  const [addOpen, setAddOpen] = useState(false);
  const [extName, setExtName] = useState("");
  const [extLabel, setExtLabel] = useState("");
  const [extCommand, setExtCommand] = useState("");
  const [extArgs, setExtArgs] = useState("");
  const [extError, setExtError] = useState("");

  const apply = (res: RunnersConfigResponse) => {
    setData(res);
    setActive(res.active || "codex");
    setTimeoutStr(String(res.timeout_secs || 1800));
    setExternal(res.external ?? {});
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

  const timeoutInvalid = !inRange(timeoutStr, TIMEOUT_MIN, TIMEOUT_MAX);
  const dirty = useMemo(() => {
    if (!data) return false;
    return active !== data.active || timeoutStr !== String(data.timeout_secs) || JSON.stringify(external) !== JSON.stringify(data.external ?? {});
  }, [data, active, timeoutStr, external]);

  const rows = useMemo(() => {
    const base = data?.runners ?? [];
    const byId = new Map(base.map((r) => [r.id, r]));
    const out = base.filter((r) => r.builtin || (r.id.startsWith("external:") && r.id.slice(9) in external));
    for (const [name, cfg] of Object.entries(external)) {
      const id = `external:${name}`;
      if (!byId.has(id)) {
        out.push({
          id, label: cfg.label || name, active: active === id, available: true, builtin: false,
          capabilities: { id, label: cfg.label || name, manages_worktree: false, supports_followup: false, supports_design_mode: false, supports_model_catalog: false, supports_open_external: false },
        });
      }
    }
    return out;
  }, [data, external, active]);

  function addExternal() {
    const name = extName.trim(), command = extCommand.trim();
    if (!EXT_NAME_RE.test(name) || !command) { setExtError(t.runnerExternalNeedFields); return; }
    const args = extArgs.trim() ? extArgs.trim().split(/\s+/) : [];
    const label = extLabel.trim() || undefined;
    setExternal((prev) => ({ ...prev, [name]: { command, ...(args.length ? { args } : {}), ...(label ? { label } : {}) } }));
    setExtName(""); setExtLabel(""); setExtCommand(""); setExtArgs(""); setExtError(""); setAddOpen(false);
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
    if (!dirty || timeoutInvalid || saving) return;
    setSaving(true); setErrorText("");
    try {
      const res = await saveRunners({ active, timeout_secs: Number(timeoutStr), external });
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
    <section className="space-y-3 rounded-xl border border-stone-200/90 bg-white p-4">
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2">
            <Terminal className="h-4 w-4 text-stone-700" />
            <h3 className="text-sm font-semibold text-stone-900">{t.runnerTitle}</h3>
          </div>
          <p className="mt-1 text-xs leading-relaxed text-stone-500">{t.runnerHelp}</p>
        </div>
        <Button variant="secondary" size="xs" loading={loading} onClick={() => void load()}>
          {!loading && <RefreshCw className="h-3 w-3" />}{t.runnerRefresh}
        </Button>
      </div>

      {errorText && <ErrorAlert text={errorText} />}

      {loading && !data ? (
        <Skeleton className="h-28 w-full rounded-lg" />
      ) : (
        <>
          <div className="divide-y divide-stone-100 overflow-hidden rounded-lg border border-stone-200/80">
            {rows.map((r) => {
              const selected = active === r.id;
              const extKey = r.id.startsWith("external:") ? r.id.slice(9) : null;
              const caps = r.capabilities;
              return (
                <div key={r.id} className={`flex flex-wrap items-start gap-3 px-3 py-2.5 transition-colors ${selected ? "bg-indigo-50/45" : "hover:bg-stone-50/70"}`}>
                  <button
                    type="button"
                    onClick={() => setActive(r.id)}
                    className="flex min-w-0 flex-1 cursor-pointer items-start gap-2.5 text-left"
                  >
                    <span className={`mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center rounded-full border ${selected ? "border-indigo-600 bg-indigo-600 text-white" : "border-stone-300 bg-white"}`}>
                      {selected && <Check className="h-2.5 w-2.5 stroke-[3]" />}
                    </span>
                    <span className="min-w-0 flex-1 space-y-1">
                      <span className="flex flex-wrap items-center gap-1.5">
                        <span className="text-sm font-medium text-stone-900">{r.label}</span>
                        <span className="font-mono text-2xs text-stone-400">{r.id}</span>
                        <Badge tone={r.builtin ? "neutral" : "indigo"}>{r.builtin ? t.runnerBuiltin : t.runnerExternal}</Badge>
                        <span className="inline-flex items-center gap-1 text-xs">
                          <StatusDot ok={r.available} warn={!r.available} />
                          <span className={r.available ? "text-emerald-700" : "text-amber-700"}>{r.available ? t.runnerAvailable : t.runnerUnavailable}</span>
                        </span>
                      </span>
                      <span className="flex flex-wrap items-center gap-1">
                        {caps.manages_worktree && <Badge>{t.runnerCapWorktree}</Badge>}
                        {caps.supports_followup && <Badge>{t.runnerCapFollowup}</Badge>}
                        {caps.supports_design_mode && <Badge>{t.runnerCapDesign}</Badge>}
                        {caps.supports_model_catalog && <Badge>{t.runnerCapModels}</Badge>}
                        {caps.supports_open_external && <Badge>{t.runnerCapExternalUi}</Badge>}
                      </span>
                      {!r.available && r.error && <span className="block text-xs text-amber-700">{r.error}</span>}
                    </span>
                  </button>
                  {extKey && (
                    <Tooltip content={t.runnerExternalRemove}>
                      <Button variant="danger-ghost" size="icon-xs" aria-label={t.runnerExternalRemove} onClick={() => removeExternal(extKey)}>
                        <Trash2 className="h-3.5 w-3.5" />
                      </Button>
                    </Tooltip>
                  )}
                </div>
              );
            })}
          </div>

          <div className="flex flex-wrap items-end justify-between gap-3 border-t border-stone-100 pt-3">
            <LabeledField label={t.runnerTimeout} hint={t.runnerTimeoutHint} error={timeoutInvalid ? t.outOfRange(TIMEOUT_MIN, TIMEOUT_MAX) : undefined}>
              <Input size="sm" type="number" min={TIMEOUT_MIN} max={TIMEOUT_MAX} value={timeoutStr} error={timeoutInvalid} className="w-32 font-mono"
                onChange={(e) => setTimeoutStr(e.target.value)} />
            </LabeledField>
            <Button variant="secondary" size="xs" onClick={() => { setAddOpen((o) => !o); setExtError(""); }}>
              <Plus className="h-3 w-3" />{t.runnerExternalAdd}
            </Button>
          </div>

          <Collapsible open={addOpen}>
            <div className="space-y-2.5 rounded-lg border border-stone-200/80 bg-stone-50/60 p-3">
              <div className="text-xs font-medium text-stone-700">{t.runnerExternalTitle}</div>
              <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                <LabeledField label={t.runnerExternalName}>
                  <Input size="sm" value={extName} onChange={(e) => setExtName(e.target.value)} placeholder={t.runnerExternalNamePlaceholder} className="bg-white font-mono" />
                </LabeledField>
                <LabeledField label={t.runnerExternalLabel}>
                  <Input size="sm" value={extLabel} onChange={(e) => setExtLabel(e.target.value)} placeholder={t.runnerExternalLabelPlaceholder} className="bg-white" />
                </LabeledField>
                <LabeledField label={t.runnerExternalCommand}>
                  <Input size="sm" value={extCommand} onChange={(e) => setExtCommand(e.target.value)} placeholder={t.runnerExternalCommandPlaceholder} className="bg-white font-mono" />
                </LabeledField>
                <LabeledField label={t.runnerExternalArgs}>
                  <Input size="sm" value={extArgs} onChange={(e) => setExtArgs(e.target.value)} placeholder={t.runnerExternalArgsPlaceholder} className="bg-white font-mono" />
                </LabeledField>
              </div>
              <FieldError message={extError || null} />
              <div className="flex justify-end gap-1.5">
                <Button variant="ghost" size="xs" onClick={() => setAddOpen(false)}>{t.revert}</Button>
                <Button variant="secondary" size="xs" onClick={addExternal}>{t.runnerExternalAddBtn}</Button>
              </div>
            </div>
          </Collapsible>

          {dirty && (
            <div className="flex flex-wrap items-center justify-between gap-2 border-t border-stone-100 pt-2.5">
              <span className="inline-flex items-center gap-1.5 text-xs font-medium text-amber-700"><StatusDot warn />{t.unsaved}</span>
              <div className="flex items-center gap-1.5">
                <Button variant="secondary" size="xs" disabled={saving} onClick={() => { if (data) apply(data); setErrorText(""); }}>
                  <RotateCcw className="h-3 w-3" />{t.revert}
                </Button>
                <Button variant="primary" size="xs" loading={saving} disabled={timeoutInvalid} onClick={() => void handleSave()}>
                  {saving ? t.saving : t.runnerSave}
                </Button>
              </div>
            </div>
          )}
        </>
      )}
    </section>
  );
}

/** Settings → 任务会话 → 默认模型 (design task-sessions.md §16): the global default and one model per task type, each
 *  picked from the active runner's catalog; type rows may follow the global default or stop at the runner's own default. */
function ModelsSection({ draft, saved, stale, onChange, refreshKey }: {
  draft: TaskModelsConfig; saved: TaskModelsConfig; stale: string[]; onChange: (p: Partial<TaskModelsConfig>) => void; refreshKey: number;
}) {
  const t = useT().settings.coding;
  const tp = useT().verify.picker;
  const [runnerModels, setRunnerModels] = useState<RunnerModelsResponse | null>(null);
  useEffect(() => {
    let cancelled = false;
    void loadRunnerModelsCached().then((res) => { if (!cancelled) setRunnerModels(res); }).catch(() => {});
    return () => { cancelled = true; };
  }, [refreshKey]);
  const globalSummary = draft.default ? runnerModelLabel(runnerModels, draft.default.provider, draft.default.model) : tp.runnerDefault;
  return (
    <section className="space-y-3 rounded-xl border border-stone-200/90 bg-white p-4">
      <div>
        <h3 className="text-sm font-semibold text-stone-900">{t.modelsTitle}</h3>
        <p className="mt-1 text-xs leading-relaxed text-stone-500">{t.modelsHelp}</p>
      </div>
      <div className="divide-y divide-stone-100 overflow-hidden rounded-lg border border-stone-200/80">
        {MODEL_KEYS.map((k) => {
          const v = draft[k];
          const isStale = stale.includes(k) && JSON.stringify(v) === JSON.stringify(saved[k]);
          return (
            <div key={k} className="grid grid-cols-1 items-center gap-2 px-3 py-2.5 sm:grid-cols-[minmax(0,1fr)_minmax(0,1.4fr)]">
              <div className="min-w-0">
                <div className="text-sm font-medium text-stone-900">{t.modelsRows[k]}</div>
                <p className="text-xs leading-relaxed text-stone-500">{t.modelsRowHelp[k]}</p>
              </div>
              <div className="min-w-0 space-y-1">
                <RunnerModelPicker
                  runnerModels={runnerModels} value={selOf(v)} onChange={(s) => onChange({ [k]: valueOf(k, s) })}
                  inherit={k === "default" ? undefined : { label: t.followGlobal, summary: globalSummary, active: v === null, onPick: () => onChange({ [k]: null }) }}
                />
                <FieldError message={(isStale && t.modelStale) || (incompleteModel(v) && tp.pickModel) || null} />
              </div>
            </div>
          );
        })}
      </div>
    </section>
  );
}

/** Settings → Coding loop: task runner & loop settings, plus the worktree inventory tab. */
export function CodingLoopPanel({ onToast, onDirtyChange }: {
  onToast: ToastFn; onDirtyChange?: (dirty: boolean) => void;
}) {
  const t = useT().settings.coding;
  const domains = useDomains();
  const [tab, setTab] = useState<Tab>("settings");
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [errorText, setErrorText] = useState("");
  const [meta, setMeta] = useState<CodingLoopConfigResponse | null>(null);
  const [saved, setSaved] = useState<Draft | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [advancedOpen, setAdvancedOpen] = useState(false);
  const [modelsRefreshKey, setModelsRefreshKey] = useState(0);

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

  const dirty = useMemo(() => Boolean(saved && draft && JSON.stringify(saved) !== JSON.stringify(draft)), [saved, draft]);
  useEffect(() => { onDirtyChange?.(dirty); }, [dirty, onDirtyChange]);

  const numErrors = useMemo(() => {
    const out: Partial<Record<NumKey, string>> = {};
    if (!draft || !meta) return out;
    for (const k of NUM_KEYS) {
      const { min, max } = meta.limits[k];
      if (!inRange(draft.nums[k], min, max)) out[k] = t.outOfRange(min, max);
    }
    return out;
  }, [draft, meta, t]);
  const mbErrors = useMemo(() => {
    const out: Partial<Record<MbKey, string>> = {};
    if (!draft || !meta) return out;
    for (const k of MB_KEYS) {
      const lim = meta.limits[`general.${k}`];
      if (lim && !inRange(draft.general.mb[k], lim.min, lim.max)) out[k] = t.outOfRange(lim.min, lim.max);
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
  const invalid = modelsInvalid || domainsInvalid || generalDomainsInvalid || triageDomainsInvalid || Object.keys(numErrors).length > 0
    || Object.keys(mbErrors).length > 0 || Object.keys(autoErrors).length > 0 || Object.keys(draftErrors).length > 0;

  const patch = (p: Partial<Draft>) => setDraft((d) => (d ? { ...d, ...p } : d));
  const patchGeneral = (p: Partial<GeneralDraft>) => setDraft((d) => (d ? { ...d, general: { ...d.general, ...p } } : d));
  const patchAuto = (p: Partial<AutoDraft>) => setDraft((d) => (d ? { ...d, auto: { ...d.auto, ...p } } : d));
  const patchTriage = (p: Partial<TriageDraft>) => setDraft((d) => (d ? { ...d, triage: { ...d.triage, ...p } } : d));
  const patchModels = (p: Partial<TaskModelsConfig>) => setDraft((d) => (d ? { ...d, models: { ...d.models, ...p } } : d));

  async function handleSave() {
    if (!saved || !draft || !meta || invalid || saving) return;
    setSaving(true); setErrorText("");
    try {
      const patchBody = buildPatch(saved, draft);
      apply(await saveCodingLoopConfig(patchBody, meta.version));
      // Cards preview their default model from the models list; fetch it again after the defaults changed.
      if (patchBody.models) { invalidateRunnerModelsCache(); setModelsRefreshKey((n) => n + 1); }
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
      { value: "settings", label: <span className="inline-flex items-center gap-1.5">{t.tabs.settings}{dirty && <span className="h-1.5 w-1.5 rounded-full bg-amber-500" aria-label={t.unsaved} />}</span> },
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

  // Repositories worth listing: those in the effective domain scope, plus anything already selected.
  const scopeDomains = draft.domainsMode === "all" ? domains.list.map((d) => d.id).filter((id) => !draft.exclude.includes(id)) : draft.domains;
  const repoRows = meta.repos.filter((r) => draft.repos.includes(r.path) || r.domains.some((d) => scopeDomains.includes(d)));
  const off = draft.enabled ? "" : "opacity-65";
  const gen = draft.general;
  const genOff = gen.enabled ? "" : "opacity-65";
  const sharedOff = draft.enabled || gen.enabled ? "" : "opacity-65";

  return (
    <div className="space-y-4">
      {header}

      {errorText && <ErrorAlert text={errorText} />}

      <GroupLabel>{t.groupRunner}</GroupLabel>
      <TaskRunnerSection onToast={onToast} onSaved={() => setModelsRefreshKey((n) => n + 1)} />

      <GroupLabel>{t.groupDraft}</GroupLabel>
      <TriageDraftSection draft={draft.triage} meta={meta} errors={draftErrors} invalidScope={triageDomainsInvalid} onChange={patchTriage} />

      <GroupLabel>{t.groupAuto}</GroupLabel>
      <AutoModeSection draft={draft.auto} meta={meta} errors={autoErrors} onChange={patchAuto} />

      <GroupLabel>{t.groupModels}</GroupLabel>
      <ModelsSection draft={draft.models} saved={saved?.models ?? draft.models} stale={meta.stale_models ?? []} onChange={patchModels} refreshKey={modelsRefreshKey} />

      <GroupLabel>{t.groupCode}</GroupLabel>

      <section className="rounded-xl border border-stone-200/90 bg-white p-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <h3 className="text-sm font-semibold text-stone-900">{t.enable}</h3>
          <Switch checked={draft.enabled} onCheckedChange={(enabled) => patch({ enabled })} aria-label={t.enable} />
        </div>
        <p className="mt-1 text-xs leading-relaxed text-stone-500">{t.enableHelp}</p>
      </section>

      <section className={`space-y-3 rounded-xl border border-stone-200/90 bg-white p-4 transition-opacity ${off}`}>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h3 className="text-sm font-semibold text-stone-900">{t.scopeTitle}</h3>
          <ScopeModeControl value={draft.domainsMode} onChange={(domainsMode) => patch({ domainsMode })} />
        </div>
        <DomainScopePicker scope={{ mode: draft.domainsMode, domains: draft.domains, exclude: draft.exclude }} invalid={domainsInvalid}
          onChange={(s) => patch({ domains: s.domains, exclude: s.exclude })} />
      </section>

      <section className={`space-y-3 rounded-xl border border-stone-200/90 bg-white p-4 transition-opacity ${off}`}>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h3 className="text-sm font-semibold text-stone-900">{t.reposTitle}</h3>
          <SegmentedControl<Mode> value={draft.reposMode} onChange={(reposMode) => patch({ reposMode })}
            options={[{ value: "all", label: t.reposAll }, { value: "selected", label: t.reposSelected }]} />
        </div>
        <p className="text-xs leading-relaxed text-stone-500">{t.reposHelp}</p>
        {draft.reposMode === "selected" && (
          <div className="space-y-2">
            {draft.repos.length === 0 && (
              <div role="alert" className="flex items-start gap-2 rounded-lg border border-amber-200 bg-amber-50 px-3 py-2 text-xs text-amber-800">
                <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />{t.reposNone}
              </div>
            )}
            {repoRows.length === 0 ? <p className="text-xs text-stone-400">{t.reposEmpty}</p> : (
              <div className="divide-y divide-stone-100 overflow-hidden rounded-lg border border-stone-200/80">
                {repoRows.map((r) => (
                  <label key={r.path} className="flex cursor-pointer items-center gap-2.5 px-3 py-2 transition-colors hover:bg-stone-50/70">
                    <Checkbox checked={draft.repos.includes(r.path)} onCheckedChange={(on) => patch({ repos: toggle(draft.repos, r.path, on) })} />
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
      </section>

      <GroupLabel>{t.groupGeneral}</GroupLabel>

      <section className="rounded-xl border border-stone-200/90 bg-white p-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <h3 className="text-sm font-semibold text-stone-900">{t.generalEnable}</h3>
          <Switch checked={gen.enabled} onCheckedChange={(enabled) => patchGeneral({ enabled })} aria-label={t.generalEnable} />
        </div>
        <p className="mt-1 text-xs leading-relaxed text-stone-500">{t.generalEnableHelp}</p>
      </section>

      <section className={`space-y-3 rounded-xl border border-stone-200/90 bg-white p-4 transition-opacity ${genOff}`}>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h3 className="text-sm font-semibold text-stone-900">{t.scopeTitle}</h3>
          <ScopeModeControl value={gen.scope.mode} onChange={(mode) => patchGeneral({ scope: { ...gen.scope, mode } })} />
        </div>
        <DomainScopePicker scope={gen.scope} invalid={generalDomainsInvalid} onChange={(scope) => patchGeneral({ scope })} />
        <div className="flex flex-wrap items-center justify-between gap-3 border-t border-stone-100 pt-3">
          <div className="min-w-0">
            <div className="text-sm font-medium text-stone-900">{t.autoRework}</div>
            <p className="text-xs leading-relaxed text-stone-500">{t.generalAutoReworkHelp}</p>
          </div>
          <Switch checked={gen.auto_rework} onCheckedChange={(auto_rework) => patchGeneral({ auto_rework })} aria-label={t.autoRework} />
        </div>
      </section>

      <GroupLabel>{t.groupShared}</GroupLabel>

      <section className={`space-y-2 rounded-xl border border-stone-200/90 bg-white p-4 transition-opacity ${sharedOff}`}>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h3 className="text-sm font-semibold text-stone-900">{t.effortTitle}</h3>
          <SegmentedControl value={draft.effort} onChange={(effort) => patch({ effort })}
            options={meta.efforts.map((e) => ({ value: e, label: t.efforts[e] ?? e }))} />
        </div>
        <p className="text-xs leading-relaxed text-stone-500">{t.effortHelp}</p>
      </section>

      <div className="overflow-hidden rounded-xl border border-stone-200/90 bg-white">
        <button type="button" onClick={() => setAdvancedOpen((o) => !o)} className="flex w-full items-center gap-1.5 px-4 py-2.5 text-left text-xs font-medium text-stone-600 transition hover:text-stone-900">
          {advancedOpen ? <ChevronDown className="h-3.5 w-3.5 text-stone-400" /> : <ChevronRight className="h-3.5 w-3.5 text-stone-400" />}
          <span>{t.advanced}</span>
          {!advancedOpen && <span className="truncate font-normal text-stone-400">{t.advancedSummary(Number(draft.nums.max_fix_rounds), Number(draft.nums.budget_minutes))}</span>}
        </button>
        <Collapsible open={advancedOpen}>
          <div className="space-y-3 border-t border-stone-100 p-4">
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
              {NUM_KEYS.map((k) => {
                const { min, max } = meta.limits[k];
                const label = { max_fix_rounds: t.maxFixRounds, budget_minutes: t.budgetMinutes, max_llm_calls: t.maxLlmCalls }[k];
                return (
                  <LabeledField key={k} label={label} hint={t.range(min, max)} error={numErrors[k]}>
                    <Input size="sm" type="number" min={min} max={max} value={draft.nums[k]} error={Boolean(numErrors[k])} className="font-mono"
                      onChange={(e) => patch({ nums: { ...draft.nums, [k]: e.target.value } })} />
                  </LabeledField>
                );
              })}
            </div>
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
              {MB_KEYS.map((k) => {
                const lim = meta.limits[`general.${k}`];
                return (
                  <LabeledField key={k} label={k === "max_input_mb" ? t.maxInputMb : t.maxDeliveryMb} hint={lim ? t.range(lim.min, lim.max) : undefined} error={mbErrors[k]}>
                    <Input size="sm" type="number" min={lim?.min} max={lim?.max} value={gen.mb[k]} error={Boolean(mbErrors[k])} className="font-mono"
                      onChange={(e) => patchGeneral({ mb: { ...gen.mb, [k]: e.target.value } })} />
                  </LabeledField>
                );
              })}
            </div>
            <div className="flex flex-wrap gap-x-6 gap-y-2 border-t border-stone-100 pt-3">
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
