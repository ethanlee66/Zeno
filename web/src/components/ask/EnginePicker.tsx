import { useCallback, useMemo, useState } from "react";
import { ChevronUp, Shield, ShieldAlert, ShieldCheck, Zap } from "lucide-react";
import { useT } from "../../i18n";
import type { ChatEngineOption, ChatEnginePref, ChatEngines, ChatPermissionMode } from "../../types";
import { EffortDot, ModelPickerPopover, type ModelPickerRow, type ModelPickerTab } from "../ModelPickerPopover";
import { PopoverTrigger, Tooltip } from "../ui";
import { formatModelDisplay, formatTriggerLabel, getAccessBoundary, getEffortDisplay, ProviderIcon } from "./engineDisplay";
import { effortAllowed, findEngineOption } from "./useAskZeno";

const FAVORITES_KEY = "zeno.ask.favoriteModels";
const optKey = (o: Pick<ChatEngineOption, "engine" | "provider">) => `${o.engine}:${o.provider}`;
const providerTag = (o: ChatEngineOption) => (o.provider === "agy" ? "Agy" : o.provider === "claude" ? "Claude" : o.label);

export interface EnginePickerProps {
  engines: ChatEngines | null; value: ChatEnginePref | null; onChange: (next: ChatEnginePref) => void;
  onOpen?: () => void; disabled?: boolean; chatPermissionMode?: ChatPermissionMode; onOpenBrainSettings?: () => void;
}

export function EnginePicker({ engines, value, onChange, onOpen, disabled, chatPermissionMode, onOpenBrainSettings }: EnginePickerProps) {
  const t = useT().ask.engine;
  const [open, setOpen] = useState(false);
  const [accessInfoOpen, setAccessInfoOpen] = useState(false);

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

  if (!engines || engines.options.length === 0 || !value) return null;

  const showEffort = current ? effortAllowed(current, value.model) : false;
  const activeEffort = showEffort && value.effort ? getEffortDisplay(value.effort) : null;
  const accessInfo = getAccessBoundary(current, chatPermissionMode ?? engines.chat_permission_mode ?? "review");
  const tooltipSummary = [
    current?.label ?? value.provider,
    formatModelDisplay(value.model, current?.label).display,
    activeEffort ? t.effortLabel(activeEffort.label, activeEffort.zh) : showEffort ? t.defaultEffort : null,
    current?.engine === "local_cli" ? accessInfo.shortLabel : null,
  ].filter(Boolean).join(" · ");

  const AccessIcon = accessInfo.tone === "full_access" ? ShieldAlert : accessInfo.tone === "approval" ? ShieldCheck : accessInfo.tone === "fast" ? Zap : Shield;
  const accessIconCls = accessInfo.tone === "full_access" ? "text-amber-600" : accessInfo.tone === "fast" ? "text-amber-500" : "text-zinc-500";

  const footerLeft = showEffort && value.effort ? (
    <Tooltip content={t.clearEffortTip}>
      <button type="button" onClick={() => onChange({ ...value, effort: "" })} className="text-xs text-zinc-400 opacity-0 transition hover:text-zinc-700 group-hover/footer:opacity-100 focus-visible:opacity-100">
        {t.resetDefault}
      </button>
    </Tooltip>
  ) : showEffort ? (
    <span className="text-xs text-zinc-400">{t.cliDefaultEffort}</span>
  ) : current?.engine === "local_cli" && current.efforts.length > 0 ? (
    <span className="text-xs text-zinc-400">{current.effort_needs_model && !value.model ? t.needsModel : t.builtInEffort}</span>
  ) : null;

  return (
    <ModelPickerPopover
      open={open}
      onOpenChange={(next) => { setOpen(next); if (next) { setAccessInfoOpen(false); onOpen?.(); } }}
      favoritesKey={FAVORITES_KEY} tabs={tabs} rows={rows} preferredTabId={currentOptionKey} selectedRowKey={`${optKey(value)}:${value.model}`}
      onPickRow={pickRow} railAriaLabel={t.rail} searchPlaceholder={t.searchPlaceholder} searchAriaLabel={t.searchAria}
      listAriaLabel={t.listAria} emptySearchHint={t.emptySearch}
      trigger={
        <Tooltip content={tooltipSummary} disabled={open}>
          <PopoverTrigger asChild>
            <button
              type="button" disabled={disabled} aria-label={t.pickAria}
              className={`inline-flex h-[30px] min-w-0 max-w-[240px] items-center gap-1.5 rounded-[8px] px-2.5 text-xs transition disabled:cursor-default disabled:opacity-50 ${open ? "bg-[#dce5f0] text-[#18181b]" : "text-[#27272a] hover:bg-black/[0.055]"}`}
            >
              <ProviderIcon engine={value.engine} provider={value.provider} size={16} />
              <span className="truncate font-normal tracking-[-0.01em]">{formatTriggerLabel(current, value.model)}</span>
              {activeEffort && (
                <span className="inline-flex shrink-0 items-center gap-1.5 text-[#18181b]">
                  <EffortDot dotColor={activeEffort.dotColor} glowColor={activeEffort.glowColor} />
                  <span className="font-normal tracking-[-0.01em]">{activeEffort.label}</span>
                </span>
              )}
            </button>
          </PopoverTrigger>
        </Tooltip>
      }
      effort={showEffort && current ? { efforts: current.efforts, value: value.effort, onChange: (effort) => onChange({ ...value, effort }), disabled } : null}
      footerLeft={footerLeft}
      footerRight={
        <Tooltip content={accessInfo.detail} side="top" align="end" disabled={accessInfoOpen}>
          <button
            type="button" onClick={() => setAccessInfoOpen((v) => !v)} aria-expanded={accessInfoOpen}
            className={`inline-flex shrink-0 items-center gap-1.5 rounded-md px-1.5 py-0.5 text-xs transition hover:bg-black/[0.05] ${accessInfo.tone === "full_access" ? "font-medium text-amber-700 hover:text-amber-900" : "font-normal text-zinc-600 hover:text-zinc-900"}`}
          >
            <AccessIcon className={`h-[15px] w-[15px] ${accessIconCls}`} />
            <span>{accessInfo.shortLabel}</span>
            <ChevronUp className={`h-3.5 w-3.5 transition-transform duration-150 ${accessInfo.tone === "full_access" ? "text-amber-600/75" : "text-zinc-400"} ${accessInfoOpen ? "rotate-180" : ""}`} />
          </button>
        </Tooltip>
      }
      footerExtra={
        accessInfoOpen ? (
          <div className="space-y-1.5 border-t border-black/[0.07] bg-black/[0.025] px-3.5 py-2 text-xs leading-relaxed text-zinc-500">
            <p>{accessInfo.detail}</p>
            {current?.engine === "local_cli" && onOpenBrainSettings && (
              <button type="button" onClick={() => { setOpen(false); onOpenBrainSettings(); }} className="font-medium text-zinc-700 underline decoration-zinc-300 underline-offset-2 transition hover:text-zinc-950">
                {t.adjustPermission}
              </button>
            )}
          </div>
        ) : undefined
      }
    />
  );
}
