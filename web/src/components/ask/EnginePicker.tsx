import { useCallback, useMemo, useState } from "react";
import { Check, ChevronRight, Shield, ShieldAlert, ShieldCheck, Zap } from "lucide-react";
import { useT } from "../../i18n";
import type { ChatEngineOption, ChatEnginePref, ChatEngines, ChatPermissionMode } from "../../types";
import { EffortDot, ModelPickerPopover, type ModelPickerRow, type ModelPickerTab } from "../ModelPickerPopover";
import { Popover, PopoverContent, PopoverTrigger, Tooltip } from "../ui";
import { formatModelDisplay, formatTriggerLabel, getAccessBoundary, getEffortDisplay, ProviderIcon } from "./engineDisplay";
import { effortAllowed, findEngineOption } from "./useAskZeno";

const FAVORITES_KEY = "zeno.ask.favoriteModels";
const PERMISSION_MODES: ChatPermissionMode[] = ["sandbox", "review", "full_access"];
const optKey = (o: Pick<ChatEngineOption, "engine" | "provider">) => `${o.engine}:${o.provider}`;
const providerTag = (o: ChatEngineOption) =>
  o.provider === "agy" ? "Agy" : o.provider === "claude" ? "Claude" : o.provider === "codex" ? "Codex" : o.provider === "opencode" ? "OpenCode" : o.label;

export interface EnginePickerProps {
  engines: ChatEngines | null; value: ChatEnginePref | null; onChange: (next: ChatEnginePref) => void;
  onOpen?: () => void; disabled?: boolean; align?: "start" | "end";
  chatPermissionMode?: ChatPermissionMode; savingPermissionMode?: boolean;
  onSelectPermissionMode?: (next: ChatPermissionMode) => void; onOpenBrainSettings?: () => void;
}

export function EnginePicker({
  engines, value, onChange, onOpen, disabled, align = "start",
  chatPermissionMode, savingPermissionMode, onSelectPermissionMode, onOpenBrainSettings,
}: EnginePickerProps) {
  const askT = useT().ask, t = askT.engine, tp = askT.chatPermission;
  const [open, setOpen] = useState(false);
  const [permOpen, setPermOpen] = useState(false);

  const current = useMemo(() => findEngineOption(engines, value), [engines, value]);
  const currentOptionKey = current ? optKey(current) : value ? optKey(value) : "";

  const tabs = useMemo<ModelPickerTab[]>(() =>
    (engines?.options ?? []).map((o) => {
      const id = optKey(o);
      return { id, label: o.label, tooltip: o.label, engine: o.engine, provider: o.provider, isCurrent: id === currentOptionKey };
    }), [engines, currentOptionKey]);

  const rows = useMemo<ModelPickerRow<{ opt: ChatEngineOption; model: string }>[]>(() =>
    (engines?.options ?? []).flatMap((opt) => {
      const tabId = optKey(opt);
      const list = opt.models.map((model) => ({ model, label: formatModelDisplay(model, opt.label).display, isDefault: false }));
      if (opt.engine === "local_cli") list.push({ model: "", label: t.cliDefaultModel, isDefault: true });
      return list.map(({ model, label, isDefault }) => ({
        key: `${tabId}:${model}`, tabId, engine: opt.engine, provider: opt.provider, label, title: model || label,
        providerTag: providerTag(opt),
        searchText: [label, model, opt.label, opt.provider, isDefault ? t.searchDefault : ""].join(" ").toLowerCase(),
        data: { opt, model },
      }));
    }), [engines, t]);

  const pickRow = useCallback((row: ModelPickerRow<{ opt: ChatEngineOption; model: string }>, closeAfter: boolean) => {
    if (!value) return;
    const { opt, model } = row.data;
    const sameProvider = opt.engine === value.engine && opt.provider === value.provider;
    const canEffort = effortAllowed(opt, model);
    onChange({ engine: opt.engine, provider: opt.provider, model, effort: sameProvider && value.effort && canEffort ? value.effort : "" });
    if (closeAfter || (sameProvider && model === value.model) || !canEffort) setOpen(false);
  }, [value, onChange]);

  if (!engines) return null;
  if (engines.options.length === 0) {
    if (!onOpenBrainSettings) return null;
    return (
      <Tooltip content={t.noEngineTip}>
        <button
          type="button"
          onClick={onOpenBrainSettings}
          className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-amber-200/90 bg-amber-50 px-2.5 py-1 text-xs font-medium text-amber-800 transition hover:bg-amber-100/80"
        >
          <Zap className="h-3.5 w-3.5 text-amber-600" aria-hidden="true" />
          <span>{t.noEngineBtn}</span>
        </button>
      </Tooltip>
    );
  }
  if (!value) return null;

  const showEffort = current ? effortAllowed(current, value.model) : false;
  const activeEffort = showEffort && value.effort ? getEffortDisplay(value.effort) : null;
  const effectivePermissionMode = chatPermissionMode ?? engines.chat_permission_mode ?? "full_access";
  const isLocalCli = current?.engine === "local_cli";
  const isFullAccess = isLocalCli && effectivePermissionMode === "full_access";
  const accessInfo = getAccessBoundary(current, effectivePermissionMode);
  const tooltipSummary = [
    current?.label ?? value.provider,
    formatModelDisplay(value.model, current?.label).display,
    activeEffort ? t.effortLabel(activeEffort.label, activeEffort.zh) : showEffort ? t.defaultEffort : null,
    isLocalCli ? accessInfo.shortLabel : null,
  ].filter(Boolean).join(" · ");

  const AccessIcon = accessInfo.tone === "full_access"
    ? ShieldAlert
    : accessInfo.tone === "approval" || accessInfo.tone === "sandbox"
      ? ShieldCheck
      : accessInfo.tone === "fast"
        ? Zap
        : Shield;
  const accessIconCls = accessInfo.tone === "full_access"
    ? "text-amber-600"
    : accessInfo.tone === "sandbox"
      ? "text-emerald-600"
      : accessInfo.tone === "fast"
        ? "text-amber-500"
        : "text-stone-500";

  const footerLeft = showEffort && value.effort ? (
    <Tooltip content={t.clearEffortTip}>
      <button type="button" onClick={() => onChange({ ...value, effort: "" })} className="text-xs text-stone-400 opacity-0 transition hover:text-stone-700 group-hover/footer:opacity-100 focus-visible:opacity-100">
        {t.resetDefault}
      </button>
    </Tooltip>
  ) : showEffort ? (
    <span className="text-xs text-stone-400">{t.cliDefaultEffort}</span>
  ) : isLocalCli && current.efforts.length > 0 ? (
    <span className="text-xs text-stone-400">{current.effort_needs_model && !value.model ? t.needsModel : t.builtInEffort}</span>
  ) : null;

  return (
    <ModelPickerPopover
      open={open}
      onOpenChange={(next) => { setOpen(next); setPermOpen(false); if (next) onOpen?.(); }}
      align={align}
      favoritesKey={FAVORITES_KEY} tabs={tabs} rows={rows} preferredTabId={currentOptionKey} selectedRowKey={`${optKey(value)}:${value.model}`}
      onPickRow={pickRow} railAriaLabel={t.rail} searchPlaceholder={t.searchPlaceholder} searchAriaLabel={t.searchAria}
      listAriaLabel={t.listAria} emptySearchHint={t.emptySearch}
      trigger={
        <Tooltip content={tooltipSummary} disabled={open}>
          <PopoverTrigger asChild>
            <button
              type="button" disabled={disabled} aria-label={t.pickAria}
              className={`inline-flex h-7 min-w-0 max-w-[240px] items-center gap-1.5 rounded-lg px-2 text-sub transition disabled:cursor-default disabled:opacity-50 ${open ? "bg-pill-hover text-stone-900" : "text-stone-800 hover:bg-pill"}`}
            >
              <ProviderIcon engine={value.engine} provider={value.provider} size={16} />
              <span className="truncate font-normal tracking-[-0.01em]">{formatTriggerLabel(current, value.model)}</span>
              {activeEffort && (
                <span className="inline-flex shrink-0 items-center gap-1.5 text-stone-900">
                  <EffortDot dotColor={activeEffort.dotColor} glowColor={activeEffort.glowColor} />
                  <span className="font-normal tracking-[-0.01em]">{activeEffort.label}</span>
                </span>
              )}
              {isFullAccess && <ShieldAlert className="h-3.5 w-3.5 shrink-0 text-amber-600" aria-hidden="true" />}
            </button>
          </PopoverTrigger>
        </Tooltip>
      }
      effort={showEffort && current ? { efforts: current.efforts, value: value.effort, onChange: (effort) => onChange({ ...value, effort }), disabled } : null}
      footerLeft={footerLeft}
      footerRight={
        <Popover open={permOpen} onOpenChange={setPermOpen}>
          <Tooltip content={accessInfo.detail} side="top" align="end" disabled={permOpen}>
            <PopoverTrigger asChild>
              <button
                type="button"
                aria-expanded={permOpen}
                className={`inline-flex shrink-0 items-center gap-1.5 rounded-md px-1.5 py-0.5 text-xs transition ${
                  permOpen
                    ? accessInfo.tone === "full_access"
                      ? "bg-amber-500/12 font-medium text-amber-900"
                      : "bg-pill-hover font-normal text-stone-900"
                    : accessInfo.tone === "full_access"
                      ? "font-medium text-amber-700 hover:bg-amber-500/10 hover:text-amber-900"
                      : "font-normal text-stone-600 hover:bg-pill hover:text-stone-900"
                }`}
              >
                <AccessIcon className={`h-[15px] w-[15px] ${accessIconCls}`} />
                <span>{accessInfo.shortLabel}</span>
                <ChevronRight className={`h-3.5 w-3.5 transition-transform duration-150 ${accessInfo.tone === "full_access" ? "text-amber-600/75" : "text-stone-400"} ${permOpen ? "translate-x-0.5" : ""}`} />
              </button>
            </PopoverTrigger>
          </Tooltip>
          <PopoverContent
            side="right"
            align="end"
            sideOffset={14}
            className={`z-[70] max-w-[calc(100vw-24px)] rounded-xl border border-border-default bg-white text-stone-900 shadow-xl ${
              isLocalCli && onSelectPermissionMode ? "w-[224px] space-y-0.5 p-1.5" : "w-[232px] space-y-1 p-2.5"
            }`}
          >
            {isLocalCli && onSelectPermissionMode ? (
              PERMISSION_MODES.map((modeId) => {
                const selected = effectivePermissionMode === modeId;
                const isFullOpt = modeId === "full_access";
                const isSandboxOpt = modeId === "sandbox";
                const ItemIcon = isFullOpt ? ShieldAlert : isSandboxOpt || value.provider === "claude" ? ShieldCheck : Shield;
                const label = tp.modes[modeId].label;
                const hint = isFullOpt
                  ? tp.modes.full_access.short
                  : isSandboxOpt
                    ? tp.modes.sandbox.short
                    : value.provider === "claude"
                      ? tp.modes.review.short
                      : tp.modes.review.shortReadonly;
                return (
                  <button
                    key={modeId}
                    type="button"
                    disabled={savingPermissionMode}
                    aria-pressed={selected}
                    onClick={() => {
                      setPermOpen(false);
                      if (selected) return;
                      if (isFullOpt) setOpen(false);
                      onSelectPermissionMode(modeId);
                    }}
                    className={`flex w-full items-center gap-2 rounded-[8px] px-2 py-1.5 text-left transition disabled:cursor-default disabled:opacity-60 ${
                      selected
                        ? isFullOpt
                          ? "bg-amber-500/12 text-amber-900"
                          : "bg-pill-hover text-stone-900"
                        : "text-stone-700 hover:bg-pill"
                    }`}
                  >
                    <ItemIcon className={`h-4 w-4 shrink-0 ${isFullOpt ? "text-amber-600" : isSandboxOpt ? "text-emerald-600" : "text-stone-500"}`} />
                    <div className="min-w-0 flex-1">
                      <div className="truncate text-sub font-medium leading-5">{label}</div>
                      <div className="truncate text-xs leading-4 text-stone-500">{hint}</div>
                    </div>
                    {selected && <Check className={`h-3.5 w-3.5 shrink-0 ${isFullOpt ? "text-amber-700" : "text-stone-700"}`} />}
                  </button>
                );
              })
            ) : (
              <>
                <div className="flex items-center gap-1.5 text-xs font-medium text-stone-900">
                  <AccessIcon className={`h-3.5 w-3.5 shrink-0 ${accessIconCls}`} />
                  <span>{accessInfo.shortLabel}</span>
                </div>
                <p className="text-xs leading-relaxed text-stone-500">{accessInfo.detail}</p>
                {isLocalCli && onOpenBrainSettings && (
                  <button
                    type="button"
                    onClick={() => { setPermOpen(false); setOpen(false); onOpenBrainSettings(); }}
                    className="text-xs font-medium text-stone-700 underline decoration-stone-300 underline-offset-2 transition hover:text-stone-950"
                  >
                    {t.adjustPermission}
                  </button>
                )}
              </>
            )}
          </PopoverContent>
        </Popover>
      }
    />
  );
}
