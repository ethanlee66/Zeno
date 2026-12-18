import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Check, ChevronDown, FlaskConical, Info, KeyRound, Loader2, PencilLine, RefreshCw, RotateCcw,
  ShieldAlert, ShieldCheck, Webhook, X, Zap,
} from "lucide-react";
import { apiErrorText, fetchBrainSettings, saveBrainSettings, saveFastBrainKey, testBrainSettings, testFastBrain } from "../api";
import { brainConfigChanged } from "../configBus";
import { tr, useT } from "../i18n";
import type {
  BrainConfig, BrainMode, BrainPermissionMode, BrainProviderId, BrainProviderInfo, BrainSettingsResponse,
  BrainTestResponse, ChatPermissionMode, FastBrainConfig, FastBrainProviderId,
} from "../types";
import { errMsg } from "../utils/common";
import type { ToastFn } from "../utils/useTodoActions";
import { formatModelDisplay, getEffortDisplay, ProviderIcon } from "./ask/engineDisplay";
import { CollapsibleSection, LabeledField, StatusDot, TestResultBanner } from "./FormBits";
import { EffortDot, ModelPickerPopover, type ModelPickerRow, type ModelPickerTab } from "./ModelPickerPopover";
import { Badge, Button, Input, PopoverTrigger, SegmentedControl, Select, Skeleton, Switch, Textarea, Tooltip } from "./ui";

type BrainPanelTab = "engine" | "fast" | "runs";
type RunsFilter = "all" | "failed";

const formatSecTime = (ts?: string) => {
  if (!ts) return "—";
  const m = ts.match(/(\d{2}-\d{2})[T ](\d{2}:\d{2}:\d{2})/);
  return m ? `${m[1]} ${m[2]}` : ts.slice(0, 19).replace("T", " ");
};
const parseLines = (v: string) => v.split(/\r?\n/).map((l) => l.trim()).filter(Boolean);

const DEFAULT_FAST_BRAIN: FastBrainConfig = {
  enabled: false, provider: "openai_compatible", base_url: "", model: "",
  keychain_service: "zeno-fast-llm-api-key", env_var: "ZENO_FAST_LLM_API_KEY", timeout_seconds: 60, fallback_on_deep_failure: true, allow_oneshot_fallback: false,
};
const FALLBACK_FAST_PROVIDERS: Array<{ id: FastBrainProviderId; label: string; default_base_url: string; default_model: string }> = [
  { id: "openai_compatible", get label() { return tr().settings.brain.fastProviders.openai_compatible; }, default_base_url: "https://api.openai.com/v1", default_model: "gpt-4o-mini" },
  { id: "anthropic", label: "Anthropic Messages API", default_base_url: "https://api.anthropic.com", default_model: "claude-3-5-haiku-latest" },
  { id: "gemini", label: "Gemini API", default_base_url: "https://generativelanguage.googleapis.com/v1beta", default_model: "gemini-2.5-flash" },
  { id: "ollama", get label() { return tr().settings.brain.fastProviders.ollama; }, default_base_url: "http://127.0.0.1:11434/v1", default_model: "qwen2.5:7b" },
];

const FAST_BRAIN_PRESETS: Array<{ id: string; label: string; provider: FastBrainProviderId; base_url: string; model: string }> = [
  { id: "deepseek", label: "DeepSeek", provider: "openai_compatible", base_url: "https://api.deepseek.com/v1", model: "deepseek-chat" },
  { id: "openrouter", label: "OpenRouter", provider: "openai_compatible", base_url: "https://openrouter.ai/api/v1", model: "openai/gpt-4o-mini" },
  { id: "openai", label: "OpenAI", provider: "openai_compatible", base_url: "https://api.openai.com/v1", model: "gpt-4o-mini" },
  { id: "ollama", label: "Ollama", provider: "ollama", base_url: "http://127.0.0.1:11434/v1", model: "qwen2.5:7b" },
];

function ClampedNumberInput({ value, min, max, fallback, onCommit, className }: {
  value: number; min: number; max: number; fallback: number;
  onCommit: (next: number) => void; className?: string;
}) {
  const [raw, setRaw] = useState(String(value));
  useEffect(() => { setRaw(String(value)); }, [value]);
  const clamp = (s: string) => {
    const n = Number(s.trim());
    if (!s.trim() || !Number.isFinite(n)) return fallback;
    return Math.max(min, Math.min(max, Math.round(n)));
  };
  return (
    <Input
      size="sm" type="number" min={min} max={max} value={raw} className={className}
      onChange={(e) => {
        const next = e.target.value;
        setRaw(next);
        const n = Number(next.trim());
        if (next.trim() !== "" && Number.isFinite(n) && n >= min && n <= max) onCommit(Math.round(n));
      }}
      onBlur={() => { const c = clamp(raw); setRaw(String(c)); onCommit(c); }}
    />
  );
}
// Mode / permission copy comes from the `settings.brain` dictionary (modes, perm, chatPerm) and overrides backend labels.
const fallbackChatModes = (): Array<{ id: ChatPermissionMode; label: string; hint: string }> => [
  { id: "review", ...tr().settings.brain.chatPerm.review },
  { id: "full_access", ...tr().settings.brain.chatPerm.full_access },
];
const cloneConfig = (c: BrainConfig): BrainConfig => ({
  ...c, chat_permission_mode: c.chat_permission_mode === "full_access" ? "full_access" : "review",
  extra_args: [...c.extra_args], custom: { ...c.custom, args: [...c.custom.args] }, webhook: { ...c.webhook },
  fast_brain: { ...DEFAULT_FAST_BRAIN, ...(c.fast_brain ?? {}) },
});

const engineSlice = (c: BrainConfig) => JSON.stringify({
  mode: c.mode, provider: c.provider, model: c.model, effort: c.effort,
  timeout_seconds: c.timeout_seconds, coalesce_window_seconds: c.coalesce_window_seconds,
  binary: c.binary, extra_args: c.extra_args, custom: c.custom, webhook: c.webhook,
});
const permSlice = (c: BrainConfig) => JSON.stringify({
  permission_mode: c.permission_mode, chat_permission_mode: c.chat_permission_mode,
});
const fastSlice = (c: BrainConfig) => JSON.stringify(c.fast_brain ?? DEFAULT_FAST_BRAIN);

const BRAIN_FAVORITES_KEY = "zeno.brain.favoriteModels";

function BrainModelPicker({ providers, providerId, model, effort, onChange }: {
  providers: BrainProviderInfo[];
  providerId: BrainProviderId;
  model: string;
  effort: string;
  onChange: (next: { provider: BrainProviderId; model: string; effort: string }) => void;
}) {
  const tp = useT().settings.brain.picker;
  const [open, setOpen] = useState(false);
  const [customMode, setCustomMode] = useState(false);

  const providerById = useMemo(() => new Map(providers.map((p) => [p.id, p])), [providers]);
  const activeProv = providerById.get(providerId) ?? providers[0];
  const isPresetModel = Boolean(activeProv && activeProv.models.includes(model));
  const isCustomValue = Boolean(model.trim() && !isPresetModel);

  useEffect(() => {
    if (isPresetModel) setCustomMode(false);
  }, [isPresetModel, providerId]);

  const tabs = useMemo<ModelPickerTab[]>(() =>
    providers.map((p) => ({
      id: p.id,
      label: p.label,
      tooltip: p.id === "custom" ? tp.tabCustom(p.label) : p.installed ? tp.tabInstalled(p.label, p.version ?? "") : tp.tabMissing(p.label),
      engine: "local_cli",
      provider: p.id,
      isCurrent: p.id === providerId,
    })), [providers, providerId, tp]);

  const rows = useMemo<ModelPickerRow<{ provider: BrainProviderInfo; model: string }>[]>(() =>
    providers.flatMap((provider) => {
      const nonEmpty = provider.models.filter((m) => m.trim() !== "");
      const ordered = [...nonEmpty, ""];
      return ordered.map((m) => {
        const isDefault = m === "";
        const label = isDefault ? tp.cliDefault : formatModelDisplay(m, provider.label).display;
        return {
          key: `${provider.id}:${m}`,
          tabId: provider.id,
          engine: "local_cli",
          provider: provider.id,
          label,
          title: m || label,
          providerTag: provider.label,
          isDefaultBadge: isDefault,
          searchText: [label, m, provider.label, provider.id, isDefault ? tp.defaultSearch : ""].join(" ").toLowerCase(),
          data: { provider, model: m },
        };
      });
    }), [providers, tp]);

  const pickRow = useCallback((row: ModelPickerRow<{ provider: BrainProviderInfo; model: string }>, closeAfter: boolean) => {
    const { provider, model: nextModel } = row.data;
    const sameProv = provider.id === providerId;
    const validEfforts = provider.efforts.filter(Boolean);
    const nextEffort = sameProv && effort && validEfforts.includes(effort) ? effort : "";
    setCustomMode(false);
    onChange({ provider: provider.id, model: nextModel, effort: nextEffort });
    if (closeAfter || (sameProv && nextModel === model) || validEfforts.length === 0) setOpen(false);
  }, [providerId, model, effort, onChange]);

  const validEfforts = useMemo(() => (activeProv?.efforts ?? []).filter(Boolean), [activeProv]);
  const activeEffort = effort && validEfforts.includes(effort) ? getEffortDisplay(effort) : null;
  const triggerLabel = customMode && !model.trim()
    ? tp.customModelId
    : formatModelDisplay(model, activeProv?.label).display;

  return (
    <div className="space-y-1.5">
      <ModelPickerPopover
        open={open}
        onOpenChange={setOpen}
        favoritesKey={BRAIN_FAVORITES_KEY}
        tabs={tabs}
        rows={rows}
        preferredTabId={providerId}
        selectedRowKey={!customMode ? `${providerId}:${model}` : ""}
        onPickRow={pickRow}
        align="start"
        side="bottom"
        sideOffset={6}
        widthClass="w-[400px]"
        splitMinHeightClass="min-h-[210px]"
        listPaddingClass="py-1"
        railAriaLabel={tp.railAria}
        searchPlaceholder={tp.searchPlaceholder}
        searchAriaLabel={tp.searchAria}
        listAriaLabel={tp.listAria}
        emptySearchHint={tp.emptyHint}
        trigger={
          <PopoverTrigger asChild>
            <button
              type="button"
              aria-label={tp.triggerAria}
              className={`flex h-9 w-full cursor-pointer items-center justify-between gap-2 rounded-lg border bg-white px-3 text-left text-xs transition outline-none ${open ? "border-stone-900 ring-2 ring-stone-900/10" : "border-stone-200 hover:border-stone-300"}`}
            >
              <span className="flex min-w-0 flex-1 items-center gap-2">
                <ProviderIcon engine="local_cli" provider={providerId} size={16} />
                <span className="truncate text-sm font-medium text-stone-900" title={model || triggerLabel}>{triggerLabel}</span>
                {activeProv && (
                  <span className="hidden shrink-0 items-center gap-1 rounded-md bg-stone-100 px-2 py-0.5 text-xs font-medium leading-4 text-stone-600 sm:inline-flex">
                    <StatusDot ok={activeProv.id !== "custom" && activeProv.installed} />
                    <span>{activeProv.label}</span>
                  </span>
                )}
                {isCustomValue && <Badge tone="neutral">{tp.custom}</Badge>}
              </span>
              <span className="flex shrink-0 items-center gap-2">
                {activeEffort ? (
                  <Tooltip content={tp.effortTip(activeEffort.label, activeEffort.zh)}>
                    <span className="inline-flex items-center gap-1.5 rounded-md border border-stone-200/80 bg-stone-50/90 px-2 py-0.5 text-xs font-medium text-stone-700">
                      <EffortDot dotColor={activeEffort.dotColor} glowColor={activeEffort.glowColor} />
                      <span>{activeEffort.label}</span>
                    </span>
                  </Tooltip>
                ) : validEfforts.length > 0 ? (
                  <span className="hidden text-xs text-stone-400 sm:inline">{tp.defaultEffort}</span>
                ) : null}
                <ChevronDown className={`h-3.5 w-3.5 shrink-0 text-stone-400 transition-transform duration-150 ${open ? "rotate-180 text-stone-600" : ""}`} />
              </span>
            </button>
          </PopoverTrigger>
        }
        renderTabHeader={(id) => {
          const p = providerById.get(id as BrainProviderId);
          if (!p) return null;
          return (
            <div className="flex items-center justify-between gap-2 px-3 pt-1.5 pb-0.5 text-2xs font-medium text-zinc-400">
              <span className="truncate">{p.label}</span>
              <span className="inline-flex shrink-0 items-center gap-1">
                <StatusDot ok={p.id !== "custom" && p.installed} />
                <span className="font-mono">{p.id === "custom" ? tp.commandTemplate : p.installed ? (p.version || tp.installed) : tp.notDetected}</span>
              </span>
            </div>
          );
        }}
        renderListFooter={(id) => {
          const p = providerById.get(id as BrainProviderId);
          if (!p) return null;
          return (
            <button
              type="button"
              onClick={() => {
                const sameProv = p.id === providerId;
                const nextEffort = sameProv && effort && p.efforts.filter(Boolean).includes(effort) ? effort : "";
                setCustomMode(true);
                onChange({ provider: p.id, model: sameProv ? model : "", effort: nextEffort });
                setOpen(false);
              }}
              className="mt-1 flex h-[32px] w-full cursor-pointer items-center gap-2 rounded-[7px] px-2 text-xs text-zinc-500 transition hover:bg-black/[0.05] hover:text-zinc-800"
            >
              <PencilLine className="h-3.5 w-3.5 shrink-0 text-zinc-400" />
              <span>{tp.customFor(p.label)}</span>
            </button>
          );
        }}
        effort={validEfforts.length > 0 ? {
          efforts: validEfforts,
          value: effort,
          onChange: (nextEffort) => onChange({ provider: providerId, model, effort: nextEffort }),
        } : null}
        footerLeft={
          validEfforts.length > 0 ? (
            <span>
              {tp.effortFooter(activeEffort?.label ?? null, activeEffort?.zh ?? "")}
            </span>
          ) : <span className="text-zinc-400">{tp.noEffort}</span>
        }
        footerRight={effort ? (
          <button type="button" onClick={() => onChange({ provider: providerId, model, effort: "" })} className="shrink-0 cursor-pointer text-xs text-zinc-500 transition hover:text-zinc-900">
            {tp.resetDefault}
          </button>
        ) : undefined}
      />

      {(customMode || isCustomValue) && (
        <div className="flex items-center gap-2">
          <Input
            size="sm" type="text" clearable value={model}
            onChange={(e) => onChange({ provider: providerId, model: e.target.value, effort })}
            onClear={() => onChange({ provider: providerId, model: "", effort })}
            placeholder={providerId === "opencode" ? tp.opencodePlaceholder : tp.customPlaceholder}
            wrapperClassName="flex-1" className="bg-white font-mono"
          />
          {customMode && (
            <Button variant="secondary" size="sm" onClick={() => setCustomMode(false)}>{tp.done}</Button>
          )}
        </div>
      )}
    </div>
  );
}

function BrainProbeBanner({ result, okLabel, failLabel, onDismiss }: {
  result: BrainTestResponse; okLabel: string; failLabel: string; onDismiss: () => void;
}) {
  const closeLabel = useT().settings.brain.closeResult;
  const body = result.error || result.summary || result.message;
  return (
    <div className="relative">
      <TestResultBanner
        ok={result.ok}
        className="pr-8"
        message={
          <span className="flex flex-wrap items-center gap-2">
            <span>{result.ok ? okLabel : failLabel}</span>
            {result.model && <span className="rounded-md bg-white/80 px-2 py-0.5 font-mono text-xs font-normal leading-4 text-stone-700">{result.model}</span>}
            {typeof result.duration_seconds === "number" && <span className="font-mono text-2xs opacity-75">{result.duration_seconds}s</span>}
          </span>
        }
        detail={(body || result.command_preview) && (
          <div className="space-y-1">
            {body && <p className="whitespace-pre-wrap break-words leading-relaxed">{body}</p>}
            {result.command_preview && <div className="truncate font-mono opacity-80" title={result.command_preview}>$ {result.command_preview}</div>}
          </div>
        )}
      />
      <button
        type="button" onClick={onDismiss} aria-label={closeLabel}
        className="absolute top-2 right-2 rounded p-0.5 text-stone-400 transition hover:bg-black/5 hover:text-stone-700"
      >
        <X className="h-3.5 w-3.5" />
      </button>
    </div>
  );
}

export function BrainConfigPanel({ onToast, onChanged, onDirtyChange }: {
  onToast: ToastFn; onChanged: () => void; onDirtyChange: (dirty: boolean) => void;
}) {
  const tb = useT().settings.brain;
  const [data, setData] = useState<BrainSettingsResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [draft, setDraft] = useState<BrainConfig | null>(null);
  const [savedConfig, setSavedConfig] = useState<BrainConfig | null>(null);
  const [version, setVersion] = useState("");
  const [saving, setSaving] = useState(false);

  const [tab, setTab] = useState<BrainPanelTab>("engine");
  const [runsFilter, setRunsFilter] = useState<RunsFilter>("all");
  const [showEngineAdvanced, setShowEngineAdvanced] = useState(false);
  const [showFastAdvanced, setShowFastAdvanced] = useState(false);

  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<BrainTestResponse | null>(null);
  const [extraArgsText, setExtraArgsText] = useState("");
  const [customArgsText, setCustomArgsText] = useState("");

  const [fastKeyConfigured, setFastKeyConfigured] = useState(false);
  const [fastKeyInput, setFastKeyInput] = useState("");
  const [savingKey, setSavingKey] = useState(false);
  const [fastTesting, setFastTesting] = useState(false);
  const [fastTestResult, setFastTestResult] = useState<BrainTestResponse | null>(null);

  const load = useCallback(async (preserveDraft = false) => {
    setLoading(true); setError("");
    try {
      const res = await fetchBrainSettings(), norm = cloneConfig(res.config);
      setData(res); setVersion(res.version); setFastKeyConfigured(Boolean(res.fast_key_configured)); setSavedConfig(norm);
      if (!preserveDraft) { setDraft(norm); setExtraArgsText(norm.extra_args.join("\n")); setCustomArgsText(norm.custom.args.join("\n")); }
    } catch (err) { setError(errMsg(err, tr().settings.brain.loadFailed)); }
    finally { setLoading(false); }
  }, []);

  useEffect(() => { void load(false); }, [load]);

  const engineDirty = useMemo(() => Boolean(draft && savedConfig && engineSlice(draft) !== engineSlice(savedConfig)), [draft, savedConfig]);
  const permDirty = useMemo(() => Boolean(draft && savedConfig && permSlice(draft) !== permSlice(savedConfig)), [draft, savedConfig]);
  const fastKeyPending = Boolean(fastKeyInput.trim() && (draft?.fast_brain?.provider ?? DEFAULT_FAST_BRAIN.provider) !== "ollama");
  const fastDirty = useMemo(() => Boolean((draft && savedConfig && fastSlice(draft) !== fastSlice(savedConfig)) || fastKeyPending), [draft, savedConfig, fastKeyPending]);
  const dirty = engineDirty || permDirty || fastDirty;

  const dirtyRef = useRef(false); dirtyRef.current = dirty;
  useEffect(() => { onDirtyChange(dirty); }, [dirty, onDirtyChange]);
  useEffect(() => brainConfigChanged.on((src) => { if (src !== "settings" && !dirtyRef.current) void load(false); }), [load]);

  const activeProvider = useMemo(() => (data && draft ? data.providers.find((p) => p.id === draft.provider) : undefined), [data, draft]);
  const updateDraft = (patch: Partial<BrainConfig>) => setDraft((p) => (p ? { ...p, ...patch } : p));
  const updateFast = (patch: Partial<FastBrainConfig>) => { if (!draft) return; updateDraft({ fast_brain: { ...(draft.fast_brain ?? DEFAULT_FAST_BRAIN), ...patch } }); setFastTestResult(null); };

  function handleReset() {
    if (!savedConfig) return;
    const norm = cloneConfig(savedConfig);
    setDraft(norm); setExtraArgsText(norm.extra_args.join("\n")); setCustomArgsText(norm.custom.args.join("\n"));
    setFastKeyInput(""); setTestResult(null); setFastTestResult(null);
  }

  async function flushPendingFastKey(fast: FastBrainConfig): Promise<boolean> {
    if (!fastKeyInput.trim() || fast.provider === "ollama") return true;
    setSavingKey(true);
    try {
      const res = await saveFastBrainKey({ keychain_service: fast.keychain_service, api_key: fastKeyInput.trim(), clear: false });
      setFastKeyConfigured(Boolean(res.key_configured));
      setFastKeyInput("");
      return true;
    } catch (err) {
      onToast(errMsg(err, tb.keyFailed));
      return false;
    } finally {
      setSavingKey(false);
    }
  }

  async function handleSave() {
    if (!draft) return;
    setSaving(true);
    try {
      const fastCfg = draft.fast_brain ?? DEFAULT_FAST_BRAIN;
      if (!(await flushPendingFastKey(fastCfg))) return;
      const clampedDraft: BrainConfig = {
        ...draft,
        timeout_seconds: Math.max(30, Math.min(1800, Math.round(draft.timeout_seconds || 300))),
        coalesce_window_seconds: Math.max(0, Math.min(3600, Math.round(draft.coalesce_window_seconds || 0))),
        fast_brain: {
          ...fastCfg,
          timeout_seconds: Math.max(10, Math.min(300, Math.round(fastCfg.timeout_seconds || 60))),
        },
      };
      const res = await saveBrainSettings({ config: clampedDraft, expected_version: version });
      if (res.ok && res.config) {
        const missingChatPerm = res.config.chat_permission_mode === undefined && clampedDraft.chat_permission_mode === "full_access";
        const norm = cloneConfig(res.config);
        setVersion(res.version ?? ""); setSavedConfig(norm); setDraft(norm);
        if (typeof res.fast_key_configured === "boolean") setFastKeyConfigured(res.fast_key_configured);
        setData((p) => (p ? { ...p, source: "file", version: res.version ?? p.version, config: norm, providers: res.providers ?? p.providers, fast_key_configured: res.fast_key_configured ?? p.fast_key_configured } : p));
        brainConfigChanged.emit("settings");
        onToast(missingChatPerm ? tb.chatPermMissing : tb.saved);
        onChanged();
      } else if (res.code === "conflict") { onToast(apiErrorText(res, tb.conflict)); await load(false); }
      else onToast(apiErrorText(res, tb.saveFailed));
    } catch (err) { onToast(errMsg(err, tb.saveFailed)); }
    finally { setSaving(false); }
  }

  async function runProbe(isFast: boolean) {
    if (!draft) return;
    const rawFast = draft.fast_brain ?? DEFAULT_FAST_BRAIN;
    const fast: FastBrainConfig = {
      ...rawFast,
      timeout_seconds: Math.max(10, Math.min(300, Math.round(rawFast.timeout_seconds || 60))),
    };
    const setBusy = isFast ? setFastTesting : setTesting, setRes = isFast ? setFastTestResult : setTestResult;
    setBusy(true); setRes(null);
    try {
      if (isFast && !(await flushPendingFastKey(fast))) return;
      const res = isFast ? await testFastBrain(fast) : await testBrainSettings(draft);
      setRes(res);
      if (isFast && res.ok && !rawFast.enabled) {
        updateFast({ enabled: true });
        onToast(tb.fastAutoEnabled);
      } else {
        onToast(res.ok ? tb.probeOk(isFast, res.duration_seconds) : (res.error || tb.probeFailed(isFast)));
      }
    } catch (err) {
      const msg = errMsg(err, tb.probeError(isFast));
      setRes({ ok: false, mode: isFast ? "fast_brain" : draft.mode, provider: isFast ? fast.provider : draft.provider, error: msg });
      onToast(msg);
    } finally { setBusy(false); }
  }

  function selectFastProvider(nextProvider: FastBrainProviderId) {
    if (!draft) return;
    const cur = draft.fast_brain ?? DEFAULT_FAST_BRAIN, specs = data?.schema.fast_providers?.length ? data.schema.fast_providers : FALLBACK_FAST_PROVIDERS;
    const oldSpec = specs.find((p) => p.id === cur.provider), nextSpec = specs.find((p) => p.id === nextProvider);
    updateFast({
      provider: nextProvider,
      base_url: !cur.base_url.trim() || cur.base_url === oldSpec?.default_base_url ? (nextSpec?.default_base_url ?? cur.base_url) : cur.base_url,
      model: !cur.model.trim() || cur.model === oldSpec?.default_model ? (nextSpec?.default_model ?? cur.model) : cur.model,
    });
  }

  async function handleSaveFastKey(clear = false) {
    if (!draft) return;
    const fast = draft.fast_brain ?? DEFAULT_FAST_BRAIN;
    if (!clear && !fastKeyInput.trim()) { onToast(tb.enterKey); return; }
    setSavingKey(true);
    try {
      const res = await saveFastBrainKey({ keychain_service: fast.keychain_service, api_key: clear ? undefined : fastKeyInput.trim(), clear });
      setFastKeyConfigured(Boolean(res.key_configured)); if (!clear) setFastKeyInput("");
      onToast(clear ? tb.keyCleared : tb.keySaved); onChanged();
    } catch (err) { onToast(errMsg(err, tb.keyFailed)); }
    finally { setSavingKey(false); }
  }

  if (loading && !data) {
    return (
      <div className="space-y-4">
        <Skeleton className="h-24 w-full rounded-xl" />
        <div className="grid grid-cols-2 gap-2.5 sm:grid-cols-5"><Skeleton className="h-16 rounded-xl" /><Skeleton className="h-16 rounded-xl" /><Skeleton className="h-16 rounded-xl" /><Skeleton className="h-16 rounded-xl" /><Skeleton className="h-16 rounded-xl" /></div>
        <Skeleton className="h-36 w-full rounded-xl" />
      </div>
    );
  }
  if (error || !data || !draft) {
    return (
      <div className="rounded-xl border border-rose-200 bg-rose-50/70 p-4 text-xs text-rose-700">
        <p className="font-medium">{error || tb.cantLoad}</p>
        <Button variant="secondary" size="xs" className="mt-2" onClick={() => void load(false)}>{tb.retry}</Button>
      </div>
    );
  }

  const modeOptions: { value: BrainMode; label: string }[] = data.schema.modes.map((m) => ({ value: m.id, label: tb.modes[m.id] ?? m.label }));
  const chatModes = data.schema.chat_permission_modes?.length ? data.schema.chat_permission_modes : fallbackChatModes();
  const activePermMode = data.schema.permission_modes.find((p) => p.id === draft.permission_mode) ?? data.schema.permission_modes[0];
  const activeChatMode = chatModes.find((c) => c.id === draft.chat_permission_mode) ?? chatModes[0];
  const installedCliCount = data.providers.filter((p) => p.id !== "custom" && p.installed).length;
  const totalCliCount = data.providers.filter((p) => p.id !== "custom").length;
  const isFullAccess = draft.chat_permission_mode === "full_access";
  const fast = draft.fast_brain ?? DEFAULT_FAST_BRAIN;
  const fastProviders = data.schema.fast_providers?.length ? data.schema.fast_providers : FALLBACK_FAST_PROVIDERS;
  const failedRunsCount = data.recent_runs.filter((r) => !r.ok).length;
  const visibleRuns = runsFilter === "failed" ? data.recent_runs.filter((r) => !r.ok) : data.recent_runs;

  const engineAdvancedSummary = [
    tb.timeoutSummary(draft.timeout_seconds),
    tb.coalesceSummary(draft.coalesce_window_seconds),
    draft.binary.trim() ? tb.customPath : null,
    draft.extra_args.length > 0 ? tb.extraArgsSummary(draft.extra_args.length) : null,
  ].filter(Boolean).join(" · ");

  const fastAdvancedSummary = [
    tb.timeoutSummary(fast.timeout_seconds),
    fast.keychain_service ? `${tb.keychainService}: ${fast.keychain_service}` : null,
    fast.env_var ? `Env: ${fast.env_var}` : null,
  ].filter(Boolean).join(" · ");

  const dirtyTargets: Array<{ label: string; tab: BrainPanelTab }> = [
    ...(engineDirty ? [{ label: tb.targetEngine, tab: "engine" as const }] : []),
    ...(permDirty ? [{ label: tb.targetPerm, tab: "engine" as const }] : []),
    ...(fastDirty ? [{ label: "Fast Brain", tab: "fast" as const }] : []),
  ];

  return (
    <div className="space-y-4">
      {/* Lightweight Top Bar */}
      <div className="flex flex-wrap items-center justify-between gap-2">
        <SegmentedControl
          size="md"
          value={tab}
          onChange={setTab}
          options={[
            {
              value: "engine",
              label: (
                <span className="inline-flex items-center gap-1.5">
                  {tb.tabEngine}
                  {(engineDirty || permDirty) && <span className="h-1.5 w-1.5 rounded-full bg-amber-500" aria-label={tb.unsavedChanges} />}
                </span>
              ),
            },
            {
              value: "fast",
              label: (
                <span className="inline-flex items-center gap-1.5">
                  Fast Brain
                  {fastDirty && <span className="h-1.5 w-1.5 rounded-full bg-amber-500" aria-label={tb.unsavedChanges} />}
                </span>
              ),
              count: fast.enabled ? <span className="text-emerald-600">{tb.on}</span> : tb.off,
            },
            {
              value: "runs",
              label: tb.tabRuns,
              count: failedRunsCount > 0 ? <span className="text-rose-600">{failedRunsCount}/{data.recent_runs.length}</span> : data.recent_runs.length,
            },
          ]}
        />

        <div className="flex items-center gap-2">
          {data.source === "legacy_webhook" && <Badge tone="neutral" className="rounded-full px-2">{tb.legacyWebhook}</Badge>}
          {data.running?.running && (
            <Badge tone="warn" className="rounded-full px-2">
              <Loader2 className="mr-1 h-3 w-3 animate-spin" />{tb.running(data.running.provider ?? "", data.running.domain ?? "")}
            </Badge>
          )}
          {tab === "engine" && (
            <Button variant="secondary" size="sm" disabled={testing || draft.mode === "disabled"} onClick={() => void runProbe(false)}>
              {testing ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <FlaskConical className="h-3.5 w-3.5 text-indigo-600" />}
              {testing ? tb.probing : tb.testConnection}
            </Button>
          )}
          {tab === "fast" && (
            <Button variant="secondary" size="sm" disabled={fastTesting} onClick={() => void runProbe(true)}>
              {fastTesting ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <FlaskConical className="h-3.5 w-3.5 text-amber-600" />}
              {fastTesting ? tb.fastTesting : tb.testFast}
            </Button>
          )}
          {tab === "runs" && (
            <Button variant="secondary" size="sm" disabled={loading} onClick={() => void load(true)}>
              <RefreshCw className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} />{tb.refreshRuns}
            </Button>
          )}
        </div>
      </div>

      {/* TAB 1: Main Engine & Permissions */}
      {tab === "engine" && (
        <div className="space-y-4">
          {testResult && <BrainProbeBanner result={testResult} okLabel={tb.engineOk} failLabel={tb.engineFail} onDismiss={() => setTestResult(null)} />}

          {/* Main Engine Card */}
          <section className="space-y-4 rounded-xl border border-stone-200/90 bg-white p-4">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <h4 className="text-sm font-semibold text-stone-900">{tb.mainEngine}</h4>
              <SegmentedControl value={draft.mode} onChange={(m) => { updateDraft({ mode: m }); setTestResult(null); }} options={modeOptions} />
            </div>

            {draft.mode === "local_cli" && (
              <>
                <div className="space-y-2 border-t border-stone-100 pt-3.5">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <span className="text-xs font-medium text-stone-700">{tb.modelAndEffort}</span>
                    <Tooltip content={tb.detectedCli(installedCliCount, totalCliCount)}>
                      <Button variant="ghost" size="xs" onClick={() => void load(true)}>
                        <RefreshCw className={`h-3 w-3 ${loading ? "animate-spin" : ""}`} />{tb.redetect}
                      </Button>
                    </Tooltip>
                  </div>

                  <BrainModelPicker
                    providers={data.providers}
                    providerId={draft.provider}
                    model={draft.model}
                    effort={draft.effort}
                    onChange={({ provider, model, effort }) => {
                      updateDraft({ mode: "local_cli", provider, model, effort });
                      setTestResult(null);
                    }}
                  />

                  {activeProvider && activeProvider.id !== "custom" && !activeProvider.installed && !draft.binary.trim() && !testResult?.ok && (
                    <div className="rounded-lg border border-amber-200/80 bg-amber-50/70 px-3 py-2 text-xs text-amber-800">
                      {tb.cliMissing(activeProvider.label)}
                    </div>
                  )}
                  {activeProvider && activeProvider.id !== "custom" && activeProvider.installed && !activeProvider.supports_mcp_auto && (
                    <p className="text-xs text-stone-500">{tb.mcpManual(activeProvider.label)}</p>
                  )}
                </div>

                {draft.provider === "custom" && (
                  <div className="space-y-2.5 rounded-lg border border-stone-200 bg-stone-50/70 p-3">
                    <div className="text-xs font-semibold text-stone-800">{tb.customTemplate}</div>
                    <Input size="sm" value={draft.custom.binary} onChange={(e) => updateDraft({ custom: { ...draft.custom, binary: e.target.value } })} placeholder={tb.customBinaryPlaceholder} className="font-mono" />
                    <Textarea rows={3} value={customArgsText} className="font-mono" placeholder={tb.customArgsPlaceholder}
                      onChange={(e) => { setCustomArgsText(e.target.value); updateDraft({ custom: { ...draft.custom, args: parseLines(e.target.value) } }); }} />
                    <div className="flex flex-wrap items-center gap-2 text-xs text-stone-600">
                      <span>{tb.promptVia}</span>
                      <SegmentedControl value={draft.custom.prompt_via} onChange={(v) => updateDraft({ custom: { ...draft.custom, prompt_via: v as "stdin" | "arg" } })} options={[{ value: "stdin", label: tb.promptStdin }, { value: "arg", label: tb.promptArg }]} />
                    </div>
                  </div>
                )}

                <CollapsibleSection
                  title={tb.advancedRun}
                  summary={engineAdvancedSummary}
                  open={showEngineAdvanced}
                  onToggle={() => setShowEngineAdvanced((v) => !v)}
                  className="bg-stone-50/40"
                >
                  <div className="space-y-3 p-3.5">
                    <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                      <LabeledField label={tb.timeoutField}>
                        <ClampedNumberInput min={30} max={1800} fallback={300} value={draft.timeout_seconds} className="font-mono" onCommit={(v) => updateDraft({ timeout_seconds: v })} />
                      </LabeledField>
                      <LabeledField label={tb.coalesceField}>
                        <ClampedNumberInput min={0} max={3600} fallback={0} value={draft.coalesce_window_seconds} className="font-mono" onCommit={(v) => updateDraft({ coalesce_window_seconds: v })} />
                      </LabeledField>
                    </div>
                    {draft.provider !== "custom" && (
                      <LabeledField label={tb.cliPath} hint={tb.cliPathHint}>
                        <Input size="sm" value={draft.binary} onChange={(e) => updateDraft({ binary: e.target.value })} placeholder={activeProvider?.binary_path || activeProvider?.default_binary || ""} className="font-mono" />
                      </LabeledField>
                    )}
                    <LabeledField label={tb.extraArgs} hint={tb.extraArgsHint}>
                      <Textarea rows={2} value={extraArgsText} className="font-mono" placeholder={"--max-budget-usd\n1.5"} onChange={(e) => { setExtraArgsText(e.target.value); updateDraft({ extra_args: parseLines(e.target.value) }); }} />
                    </LabeledField>
                  </div>
                </CollapsibleSection>
              </>
            )}

            {draft.mode === "webhook" && (
              <div className="space-y-3 border-t border-stone-100 pt-3">
                <div className="flex items-center gap-1.5 text-xs font-medium text-stone-700">
                  <Webhook className="h-3.5 w-3.5 text-stone-500" />
                  <span>{tb.webhookCreds}</span>
                  <Tooltip content={tb.webhookCredsTip}>
                    <span tabIndex={0} role="note" className="inline-flex text-stone-400 hover:text-stone-600"><Info className="h-3 w-3" aria-hidden /></span>
                  </Tooltip>
                </div>
                <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                  {([["keychain_service", tb.keychainService, "zeno-webhook-url"], ["env_var", tb.envVar, "ZENO_WEBHOOK_URL"]] as const).map(([k, label, ph]) => (
                    <LabeledField key={k} label={label}><Input size="sm" value={draft.webhook[k]} onChange={(e) => updateDraft({ webhook: { ...draft.webhook, [k]: e.target.value } })} placeholder={ph} className="font-mono" /></LabeledField>
                  ))}
                </div>
              </div>
            )}

            {draft.mode === "disabled" && (
              <div className="rounded-lg bg-stone-50 px-3 py-2 text-xs text-stone-500">
                {tb.disabledHint}
              </div>
            )}
          </section>

          {/* Unified Permissions Card */}
          <section className="space-y-3 rounded-xl border border-stone-200/90 bg-white p-4">
            <div className="flex items-center gap-1.5 text-sm font-semibold text-stone-900">
              {isFullAccess ? <ShieldAlert className="h-4 w-4 text-amber-600" /> : <ShieldCheck className="h-4 w-4 text-emerald-600" />}{tb.permBoundary}
            </div>

            {!data.schema.chat_permission_modes && (
              <div className="rounded-lg border border-amber-200/80 bg-amber-50/70 px-3 py-2 text-xs text-amber-800">
                {tb.chatPermUnsupported}
              </div>
            )}

            <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
              {/* Background Triage Permission */}
              <div className={`space-y-2 rounded-lg border border-stone-200/80 bg-stone-50/40 p-3 ${draft.mode !== "local_cli" ? "opacity-55" : ""}`}>
                <div className="flex items-center justify-between gap-2">
                  <span className="text-xs font-semibold text-stone-800">{tb.bgTriage}</span>
                  {draft.mode !== "local_cli" && <span className="text-2xs text-stone-400">{tb.localCliOnly}</span>}
                </div>
                <div className="grid grid-cols-2 gap-1.5">
                  {data.schema.permission_modes.map((pm) => {
                    const selected = draft.permission_mode === pm.id;
                    const label = tb.perm[pm.id]?.label ?? pm.label;
                    return (
                      <button
                        key={pm.id} type="button" disabled={draft.mode !== "local_cli"}
                        onClick={() => updateDraft({ permission_mode: pm.id as BrainPermissionMode })}
                        className={`flex cursor-pointer items-center justify-between gap-1.5 rounded-lg border px-2.5 py-2 text-left text-xs font-medium transition disabled:cursor-not-allowed ${
                          selected
                            ? "border-stone-900 bg-white text-stone-900 shadow-2xs ring-1 ring-stone-900/10"
                            : "border-stone-200/80 bg-white/60 text-stone-600 hover:border-stone-300 hover:text-stone-900"
                        }`}
                      >
                        <span className="truncate">{label}</span>
                        {selected && <Check className="h-3.5 w-3.5 shrink-0 text-stone-900" />}
                      </button>
                    );
                  })}
                </div>
                {activePermMode && (
                  <p className="text-xs leading-relaxed text-stone-500">
                    {tb.perm[activePermMode.id]?.hint ?? activePermMode.hint}
                  </p>
                )}
              </div>

              {/* Chat Permission */}
              <div className={`space-y-2 rounded-lg border p-3 ${isFullAccess ? "border-amber-200 bg-amber-50/35" : "border-stone-200/80 bg-stone-50/40"}`}>
                <div className="flex items-center justify-between gap-2">
                  <span className="text-xs font-semibold text-stone-800">{tb.askZenoChat}</span>
                </div>
                <div className="grid grid-cols-2 gap-1.5">
                  {chatModes.map((cm) => {
                    const selected = draft.chat_permission_mode === cm.id, isFull = cm.id === "full_access";
                    const label = tb.chatPerm[cm.id]?.label ?? cm.label;
                    return (
                      <button
                        key={cm.id} type="button" aria-pressed={selected}
                        onClick={() => updateDraft({ chat_permission_mode: cm.id })}
                        className={`flex cursor-pointer items-center justify-between gap-1.5 rounded-lg border px-2.5 py-2 text-left text-xs font-medium transition ${
                          selected
                            ? isFull
                              ? "border-amber-500/80 bg-amber-50 text-amber-900 shadow-2xs ring-1 ring-amber-500/30"
                              : "border-stone-900 bg-white text-stone-900 shadow-2xs ring-1 ring-stone-900/10"
                            : "border-stone-200/80 bg-white/60 text-stone-600 hover:border-stone-300 hover:text-stone-900"
                        }`}
                      >
                        <span className="truncate">{label}</span>
                        {selected && <Check className={`h-3.5 w-3.5 shrink-0 ${isFull ? "text-amber-700" : "text-stone-900"}`} />}
                      </button>
                    );
                  })}
                </div>
                {activeChatMode && (
                  <p className={`text-xs leading-relaxed ${isFullAccess ? "text-amber-900/90" : "text-stone-500"}`}>
                    {tb.chatPerm[activeChatMode.id]?.hint ?? activeChatMode.hint}
                  </p>
                )}
              </div>
            </div>
          </section>
        </div>
      )}

      {/* TAB 2: Fast Brain */}
      {tab === "fast" && (
        <div className="space-y-4">
          {fastTestResult && <BrainProbeBanner result={fastTestResult} okLabel={tb.fastOk} failLabel={tb.fastFail} onDismiss={() => setFastTestResult(null)} />}

          <section className="space-y-4 rounded-xl border border-stone-200/90 bg-white p-4">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div>
                <div className="flex items-center gap-1.5 text-sm font-semibold text-stone-900">
                  <Zap className="h-4 w-4 text-amber-500" />Fast Brain
                </div>
                <p className="mt-0.5 text-xs text-stone-500">{tb.fastDesc}</p>
              </div>
              <Switch checked={fast.enabled} onCheckedChange={(v) => updateFast({ enabled: v })} label={fast.enabled ? tb.enabled : tb.notEnabled} />
            </div>

            <div className={`space-y-3.5 border-t border-stone-100 pt-3.5 transition-opacity ${fast.enabled ? "" : "opacity-65"}`}>
              <div className="flex flex-wrap items-center gap-1.5 text-xs">
                <span className="text-stone-500">{tb.fastPresets}</span>
                {FAST_BRAIN_PRESETS.map((preset) => (
                  <button
                    key={preset.id}
                    type="button"
                    onClick={() => updateFast({ enabled: true, provider: preset.provider, base_url: preset.base_url, model: preset.model })}
                    className="cursor-pointer rounded-md border border-stone-200/90 bg-stone-50 px-2 py-0.5 text-xs font-medium text-stone-700 transition hover:border-indigo-300 hover:bg-indigo-50/70 hover:text-indigo-700"
                  >
                    {preset.label}
                  </button>
                ))}
              </div>
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <LabeledField label="API Provider">
                  <Select value={fast.provider} onValueChange={(v) => selectFastProvider(v as FastBrainProviderId)} options={fastProviders.map((p) => ({ value: p.id, label: (tb.fastProviders as Record<string, string>)[p.id] ?? p.label }))} triggerClassName="w-full" />
                </LabeledField>
                <LabeledField label="Model">
                  <Input size="sm" value={fast.model} onChange={(e) => updateFast({ model: e.target.value })} placeholder="gpt-4o-mini / claude-3-5-haiku-latest" className="font-mono" />
                </LabeledField>
              </div>

              <LabeledField label="Base URL">
                <Input size="sm" value={fast.base_url} onChange={(e) => updateFast({ base_url: e.target.value })} placeholder={tb.baseUrlPlaceholder} className="font-mono" />
              </LabeledField>

              {fast.provider !== "ollama" && (
                <div className="space-y-2 rounded-lg border border-stone-200/80 bg-stone-50/70 p-3">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-1.5 text-xs font-semibold text-stone-800">
                      <KeyRound className="h-3.5 w-3.5 text-stone-500" />
                      <span>API Key</span>
                      <Tooltip content={tb.keyTip}>
                        <span tabIndex={0} role="note" className="inline-flex text-stone-400 hover:text-stone-600"><Info className="h-3 w-3" aria-hidden /></span>
                      </Tooltip>
                    </div>
                    <Badge tone={fastKeyConfigured ? "success" : "neutral"}>{fastKeyConfigured ? tb.configured : tb.notConfigured}</Badge>
                  </div>
                  <div className="flex flex-wrap items-center gap-2">
                    <Input size="sm" type="password" value={fastKeyInput} onChange={(e) => setFastKeyInput(e.target.value)} placeholder={tb.newKeyPlaceholder} wrapperClassName="min-w-[200px] flex-1" className="font-mono" />
                    <Button variant="secondary" size="xs" loading={savingKey} disabled={!fastKeyInput.trim()} onClick={() => void handleSaveFastKey(false)}>{tb.save}</Button>
                    {fastKeyConfigured && <Button variant="ghost" size="xs" disabled={savingKey} onClick={() => void handleSaveFastKey(true)}>{tb.clear}</Button>}
                  </div>
                </div>
              )}

              <div className="pt-0.5">
                <Switch
                  checked={fast.fallback_on_deep_failure}
                  onCheckedChange={(v) => updateFast({ fallback_on_deep_failure: v })}
                  label={tb.fallbackOnFailure}
                />
              </div>
              <div className="pt-0.5">
                <Switch
                  checked={!!fast.allow_oneshot_fallback}
                  onCheckedChange={(v) => updateFast({ allow_oneshot_fallback: v })}
                  label={tb.oneshotFallback}
                />
                <p className="mt-1 text-xs text-stone-400">{tb.oneshotFallbackHint}</p>
              </div>

              <CollapsibleSection
                title={tb.advancedConn}
                summary={fastAdvancedSummary}
                open={showFastAdvanced}
                onToggle={() => setShowFastAdvanced((v) => !v)}
                className="bg-stone-50/40"
              >
                <div className="grid grid-cols-1 gap-3 p-3.5 sm:grid-cols-3">
                  <LabeledField label={tb.timeoutSecs}>
                    <ClampedNumberInput min={10} max={300} fallback={60} value={fast.timeout_seconds} onCommit={(v) => updateFast({ timeout_seconds: v })} className="font-mono" />
                  </LabeledField>
                  <LabeledField label={tb.keychainService}>
                    <Input size="sm" value={fast.keychain_service} onChange={(e) => updateFast({ keychain_service: e.target.value })} placeholder="zeno-fast-llm-api-key" className="font-mono" />
                  </LabeledField>
                  <LabeledField label={tb.backupEnvVar}>
                    <Input size="sm" value={fast.env_var} onChange={(e) => updateFast({ env_var: e.target.value })} placeholder="ZENO_FAST_LLM_API_KEY" className="font-mono" />
                  </LabeledField>
                </div>
              </CollapsibleSection>
            </div>
          </section>
        </div>
      )}

      {/* TAB 3: Recent Dispatch Runs */}
      {tab === "runs" && (
        <section className="overflow-hidden rounded-xl border border-stone-200/90 bg-white">
          <div className="flex flex-wrap items-center justify-between gap-2 border-b border-stone-100 bg-stone-50/50 px-4 py-2.5">
            <SegmentedControl
              value={runsFilter} onChange={setRunsFilter}
              options={[
                { value: "all", label: tb.runsAll, count: data.recent_runs.length },
                { value: "failed", label: tb.runsFailed, count: failedRunsCount },
              ]}
            />
          </div>
          {visibleRuns.length === 0 ? (
            <div className="px-4 py-10 text-center text-xs text-stone-400">
              {data.recent_runs.length === 0 ? tb.noRuns : tb.noFailedRuns}
            </div>
          ) : (
            <div className="divide-y divide-stone-100">
              {visibleRuns.map((r, i) => (
                <div key={`${r.event_id ?? r.at}-${i}`} className="flex items-start gap-2.5 px-4 py-2.5 text-xs hover:bg-stone-50/60">
                  <StatusDot ok={r.ok} error={!r.ok} className="mt-1.5" />
                  <div className="min-w-0 flex-1 space-y-0.5">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="font-mono text-xs text-stone-400">{formatSecTime(r.at)}</span>
                      <Badge tone="neutral" className="px-1.5 py-0.5 font-mono text-xs leading-4">{r.provider}{r.model ? `/${r.model}` : ""}</Badge>
                      <span className="rounded-md bg-stone-100 px-2 py-0.5 text-xs leading-4 text-stone-600">{r.domain}</span>
                      <span className="text-xs text-stone-400">{r.source}</span>
                      {typeof r.duration_seconds === "number" && (
                        <span className="ml-auto font-mono text-xs text-stone-400">{r.duration_seconds}s{r.num_turns ? tb.turns(r.num_turns) : ""}</span>
                      )}
                    </div>
                    {(r.error || r.summary) && (
                      <p className={`line-clamp-2 break-words text-xs leading-relaxed ${r.ok ? "text-stone-600" : "text-rose-600"}`}>
                        {r.error || r.summary}
                      </p>
                    )}
                  </div>
                </div>
              ))}
            </div>
          )}
        </section>
      )}

      {/* Sticky Save Bar */}
      {(dirty || data.source !== "file") && (
        <div className="sticky -bottom-4 z-10 -mx-4 -mb-4 border-t border-stone-200/90 bg-white/95 px-4 py-2.5 backdrop-blur sm:-bottom-5 sm:-mx-5 sm:-mb-5 sm:px-5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            {dirty ? (
              <span className="inline-flex flex-wrap items-center gap-1.5 text-xs font-medium text-amber-700">
                <StatusDot warn />
                <span>{tb.unsaved}</span>
                {dirtyTargets.map((item, idx) => (
                  <span key={item.label} className="inline-flex items-center gap-1.5">
                    {idx > 0 && <span className="text-amber-400">·</span>}
                    <button type="button" onClick={() => setTab(item.tab)} className="cursor-pointer underline decoration-amber-400/70 underline-offset-2 transition hover:text-amber-900">
                      {item.label}
                    </button>
                  </span>
                ))}
              </span>
            ) : (
              <span className="text-xs text-stone-500">{tb.usingDefault}</span>
            )}
            <div className="flex items-center gap-1.5">
              {dirty && <Button variant="secondary" size="sm" disabled={saving} onClick={handleReset}><RotateCcw className="h-3.5 w-3.5" />{tb.revert}</Button>}
              <Button variant="primary" size="sm" disabled={(!dirty && data.source === "file") || saving} loading={saving} onClick={() => void handleSave()}>
                {saving ? tb.saving : tb.saveConfig}
              </Button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
