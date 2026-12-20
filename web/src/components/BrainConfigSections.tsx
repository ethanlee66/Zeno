import { useCallback, useEffect, useMemo, useState } from "react";
import { ChevronDown, Info, KeyRound, PencilLine, X, Zap } from "lucide-react";
import { tr, useT } from "../i18n";
import type {
  BrainProviderId, BrainProviderInfo, BrainRunRecord, BrainTestResponse,
  FastBrainConfig, FastBrainProviderId,
} from "../types";
import { formatModelDisplay, getEffortDisplay, normalizeChatPermissionMode, ProviderIcon } from "./ask/engineDisplay";
import { CollapsibleSection, LabeledField, StatusDot, TestResultBanner } from "./FormBits";
import { EffortDot, ModelPickerPopover, type ModelPickerRow, type ModelPickerTab } from "./ModelPickerPopover";
import { Badge, Button, Input, PopoverTrigger, SegmentedControl, Select, Switch, Tooltip } from "./ui";

export { normalizeChatPermissionMode };
export type RunsFilter = "all" | "failed";

export const DEFAULT_FAST_BRAIN: FastBrainConfig = {
  enabled: false, provider: "openai_compatible", base_url: "", model: "",
  keychain_service: "zeno-fast-llm-api-key", env_var: "ZENO_FAST_LLM_API_KEY",
  timeout_seconds: 60, fallback_on_deep_failure: true, allow_oneshot_fallback: false,
};

export const FALLBACK_FAST_PROVIDERS: Array<{ id: FastBrainProviderId; label: string; default_base_url: string; default_model: string }> = [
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

const BRAIN_FAVORITES_KEY = "zeno.brain.favoriteModels";

const formatSecTime = (ts?: string) => {
  if (!ts) return "—";
  const m = ts.match(/(\d{2}-\d{2})[T ](\d{2}:\d{2}:\d{2})/);
  return m ? `${m[1]} ${m[2]}` : ts.slice(0, 19).replace("T", " ");
};

export function ClampedNumberInput({ value, min, max, fallback, onCommit, className }: {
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

export function BrainModelPicker({ providers, providerId, model, effort, onChange }: {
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
              className={`flex h-9 w-full cursor-pointer items-center justify-between gap-2 rounded-lg border bg-white px-3 text-left text-xs transition focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-stone-900/15 ${open ? "border-stone-900 ring-2 ring-stone-900/10" : "border-stone-200 hover:border-stone-300"}`}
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
            <div className="flex items-center justify-between gap-2 px-3 pt-1.5 pb-0.5 text-2xs font-medium text-stone-400">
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
              className="mt-1 flex h-8 w-full cursor-pointer items-center gap-2 rounded-md px-2 text-xs text-stone-500 transition hover:bg-stone-100 hover:text-stone-800"
            >
              <PencilLine className="h-3.5 w-3.5 shrink-0 text-stone-400" />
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
            <span>{tp.effortFooter(activeEffort?.label ?? null, activeEffort?.zh ?? "")}</span>
          ) : <span className="text-stone-400">{tp.noEffort}</span>
        }
        footerRight={effort ? (
          <button type="button" onClick={() => onChange({ provider: providerId, model, effort: "" })} className="shrink-0 cursor-pointer text-xs text-stone-500 transition hover:text-stone-900">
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

export function BrainProbeBanner({ result, okLabel, failLabel, onDismiss }: {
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
            {typeof result.duration_seconds === "number" && <span className="font-mono text-2xs tabular-nums opacity-75">{result.duration_seconds}s</span>}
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
        className="absolute top-2 right-2 rounded p-0.5 text-stone-400 transition hover:bg-stone-100 hover:text-stone-700"
      >
        <X className="h-3.5 w-3.5" />
      </button>
    </div>
  );
}

export function FastBrainSection({
  fast, fastProviders, fastTestResult, onDismissFastTest, fastKeyConfigured, fastKeyInput,
  onFastKeyInputChange, savingKey, onSaveFastKey, showFastAdvanced, onToggleFastAdvanced,
  fastAdvancedSummary, onUpdateFast, onSelectFastProvider,
}: {
  fast: FastBrainConfig;
  fastProviders: Array<{ id: FastBrainProviderId; label: string }>;
  fastTestResult: BrainTestResponse | null;
  onDismissFastTest: () => void;
  fastKeyConfigured: boolean;
  fastKeyInput: string;
  onFastKeyInputChange: (val: string) => void;
  savingKey: boolean;
  onSaveFastKey: (clear: boolean) => void;
  showFastAdvanced: boolean;
  onToggleFastAdvanced: () => void;
  fastAdvancedSummary: string;
  onUpdateFast: (patch: Partial<FastBrainConfig>) => void;
  onSelectFastProvider: (next: FastBrainProviderId) => void;
}) {
  const tb = useT().settings.brain;
  return (
    <div className="space-y-4">
      {fastTestResult && <BrainProbeBanner result={fastTestResult} okLabel={tb.fastOk} failLabel={tb.fastFail} onDismiss={onDismissFastTest} />}

      <section className="space-y-4 rounded-xl border border-stone-200/90 bg-white p-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <div className="flex items-center gap-1.5 text-sm font-semibold text-stone-900">
              <Zap className="h-4 w-4 text-amber-500" />Fast Brain
            </div>
            <p className="mt-0.5 text-xs text-stone-500">{tb.fastDesc}</p>
          </div>
          <Switch checked={fast.enabled} onCheckedChange={(v) => onUpdateFast({ enabled: v })} label={fast.enabled ? tb.enabled : tb.notEnabled} />
        </div>

        <div className={`space-y-3.5 border-t border-stone-100 pt-3.5 transition-opacity ${fast.enabled ? "" : "opacity-65"}`}>
          <div className="flex flex-wrap items-center gap-1.5 text-xs">
            <span className="text-stone-500">{tb.fastPresets}</span>
            {FAST_BRAIN_PRESETS.map((preset) => (
              <button
                key={preset.id}
                type="button"
                onClick={() => onUpdateFast({ enabled: true, provider: preset.provider, base_url: preset.base_url, model: preset.model })}
                className="cursor-pointer rounded-md border border-stone-200/90 bg-stone-50 px-2 py-0.5 text-xs font-medium text-stone-700 transition hover:border-indigo-300 hover:bg-indigo-50/70 hover:text-indigo-700"
              >
                {preset.label}
              </button>
            ))}
          </div>
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <LabeledField label="API Provider">
              <Select value={fast.provider} onValueChange={(v) => onSelectFastProvider(v as FastBrainProviderId)} options={fastProviders.map((p) => ({ value: p.id, label: (tb.fastProviders as Record<string, string>)[p.id] ?? p.label }))} triggerClassName="w-full" />
            </LabeledField>
            <LabeledField label="Model">
              <Input size="sm" value={fast.model} onChange={(e) => onUpdateFast({ model: e.target.value })} placeholder="gpt-4o-mini / claude-3-5-haiku-latest" className="font-mono" />
            </LabeledField>
          </div>

          <LabeledField label="Base URL">
            <Input size="sm" value={fast.base_url} onChange={(e) => onUpdateFast({ base_url: e.target.value })} placeholder={tb.baseUrlPlaceholder} className="font-mono" />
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
                <Input size="sm" type="password" value={fastKeyInput} onChange={(e) => onFastKeyInputChange(e.target.value)} placeholder={tb.newKeyPlaceholder} wrapperClassName="min-w-[200px] flex-1" className="font-mono" />
                <Button variant="secondary" size="xs" loading={savingKey} disabled={!fastKeyInput.trim()} onClick={() => onSaveFastKey(false)}>{tb.save}</Button>
                {fastKeyConfigured && <Button variant="ghost" size="xs" disabled={savingKey} onClick={() => onSaveFastKey(true)}>{tb.clear}</Button>}
              </div>
            </div>
          )}

          <div className="pt-0.5">
            <Switch
              checked={fast.fallback_on_deep_failure}
              onCheckedChange={(v) => onUpdateFast({ fallback_on_deep_failure: v })}
              label={tb.fallbackOnFailure}
            />
          </div>
          <div className="pt-0.5">
            <Switch
              checked={!!fast.allow_oneshot_fallback}
              onCheckedChange={(v) => onUpdateFast({ allow_oneshot_fallback: v })}
              label={tb.oneshotFallback}
            />
            <p className="mt-1 text-xs text-stone-400">{tb.oneshotFallbackHint}</p>
          </div>

          <CollapsibleSection
            title={tb.advancedConn}
            summary={fastAdvancedSummary}
            open={showFastAdvanced}
            onToggle={onToggleFastAdvanced}
            className="bg-stone-50/40"
          >
            <div className="grid grid-cols-1 gap-3 p-3.5 sm:grid-cols-3">
              <LabeledField label={tb.timeoutSecs}>
                <ClampedNumberInput min={10} max={300} fallback={60} value={fast.timeout_seconds} onCommit={(v) => onUpdateFast({ timeout_seconds: v })} className="font-mono" />
              </LabeledField>
              <LabeledField label={tb.keychainService}>
                <Input size="sm" value={fast.keychain_service} onChange={(e) => onUpdateFast({ keychain_service: e.target.value })} placeholder="zeno-fast-llm-api-key" className="font-mono" />
              </LabeledField>
              <LabeledField label={tb.backupEnvVar}>
                <Input size="sm" value={fast.env_var} onChange={(e) => onUpdateFast({ env_var: e.target.value })} placeholder="ZENO_FAST_LLM_API_KEY" className="font-mono" />
              </LabeledField>
            </div>
          </CollapsibleSection>
        </div>
      </section>
    </div>
  );
}

export function BrainRecentRunsSection({
  runs, visibleRuns, failedRunsCount, runsFilter, onFilterChange,
}: {
  runs: BrainRunRecord[];
  visibleRuns: BrainRunRecord[];
  failedRunsCount: number;
  runsFilter: RunsFilter;
  onFilterChange: (next: RunsFilter) => void;
}) {
  const tb = useT().settings.brain;
  return (
    <section className="overflow-hidden rounded-xl border border-stone-200/90 bg-white">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-stone-100 bg-stone-50/50 px-4 py-2.5">
        <SegmentedControl
          value={runsFilter}
          onChange={onFilterChange}
          options={[
            { value: "all", label: tb.runsAll, count: runs.length },
            { value: "failed", label: tb.runsFailed, count: failedRunsCount },
          ]}
        />
      </div>
      {visibleRuns.length === 0 ? (
        <div className="px-4 py-10 text-center text-xs text-stone-400">
          {runs.length === 0 ? tb.noRuns : tb.noFailedRuns}
        </div>
      ) : (
        <div className="divide-y divide-stone-100">
          {visibleRuns.map((r, i) => (
            <div key={`${r.event_id ?? r.at}-${i}`} className="flex items-start gap-2.5 px-4 py-2.5 text-xs hover:bg-stone-50/60">
              <StatusDot ok={r.ok} error={!r.ok} className="mt-1.5" />
              <div className="min-w-0 flex-1 space-y-0.5">
                <div className="flex flex-wrap items-center gap-1.5">
                  <span className="font-mono text-xs tabular-nums text-stone-400">{formatSecTime(r.at)}</span>
                  <Badge tone="neutral" className="px-1.5 py-0.5 font-mono text-xs leading-4">{r.provider}{r.model ? `/${r.model}` : ""}</Badge>
                  <span className="rounded-md bg-stone-100 px-2 py-0.5 text-xs leading-4 text-stone-600">{r.domain}</span>
                  <span className="text-xs text-stone-400">{r.source}</span>
                  {typeof r.duration_seconds === "number" && (
                    <span className="ml-auto font-mono text-xs tabular-nums text-stone-400">{r.duration_seconds}s{r.num_turns ? tb.turns(r.num_turns) : ""}</span>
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
  );
}
