import { useCallback, useEffect, useMemo, useState } from "react";
import { Check, ChevronDown, PencilLine, RotateCcw } from "lucide-react";
import { fetchRunnerModels } from "../api";
import { useT } from "../i18n";
import type { RunnerModelEntry, RunnerModelOptionDesc, RunnerModelsResponse, RunnerProviderOption } from "../types";
import { formatModelDisplay, getEffortDisplay, ProviderIcon } from "./ask/engineDisplay";
import { EffortDot, ModelPickerPopover, type ModelPickerRow, type ModelPickerTab } from "./ModelPickerPopover";
import { Input, PopoverTrigger, Tooltip } from "./ui";

const RUNNER_FAVORITES_KEY = "zeno.runner.favoriteModels";
let RUNNER_MODELS_CACHE: RunnerModelsResponse | null = null;
let RUNNER_MODELS_INFLIGHT: Promise<RunnerModelsResponse> | null = null;
const INVALIDATE_LISTENERS = new Set<() => void>();

/** Active runner's model list (plus task-type default previews), fetched once per page and shared by every picker. */
export function loadRunnerModelsCached(): Promise<RunnerModelsResponse> {
  if (RUNNER_MODELS_CACHE) return Promise.resolve(RUNNER_MODELS_CACHE);
  if (!RUNNER_MODELS_INFLIGHT) {
    RUNNER_MODELS_INFLIGHT = fetchRunnerModels().then((r) => (RUNNER_MODELS_CACHE = r)).finally(() => { RUNNER_MODELS_INFLIGHT = null; });
  }
  return RUNNER_MODELS_INFLIGHT;
}
export const cachedRunnerModels = () => RUNNER_MODELS_CACHE;
/** Subscribe to cache invalidation so mounted cards refresh runner defaults (models, permission mode) immediately. */
export function subscribeRunnerModelsInvalidated(fn: () => void): () => void {
  INVALIDATE_LISTENERS.add(fn);
  return () => { INVALIDATE_LISTENERS.delete(fn); };
}
/** Drop the cached list (the active runner, permission mode, or default models changed). */
export function invalidateRunnerModelsCache() {
  RUNNER_MODELS_CACHE = null;
  for (const fn of INVALIDATE_LISTENERS) fn();
}

export interface RunnerModelSelection {
  runnerId?: string;
  provider: string;
  model: string;
  optionId: string;
  optionValue: string;
}
export const EMPTY_RUNNER_SELECTION: RunnerModelSelection = { provider: "", model: "", optionId: "", optionValue: "" };
/** Picker value of a saved `provider` / `model` / `options` (the first option is the editable one). */
export const toRunnerSelection = (provider: string, model: string, options?: Record<string, string> | null): RunnerModelSelection => {
  const [optionId = "", optionValue = ""] = Object.entries(options ?? {})[0] ?? [];
  return { provider, model, optionId, optionValue };
};
/** Display label of a saved selection (`provider / model` ids when the active runner no longer lists it). */
export function runnerModelLabel(runnerModels: RunnerModelsResponse | null, provider: string, model: string): string {
  const prov = runnerModels?.providers.find((p) => p.id === provider);
  return prov?.models.find((m) => m.id === model)?.label ?? (provider ? `${provider} / ${model}` : model);
}
/** An extra choice above "follow runner default" (settings: a task type that follows the global default). */
export interface RunnerPickerInherit { label: string; summary?: string | null; active: boolean; onPick: () => void; }
export interface RunnerModelPickerProps {
  runnerModels: RunnerModelsResponse | null; value: RunnerModelSelection; onChange: (next: RunnerModelSelection) => void; disabled?: boolean;
  inherit?: RunnerPickerInherit; variant?: "field" | "inline";
}

function resolveDefaultOptionValue(def: RunnerModelsResponse["default"], optDesc: RunnerModelOptionDesc | null): string {
  if (!optDesc) return "";
  const explicit = def?.options?.[optDesc.id];
  if (explicit && optDesc.values.includes(explicit)) return explicit;
  const anyVal = def?.options ? Object.values(def.options).find((v) => optDesc.values.includes(v)) : undefined;
  return anyVal ?? (optDesc.default && optDesc.values.includes(optDesc.default) ? optDesc.default : "");
}

export function RunnerModelPicker({ runnerModels, value, onChange, disabled, inherit, variant = "field" }: RunnerModelPickerProps) {
  const t = useT();
  const tp = t.verify.picker;
  const te = t.ask.engine;
  const [open, setOpen] = useState(false);
  const [customMode, setCustomMode] = useState(false);

  const multiRunner = variant === "inline" && Boolean(runnerModels?.all_providers?.length);
  const providers = useMemo(() => {
    const raw = multiRunner ? (runnerModels?.all_providers ?? []) : (runnerModels?.providers ?? []);
    if (!multiRunner) return raw;
    const seen = new Set<string>();
    return raw.filter((p) => {
      const d = p.driver.trim().toLowerCase();
      const norm = d === "antigravity" ? "agy" : d === "claudeagent" ? "claude" : `${d}:${p.id}`;
      const key = norm === "agy" || norm === "claude" || d === "codex" || d === "opencode" ? (norm === `${d}:${p.id}` ? d : norm) : norm;
      if (seen.has(key)) return false;
      seen.add(key);
      return true;
    });
  }, [multiRunner, runnerModels]);
  const tabKeyOf = useCallback(
    (p: RunnerProviderOption) => (multiRunner && p.runner_id ? `${p.runner_id}::${p.id}` : p.id),
    [multiRunner],
  );

  const runnerDefault = runnerModels?.default ?? null;
  const noModel = !value.provider && !value.model && !value.runnerId && !customMode;
  const inheriting = Boolean(inherit?.active) && noModel;
  const isFollowingDefault = !inheriting && noModel;

  const providerByTab = useMemo(() => new Map(providers.map((p) => [tabKeyOf(p), p])), [providers, tabKeyOf]);
  const defaultProv = useMemo(() => {
    if (!runnerDefault?.provider) return null;
    return providers.find((p) => p.id === runnerDefault.provider && (!p.runner_id || p.runner_id === runnerModels?.runner_id))
      ?? providers.find((p) => p.id === runnerDefault.provider)
      ?? null;
  }, [providers, runnerDefault, runnerModels?.runner_id]);
  const defaultMod = defaultProv?.models.find((m) => m.id === runnerDefault?.model) ?? null;

  const activeProv = useMemo(() => {
    if (!value.provider && !value.runnerId) return null;
    return providers.find((p) =>
      p.id === value.provider && (!value.runnerId || !p.runner_id || p.runner_id === value.runnerId),
    ) ?? providers.find((p) => (value.runnerId && p.runner_id === value.runnerId) || p.id === value.provider)
      ?? null;
  }, [providers, value.provider, value.runnerId]);
  const activeMod = activeProv?.models.find((m) => m.id === value.model) ?? null;

  useEffect(() => { if (isFollowingDefault || activeMod || (value.provider && !value.model)) setCustomMode(false); }, [isFollowingDefault, activeMod, value.provider, value.model]);

  const effectiveProv = isFollowingDefault ? defaultProv : activeProv;
  const effectiveMod = isFollowingDefault ? defaultMod : activeMod;
  const effectiveOpt = effectiveMod?.option ?? (
    (customMode || (value.provider && !value.model))
      ? activeProv?.models.find((m) => m.option)?.option ?? null
      : null
  );

  const defaultOptVal = useMemo(() => resolveDefaultOptionValue(runnerDefault, defaultMod?.option ?? null), [runnerDefault, defaultMod]);
  const fallbackOptVal = isFollowingDefault ? defaultOptVal : effectiveOpt?.default && effectiveOpt.values.includes(effectiveOpt.default) ? effectiveOpt.default : "";
  const hasExplicitEffort = !isFollowingDefault && Boolean(value.optionValue && effectiveOpt?.values.includes(value.optionValue));
  const displayEffortVal = hasExplicitEffort ? value.optionValue : fallbackOptVal;

  const tabs = useMemo<ModelPickerTab[]>(() =>
    providers.map((p) => {
      const tk = tabKeyOf(p);
      const isActiveTab = !isFollowingDefault
        ? (activeProv ? tabKeyOf(activeProv) === tk : value.provider === p.id)
        : (defaultProv ? tabKeyOf(defaultProv) === tk : p.runner_id === runnerModels?.runner_id);
      return {
        id: tk,
        label: p.label,
        tooltip: tp.tabTip(p.label, p.models.length),
        engine: "local_cli",
        provider: p.driver,
        isCurrent: Boolean(isActiveTab),
      };
    }), [providers, tabKeyOf, isFollowingDefault, activeProv, value.provider, defaultProv, runnerModels?.runner_id, tp]);

  const rows = useMemo<ModelPickerRow<{ provider: RunnerProviderOption; model: RunnerModelEntry }>[]>(() =>
    providers.flatMap((provider) => {
      const tk = tabKeyOf(provider);
      const isBuiltinCli = Boolean(provider.runner_id && !provider.runner_id.startsWith("external:"));
      const baseRows = provider.models.map((model) => ({
        key: `${tk}:${model.id}`,
        tabId: tk,
        engine: "local_cli" as const,
        provider: provider.driver,
        label: model.label,
        title: model.id,
        providerTag: provider.label,
        isDefaultBadge: (!provider.runner_id || provider.runner_id === runnerModels?.runner_id)
          && runnerDefault?.provider === provider.id
          && runnerDefault?.model === model.id,
        searchText: [model.label, model.id, provider.label, provider.id, provider.driver].join(" ").toLowerCase(),
        data: { provider, model },
      }));
      if (multiRunner && isBuiltinCli) {
        const cliDefOpt = provider.models.find((m) => m.option)?.option ?? null;
        const cliDefModel: RunnerModelEntry = { id: "", label: te.cliDefaultModel, option: cliDefOpt };
        baseRows.push({
          key: `${tk}:`,
          tabId: tk,
          engine: "local_cli",
          provider: provider.driver,
          label: te.cliDefaultModel,
          title: te.cliDefaultModel,
          providerTag: provider.label,
          isDefaultBadge: false,
          searchText: [te.cliDefaultModel, provider.label, provider.driver, te.searchDefault].join(" ").toLowerCase(),
          data: { provider, model: cliDefModel },
        });
      }
      return baseRows;
    }), [providers, tabKeyOf, runnerModels?.runner_id, runnerDefault, multiRunner, te]);

  const pickRow = useCallback((row: ModelPickerRow<{ provider: RunnerProviderOption; model: RunnerModelEntry }>, closeAfter: boolean) => {
    const { provider, model } = row.data;
    const same = !isFollowingDefault
      && provider.id === value.provider
      && (!provider.runner_id || provider.runner_id === value.runnerId)
      && model.id === value.model;
    const nextOpt = model.option ?? null;
    const keep = !isFollowingDefault
      && provider.id === value.provider
      && Boolean(value.optionValue && nextOpt?.values.includes(value.optionValue));
    setCustomMode(false);
    onChange({
      ...(multiRunner && provider.runner_id ? { runnerId: provider.runner_id } : {}),
      provider: provider.id,
      model: model.id,
      optionId: nextOpt?.id ?? "",
      optionValue: keep ? value.optionValue : "",
    });
    if (closeAfter || same || !(nextOpt && nextOpt.values.length > 0)) setOpen(false);
  }, [isFollowingDefault, value.provider, value.runnerId, value.model, value.optionValue, multiRunner, onChange]);

  const handleEffortChange = useCallback((nextEffort: string) => {
    if (!effectiveOpt) return;
    const prov = isFollowingDefault ? (defaultProv?.id ?? providers[0]?.id) : value.provider;
    const rId = isFollowingDefault ? (defaultProv?.runner_id ?? providers[0]?.runner_id) : value.runnerId;
    const mod = isFollowingDefault ? (runnerDefault?.model ?? "") : value.model;
    if (prov) {
      onChange({
        ...(multiRunner && rId ? { runnerId: rId } : {}),
        provider: prov,
        model: mod,
        optionId: effectiveOpt.id,
        optionValue: nextEffort,
      });
    }
  }, [effectiveOpt, isFollowingDefault, defaultProv, providers, runnerDefault, value.provider, value.runnerId, value.model, multiRunner, onChange]);

  const fallbackProv = providers[0] ?? null;
  const triggerDriver = effectiveProv?.driver ?? (isFollowingDefault ? (runnerDefault?.provider || fallbackProv?.driver || runnerModels?.runner_id) : value.provider) ?? "";
  const triggerProvLabel = effectiveProv?.label ?? (isFollowingDefault ? (runnerDefault?.provider || fallbackProv?.label) : value.provider) ?? "";
  const triggerModelLabel = inheriting ? inherit?.summary || inherit?.label || tp.inherit
    : isFollowingDefault ? defaultMod?.label ?? runnerDefault?.model ?? tp.followDefault
    : customMode ? value.model.trim() || tp.customModelId : activeMod?.label ?? (value.model || tp.pickModel);
  const inlineProvShort = triggerDriver === "agy" || triggerDriver === "antigravity"
    ? "Antigravity"
    : triggerDriver === "claude" || triggerDriver === "claudeagent"
      ? "Claude"
      : triggerDriver === "codex"
        ? "Codex"
        : triggerDriver === "opencode"
          ? "OpenCode"
          : triggerDriver === "fast" || triggerDriver === "fast_brain"
            ? "Fast Brain"
            : triggerProvLabel;
  const inlineLabel = inheriting
    ? inherit?.summary || inherit?.label || tp.inherit
    : isFollowingDefault
      ? (defaultMod?.id || runnerDefault?.model
        ? formatModelDisplay(defaultMod?.id || runnerDefault?.model || "", triggerProvLabel).short
        : inlineProvShort ? te.providerDefault(inlineProvShort) : te.default)
      : customMode
        ? value.model.trim() || tp.customModelId
        : !value.model
          ? (inlineProvShort ? te.providerDefault(inlineProvShort) : te.default)
          : formatModelDisplay(activeMod?.id || value.model, triggerProvLabel).short;
  const activeEffort = displayEffortVal ? getEffortDisplay(displayEffortVal) : null;
  const inlineTooltip = [
    triggerProvLabel || inlineProvShort,
    isFollowingDefault
      ? (defaultMod?.label ?? runnerDefault?.model ?? te.cliDefaultModel)
      : (!value.model ? te.cliDefaultModel : (activeMod?.label ?? (value.model || tp.pickModel))),
    activeEffort ? te.effortLabel(activeEffort.label, activeEffort.zh) : null,
  ].filter(Boolean).join(" · ");
  const defaultSummary = runnerDefault?.provider && runnerDefault?.model
    ? [defaultProv?.label ?? runnerDefault.provider, defaultMod?.label ?? runnerDefault.model, defaultOptVal ? getEffortDisplay(defaultOptVal).label : null].filter(Boolean).join(" · ")
    : null;
  const showSlider = Boolean(effectiveOpt && effectiveOpt.values.length > 0);

  const selectedKey = !isFollowingDefault && activeProv
    ? `${tabKeyOf(activeProv)}:${value.model}`
    : !isFollowingDefault && value.provider && value.model
      ? `${value.provider}:${value.model}`
      : "";
  const preferredTab = activeProv
    ? tabKeyOf(activeProv)
    : defaultProv
      ? tabKeyOf(defaultProv)
      : providers[0]
        ? tabKeyOf(providers[0])
        : "";

  return (
    <div className={variant === "inline" ? "inline-flex items-center gap-1.5" : "space-y-1.5"}>
      <ModelPickerPopover
        open={open} onOpenChange={setOpen} favoritesKey={RUNNER_FAVORITES_KEY} tabs={tabs} rows={rows}
        preferredTabId={preferredTab}
        selectedRowKey={selectedKey}
        onPickRow={pickRow} align="start" side={variant === "inline" ? "top" : "bottom"} sideOffset={variant === "inline" ? 10 : 6}
        widthClass={variant === "inline" ? undefined : "w-[400px]"} splitMinHeightClass={variant === "inline" ? undefined : "min-h-[210px]"} listPaddingClass="py-1"
        railAriaLabel={tp.railAria} searchPlaceholder={tp.searchPlaceholder} searchAriaLabel={tp.searchAria} listAriaLabel={tp.listAria}
        emptySearchHint={tp.emptyHint}
        trigger={
          variant === "inline" ? (
            <Tooltip content={inlineTooltip} disabled={open}>
              <PopoverTrigger asChild>
                <button
                  type="button" disabled={disabled} aria-label={tp.triggerAria}
                  className={`inline-flex h-7 min-w-0 max-w-[240px] items-center gap-1.5 rounded-lg px-2 text-xs transition focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/25 disabled:cursor-default disabled:opacity-50 ${open ? "bg-pill-hover text-stone-900" : "text-stone-800 hover:bg-pill"}`}
                >
                  <ProviderIcon engine="local_cli" provider={triggerDriver} size={16} />
                  <span className="truncate font-normal tracking-[-0.01em]">{inlineLabel}</span>
                  {activeEffort && (
                    <span className="inline-flex shrink-0 items-center gap-1.5 text-stone-900">
                      <EffortDot dotColor={activeEffort.dotColor} glowColor={activeEffort.glowColor} />
                      <span className="font-normal tracking-[-0.01em]">{activeEffort.label}</span>
                    </span>
                  )}
                </button>
              </PopoverTrigger>
            </Tooltip>
          ) : (
            <PopoverTrigger asChild>
              <button
                type="button" disabled={disabled} aria-label={tp.triggerAria}
                className={`flex h-9 w-full items-center justify-between gap-2 rounded-lg border bg-white px-3 text-left text-xs transition focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/25 disabled:cursor-not-allowed disabled:opacity-50 ${open ? "border-brand/60 ring-2 ring-brand/15" : "border-stone-200 hover:border-stone-300"}`}
              >
                <span className="flex min-w-0 flex-1 items-center gap-2">
                  <ProviderIcon engine="local_cli" provider={triggerDriver} size={16} />
                  <span className="truncate text-sm font-medium text-stone-800" title={triggerModelLabel}>{triggerModelLabel}</span>
                  {noModel ? (
                    <span className="shrink-0 rounded-md bg-stone-100 px-1.5 py-0.5 text-xs font-medium leading-4 text-stone-500">{inheriting ? inherit?.label : tp.runnerDefault}</span>
                  ) : triggerProvLabel ? (
                    <span className="hidden shrink-0 rounded-md bg-stone-100 px-1.5 py-0.5 text-xs font-medium leading-4 text-stone-500 sm:inline">{triggerProvLabel}</span>
                  ) : null}
                </span>
                <span className="flex shrink-0 items-center gap-2">
                  {activeEffort && (
                    <Tooltip content={tp.effortTip(effectiveOpt?.label ?? tp.effort, activeEffort.label, activeEffort.zh, !hasExplicitEffort)}>
                      <span className="inline-flex items-center gap-1.5 rounded-md border border-stone-200/80 bg-stone-50/90 px-2 py-0.5 text-xs font-medium text-stone-700">
                        <EffortDot dotColor={activeEffort.dotColor} glowColor={activeEffort.glowColor} /><span>{activeEffort.label}</span>
                      </span>
                    </Tooltip>
                  )}
                  <ChevronDown className={`h-3.5 w-3.5 shrink-0 text-stone-400 transition-transform duration-150 ${open ? "rotate-180 text-stone-600" : ""}`} />
                </span>
              </button>
            </PopoverTrigger>
          )
        }
        topBar={
          <div className="border-b border-border-subtle px-2.5 py-1.5">
            {inherit && (
              <button
                type="button" onClick={() => { setCustomMode(false); inherit.onPick(); setOpen(false); }}
                className={`flex w-full items-center justify-between gap-2 rounded-lg px-2 py-1.5 text-left transition ${inheriting ? "bg-pill-hover text-stone-900" : "text-stone-600 hover:bg-pill hover:text-stone-900"}`}
              >
                <span className="flex min-w-0 items-center gap-2">
                  <RotateCcw className="h-3.5 w-3.5 shrink-0 text-stone-500" />
                  <span className="shrink-0 text-xs font-medium">{inherit.label}</span>
                  {inherit.summary && <span className="truncate text-xs text-stone-500" title={inherit.summary}>{inherit.summary}</span>}
                </span>
                {inheriting && <Check className="h-3.5 w-3.5 shrink-0 text-stone-600" strokeWidth={2} />}
              </button>
            )}
            <button
              type="button" onClick={() => { setCustomMode(false); onChange(EMPTY_RUNNER_SELECTION); setOpen(false); }}
              className={`flex w-full items-center justify-between gap-2 rounded-lg px-2 py-1.5 text-left transition ${isFollowingDefault ? "bg-pill-hover text-stone-900" : "text-stone-600 hover:bg-pill hover:text-stone-900"}`}
            >
              <span className="flex min-w-0 items-center gap-2">
                <RotateCcw className="h-3.5 w-3.5 shrink-0 text-stone-500" />
                <span className="shrink-0 text-xs font-medium">{tp.followDefault}</span>
                {defaultSummary && <span className="truncate text-xs text-stone-500" title={defaultSummary}>{defaultSummary}</span>}
              </span>
              {isFollowingDefault && <Check className="h-3.5 w-3.5 shrink-0 text-stone-600" strokeWidth={2} />}
            </button>
          </div>
        }
        renderTabHeader={(id) => { const p = providerByTab.get(id); return p ? <div className="flex items-center justify-between px-3 pt-1.5 pb-0.5 text-2xs font-medium text-stone-400"><span>{p.label}</span><span>{tp.modelCount(p.models.length)}</span></div> : null; }}
        renderListFooter={(id) => {
          const p = providerByTab.get(id);
          if (!p) return null;
          return (
            <button
              type="button"
              onClick={() => {
                const fb = p.models.find((m) => m.option)?.option ?? null;
                setCustomMode(true);
                onChange({
                  ...(multiRunner && p.runner_id ? { runnerId: p.runner_id } : {}),
                  provider: p.id,
                  model: value.provider === p.id ? value.model : "",
                  optionId: fb?.id ?? "",
                  optionValue: "",
                });
                setOpen(false);
              }}
              className="mt-1 flex h-[32px] w-full items-center gap-2 rounded-[7px] px-2 text-xs text-stone-500 transition hover:bg-pill hover:text-stone-800"
            >
              <PencilLine className="h-3.5 w-3.5 shrink-0 text-stone-400" /><span>{tp.customFor(p.label)}</span>
            </button>
          );
        }}
        effort={showSlider && effectiveOpt ? { efforts: effectiveOpt.values, value: displayEffortVal, onChange: handleEffortChange, disabled } : null}
        footerLeft={
          showSlider && effectiveOpt ? (
            <span>
              {effectiveOpt.label}{activeEffort ? tp.effortSuffix(activeEffort.label, activeEffort.zh) : ""}
              {!hasExplicitEffort && fallbackOptVal ? (isFollowingDefault ? tp.runnerDefaultSuffix : tp.modelDefaultSuffix) : ""}
            </span>
          ) : <span className="text-stone-400">{tp.noEffort}</span>
        }
        footerRight={hasExplicitEffort ? <button type="button" onClick={() => onChange({ ...(value.runnerId ? { runnerId: value.runnerId } : {}), provider: value.provider, model: value.model, optionId: effectiveOpt?.id ?? "", optionValue: "" })} className="shrink-0 text-xs text-stone-500 transition hover:text-stone-900">{tp.resetDefault}</button> : undefined}
      />

      {customMode && value.provider && (
        <div className="flex items-center gap-1.5">
          <Input size="sm" type="text" value={value.model} disabled={disabled} onChange={(e) => onChange({ ...value, model: e.target.value })} placeholder={tp.slugPlaceholder} className="w-36 bg-white font-mono" />
          <button
            type="button" disabled={disabled}
            onClick={() => { setCustomMode(false); if (!value.model.trim()) onChange(EMPTY_RUNNER_SELECTION); }}
            className="shrink-0 rounded-md border border-stone-200 bg-white px-2 py-1 text-xs text-stone-600 transition hover:bg-stone-50 hover:text-stone-900"
          >{tp.done}</button>
        </div>
      )}
    </div>
  );
}
