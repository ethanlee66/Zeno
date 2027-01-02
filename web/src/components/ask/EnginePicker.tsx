import { useMemo, useState } from "react";
import { Check, ChevronRight, Shield, ShieldAlert, ShieldCheck, Zap } from "lucide-react";
import { useT } from "../../i18n";
import type { ChatEnginePref, ChatEngines, ChatPermissionMode, RunnerProviderOption } from "../../types";
import { RunnerModelPicker } from "../RunnerModelPicker";
import { Popover, PopoverContent, PopoverTrigger, Tooltip } from "../ui";
import { getAccessBoundary } from "./engineDisplay";
import { isExternal, prefToSelection, selectionToPref } from "./enginePref";

const PERMISSION_MODES: ChatPermissionMode[] = ["sandbox", "review", "full_access"];

export interface EnginePickerProps {
  engines: ChatEngines | null;
  /** null = follow the default. */
  value: ChatEnginePref | null; onChange: (next: ChatEnginePref | null) => void;
  onOpen?: () => void; disabled?: boolean;
  chatPermissionMode?: ChatPermissionMode; savingPermissionMode?: boolean;
  onSelectPermissionMode?: (next: ChatPermissionMode) => void; onOpenBrainSettings?: () => void;
  /** Only the engine and the model: nothing about the chat permission. */
  hidePermission?: boolean;
}

/** Ask Zeno's engine choice: the shared runner / model picker plus the chat permission menu. */
export function EnginePicker({
  engines, value, onChange, onOpen, disabled,
  chatPermissionMode, savingPermissionMode, onSelectPermissionMode, onOpenBrainSettings, hidePermission = false,
}: EnginePickerProps) {
  const t = useT().ask.engine;
  const catalog = engines?.catalog ?? null;
  const selection = useMemo(() => prefToSelection(value, catalog), [value, catalog]);
  const defaultSelection = useMemo(() => (engines?.default ? prefToSelection(engines.default, catalog) : null), [engines?.default, catalog]);

  if (!engines) return null;
  if (!engines.default) {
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

  const effective = value ?? engines.default;
  const runnerLabel = (id: string) => catalog?.runners?.find((r) => r.id === id)?.label ?? id;
  const providerNote = (p: RunnerProviderOption) => (p.runner_id && isExternal(p.runner_id) ? t.cannotDispatch(runnerLabel(p.runner_id)) : null);
  const mode = chatPermissionMode ?? engines.chat_permission_mode ?? "full_access";
  const engine = {
    ...effective,
    label: runnerLabel(effective.provider),
  };
  const showPermission = !hidePermission && effective.engine === "local_cli";

  return (
    <RunnerModelPicker
      variant="inline" listedOnly
      runnerModels={catalog} value={selection} defaultSelection={defaultSelection}
      onChange={(next) => onChange(selectionToPref(next, engines))}
      onOpen={onOpen} disabled={disabled} providerNote={providerNote}
      triggerExtra={showPermission && mode === "full_access" ? <ShieldAlert className="h-3.5 w-3.5 shrink-0 text-amber-600" aria-hidden="true" /> : null}
      tooltipExtra={showPermission ? getAccessBoundary(engine, mode).shortLabel : null}
      footerExtra={hidePermission ? undefined : (close) => (
        <ChatPermissionMenu
          engine={engine} mode={mode} saving={savingPermissionMode}
          onSelect={onSelectPermissionMode} onOpenBrainSettings={onOpenBrainSettings} onClosePicker={close}
        />
      )}
    />
  );
}

function ChatPermissionMenu({ engine, mode: effectivePermissionMode, saving, onSelect, onOpenBrainSettings, onClosePicker }: {
  engine: { engine: string; provider: string; label: string }; mode: ChatPermissionMode; saving?: boolean;
  onSelect?: (next: ChatPermissionMode) => void; onOpenBrainSettings?: () => void; onClosePicker: () => void;
}) {
  const { engine: t, chatPermission: tp } = useT().ask;
  const [open, setOpen] = useState(false);
  const isLocalCli = engine.engine === "local_cli";
  const accessInfo = getAccessBoundary(engine, effectivePermissionMode);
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

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <Tooltip content={accessInfo.detail} side="top" align="end" disabled={open}>
        <PopoverTrigger asChild>
          <button
            type="button"
            aria-expanded={open}
            className={`inline-flex shrink-0 items-center gap-1.5 rounded-md px-1.5 py-0.5 text-xs transition ${
              open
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
            <ChevronRight className={`h-3.5 w-3.5 transition-transform duration-150 ${accessInfo.tone === "full_access" ? "text-amber-600/75" : "text-stone-400"} ${open ? "translate-x-0.5" : ""}`} />
          </button>
        </PopoverTrigger>
      </Tooltip>
      <PopoverContent
        side="right"
        align="end"
        sideOffset={14}
        className={`z-[70] max-w-[calc(100vw-24px)] rounded-xl border border-border-default bg-white text-stone-900 shadow-xl ${
          isLocalCli && onSelect ? "w-[224px] space-y-0.5 p-1.5" : "w-[232px] space-y-1 p-2.5"
        }`}
      >
        {isLocalCli && onSelect ? (
          PERMISSION_MODES.map((modeId) => {
            const selected = effectivePermissionMode === modeId;
            const isFullOpt = modeId === "full_access";
            const isSandboxOpt = modeId === "sandbox";
            const ItemIcon = isFullOpt ? ShieldAlert : isSandboxOpt || engine.provider === "claude" ? ShieldCheck : Shield;
            const label = tp.modes[modeId].label;
            const hint = isFullOpt
              ? tp.modes.full_access.short
              : isSandboxOpt
                ? tp.modes.sandbox.short
                : engine.provider === "claude"
                  ? tp.modes.review.short
                  : tp.modes.review.shortReadonly;
            return (
              <button
                key={modeId}
                type="button"
                disabled={saving}
                aria-pressed={selected}
                onClick={() => {
                  setOpen(false);
                  if (selected) return;
                  if (isFullOpt) onClosePicker();
                  onSelect(modeId);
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
                onClick={() => { setOpen(false); onClosePicker(); onOpenBrainSettings(); }}
                className="text-xs font-medium text-stone-700 underline decoration-stone-300 underline-offset-2 transition hover:text-stone-950"
              >
                {t.adjustPermission}
              </button>
            )}
          </>
        )}
      </PopoverContent>
    </Popover>
  );
}
