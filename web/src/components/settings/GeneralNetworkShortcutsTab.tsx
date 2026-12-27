import { useEffect, useMemo, useState } from "react";
import { Globe, Keyboard, Plus, RefreshCw, RotateCcw, Save, X } from "lucide-react";
import { fetchRuntimeSettings, saveRuntimeSettings } from "../../api";
import { useT } from "../../i18n";
import type {
  RuntimeSettingsConfig, RuntimeSettingsResponse,
  ZenoDesktopInfo, ZenoDesktopSettingsPatch,
} from "../../types";
import { errMsg } from "../../utils/common";
import { getShortcutItems, isMacPlatform, isWindowsPlatform, useSingleKeyShortcuts } from "../../utils/shortcuts";
import type { ToastFn } from "../../utils/useTodoActions";
import { Badge, Button, Input, Kbd, Skeleton, Switch } from "../ui";
import { useDictationOffered } from "../voice/voiceStore";
import { SettingRow, SettingSection } from "./SettingRow";

const DEFAULT_SHORTCUT = "CommandOrControl+Shift+J";
const COMMON_TIMEZONES = [
  "Asia/Shanghai",
  "Asia/Tokyo",
  "Asia/Singapore",
  "Europe/London",
  "America/New_York",
  "America/Los_Angeles",
  "UTC",
] as const;

const EMPTY_RUNTIME: RuntimeSettingsConfig = {
  http_proxy: "",
  home_timezone: "",
  display_timezone: "",
  extra_path: [],
};

function formatAcceleratorTokens(raw: string, isMac: boolean): string[] {
  const parts = raw.split("+").map((p) => p.trim()).filter(Boolean);
  return parts.map((p) => {
    const low = p.toLowerCase();
    if (low === "commandorcontrol" || low === "cmdorctrl") return isMac ? "⌘" : "Ctrl";
    if (low === "command" || low === "cmd" || low === "super") return isMac ? "⌘" : "Win";
    if (low === "control" || low === "ctrl") return isMac ? "⌃" : "Ctrl";
    if (low === "alt" || low === "option") return isMac ? "⌥" : "Alt";
    if (low === "shift") return isMac ? "⇧" : "Shift";
    if (low === "space") return "Space";
    return p.length === 1 ? p.toUpperCase() : p;
  });
}

function eventToAccelerator(e: KeyboardEvent): string | null {
  const ignored = new Set(["Control", "Shift", "Alt", "Meta", "CapsLock", "Tab"]);
  if (ignored.has(e.key)) return null;

  let mainKey: string | null = null;
  if (/^Key[A-Z]$/.test(e.code)) mainKey = e.code.slice(3);
  else if (/^Digit[0-9]$/.test(e.code)) mainKey = e.code.slice(5);
  else if (/^F([1-9]|1[0-2])$/.test(e.code)) mainKey = e.code;
  else {
    const codeMap: Record<string, string> = {
      Space: "Space", ArrowUp: "Up", ArrowDown: "Down", ArrowLeft: "Left", ArrowRight: "Right",
      Slash: "/", Comma: ",", Period: ".", Minus: "-", Equal: "=",
      BracketLeft: "[", BracketRight: "]", Backquote: "`",
    };
    mainKey = codeMap[e.code] ?? null;
  }
  if (!mainKey) return null;

  const mods: string[] = [];
  if (e.metaKey && e.ctrlKey) {
    mods.push("Command", "Control");
  } else if (e.metaKey || e.ctrlKey) {
    mods.push("CommandOrControl");
  }
  if (e.altKey) mods.push("Alt");
  if (e.shiftKey) mods.push("Shift");

  if (!e.metaKey && !e.ctrlKey && !e.altKey) return null;
  return [...mods, mainKey].join("+");
}

export interface GeneralNetworkShortcutsTabProps {
  desktopInfo: ZenoDesktopInfo | null;
  onPatchDesktop: (patch: ZenoDesktopSettingsPatch) => Promise<boolean>;
  onToast: ToastFn;
  onDirtyChange?: (dirty: boolean) => void;
}

export function GeneralNetworkShortcutsTab({
  desktopInfo, onPatchDesktop, onToast, onDirtyChange,
}: GeneralNetworkShortcutsTabProps) {
  const t = useT();
  const tn = t.settings.general.network;
  const tsk = t.settings.general.shortcuts;
  const isMac = isMacPlatform(desktopInfo?.platform);
  const [singleKeyShortcuts, setSingleKeyShortcuts] = useSingleKeyShortcuts();
  const hasDictation = useDictationOffered();
  const shortcutItems = useMemo(() => getShortcutItems(isMac, singleKeyShortcuts, hasDictation), [isMac, singleKeyShortcuts, hasDictation]);

  const [loading, setLoading] = useState(true);
  const [loadErr, setLoadErr] = useState<string | null>(null);
  const [saved, setSaved] = useState<RuntimeSettingsConfig>(EMPTY_RUNTIME);
  const [draft, setDraft] = useState<RuntimeSettingsConfig>(EMPTY_RUNTIME);
  const [effective, setEffective] = useState<RuntimeSettingsResponse["effective"] | null>(null);
  const [newPath, setNewPath] = useState("");
  const [saving, setSaving] = useState(false);

  const [recording, setRecording] = useState(false);
  const [savingShortcut, setSavingShortcut] = useState(false);

  const dirty = useMemo(() => JSON.stringify(saved) !== JSON.stringify(draft), [saved, draft]);

  useEffect(() => { onDirtyChange?.(dirty); }, [dirty, onDirtyChange]);

  async function loadRuntime() {
    setLoading(true);
    setLoadErr(null);
    try {
      const res = await fetchRuntimeSettings();
      const cfg: RuntimeSettingsConfig = {
        http_proxy: res.config.http_proxy ?? "",
        home_timezone: res.config.home_timezone ?? "",
        display_timezone: res.config.display_timezone ?? "",
        extra_path: Array.isArray(res.config.extra_path) ? res.config.extra_path : [],
      };
      setSaved(cfg);
      setDraft(cfg);
      setEffective(res.effective);
    } catch (err) {
      setLoadErr(errMsg(err, tn.loadFailed));
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => { void loadRuntime(); }, []);

  useEffect(() => {
    if (!recording) return;
    function onKeyDown(e: KeyboardEvent) {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape" && !e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey) {
        setRecording(false);
        return;
      }
      const modifierOnly = e.key === "Control" || e.key === "Shift" || e.key === "Alt" || e.key === "Meta";
      if (modifierOnly) return;
      const combo = eventToAccelerator(e);
      if (!combo) {
        onToast(tsk.invalidCombo, { tone: "error" });
        return;
      }
      setRecording(false);
      setSavingShortcut(true);
      void onPatchDesktop({ shortcut: combo }).then((ok) => {
        if (ok) onToast(tsk.saved(formatAcceleratorTokens(combo, isMac).join(isMac ? "" : "+")));
        else onToast(tsk.saveFailed, { tone: "error" });
      }).finally(() => setSavingShortcut(false));
    }
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [recording, onPatchDesktop, onToast, tsk, isMac]);

  function addExtraPath() {
    const trimmed = newPath.trim();
    if (!trimmed) return;
    if (!draft.extra_path.includes(trimmed)) {
      setDraft((cur) => ({ ...cur, extra_path: [...cur.extra_path, trimmed] }));
    }
    setNewPath("");
  }

  function removeExtraPath(path: string) {
    setDraft((cur) => ({ ...cur, extra_path: cur.extra_path.filter((item) => item !== path) }));
  }

  async function handleSaveRuntime() {
    setSaving(true);
    try {
      const pending = newPath.trim();
      const extra_path = pending && !draft.extra_path.includes(pending)
        ? [...draft.extra_path, pending]
        : draft.extra_path;
      const res = await saveRuntimeSettings({
        http_proxy: draft.http_proxy.trim(),
        home_timezone: draft.home_timezone.trim(),
        display_timezone: draft.display_timezone.trim(),
        extra_path,
      });
      setNewPath("");
      setSaved(res.config);
      setDraft(res.config);
      setEffective(res.effective);
      onToast(tn.saved);
    } catch (err) {
      onToast(errMsg(err, tn.saveFailed), { tone: "error" });
    } finally {
      setSaving(false);
    }
  }

  const activeShortcut = desktopInfo?.shortcut || DEFAULT_SHORTCUT;
  const activeTokens = formatAcceleratorTokens(activeShortcut, isMac);

  const proxyBadge = !saved.http_proxy
    ? { tone: "neutral" as const, text: tn.proxyUnset }
    : effective?.proxy_reachable
      ? { tone: "success" as const, text: tn.proxyReachable }
      : { tone: "warn" as const, text: tn.proxyUnreachable };

  return (
    <div className="space-y-6">
      {/* Runtime Network & Timezones */}
      <SettingSection icon={<Globe className="h-4 w-4" />} title={tn.title} subtitle={tn.subtitle}>
        {loading ? (
          <div className="space-y-3 rounded-xl border border-border-default bg-white p-4">
            <Skeleton className="h-9 w-full rounded-lg" />
            <Skeleton className="h-9 w-full rounded-lg" />
            <Skeleton className="h-9 w-2/3 rounded-lg" />
          </div>
        ) : loadErr ? (
          <div className="flex items-center justify-between gap-3 rounded-xl border border-rose-200 bg-rose-50 px-4 py-3 text-xs text-rose-700">
            <span>{loadErr}</span>
            <Button variant="secondary" size="xs" onClick={() => void loadRuntime()}>
              <RefreshCw className="h-3.5 w-3.5" />
              {tn.reload}
            </Button>
          </div>
        ) : (
          <div className="divide-y divide-border-subtle rounded-xl border border-border-default bg-white px-4 py-3.5">
            {/* HTTP Proxy */}
            <div className="space-y-2 pb-3.5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="space-y-0.5">
                  <div className="text-sm font-medium text-stone-900">{tn.proxyLabel}</div>
                  <p className="text-xs leading-relaxed text-stone-500">{tn.proxyHint}</p>
                </div>
                <Badge tone={proxyBadge.tone} className="rounded-full px-2">{proxyBadge.text}</Badge>
              </div>
              <Input
                value={draft.http_proxy}
                onChange={(e) => setDraft((cur) => ({ ...cur, http_proxy: e.target.value }))}
                placeholder={tn.proxyPlaceholder}
                className="font-mono"
                aria-label={tn.proxyLabel}
              />
            </div>

            {/* Home & Display Timezones */}
            <div className="space-y-3 py-3.5">
              <div className="grid gap-3 sm:grid-cols-2">
                <div className="space-y-1.5">
                  <div className="flex items-center justify-between gap-2">
                    <label className="text-sm font-medium text-stone-900">{tn.homeTzLabel}</label>
                    {effective?.home_offset && (
                      <Badge tone="neutral" className="font-mono">{tn.effectiveOffset(effective.home_offset)}</Badge>
                    )}
                  </div>
                  <Input
                    value={draft.home_timezone}
                    onChange={(e) => setDraft((cur) => ({ ...cur, home_timezone: e.target.value }))}
                    placeholder={tn.tzPlaceholder}
                    className="font-mono"
                    aria-label={tn.homeTzLabel}
                  />
                  <p className="text-xs leading-relaxed text-stone-500">{tn.homeTzHint}</p>
                </div>

                <div className="space-y-1.5">
                  <div className="flex items-center justify-between gap-2">
                    <label className="text-sm font-medium text-stone-900">{tn.displayTzLabel}</label>
                    {effective?.display_offset && (
                      <Badge tone="neutral" className="font-mono">{tn.effectiveOffset(effective.display_offset)}</Badge>
                    )}
                  </div>
                  <Input
                    value={draft.display_timezone}
                    onChange={(e) => setDraft((cur) => ({ ...cur, display_timezone: e.target.value }))}
                    placeholder={tn.tzPlaceholder}
                    className="font-mono"
                    aria-label={tn.displayTzLabel}
                  />
                  <p className="text-xs leading-relaxed text-stone-500">{tn.displayTzHint}</p>
                </div>
              </div>

              <div className="flex flex-wrap items-center gap-1.5">
                <span className="text-xs text-stone-400">{tn.tzPresetsLabel}:</span>
                {COMMON_TIMEZONES.map((tz) => (
                  <button
                    key={tz}
                    type="button"
                    onClick={() => setDraft((cur) => ({ ...cur, home_timezone: tz }))}
                    className={`rounded-md border px-2 py-0.5 font-mono text-2xs transition ${
                      draft.home_timezone === tz
                        ? "border-brand bg-brand-tint text-brand-ink"
                        : "border-border-default bg-subtle text-stone-600 hover:border-border-strong hover:text-stone-900"
                    }`}
                  >
                    {tz}
                  </button>
                ))}
              </div>
            </div>

            {/* Extra PATH */}
            <div className="space-y-2.5 py-3.5 last:pb-0">
              <div className="space-y-0.5">
                <div className="text-sm font-medium text-stone-900">{tn.extraPathLabel}</div>
                <p className="text-xs leading-relaxed text-stone-500">{tn.extraPathHint}</p>
              </div>
              <div className="flex items-center gap-2">
                <Input
                  value={newPath}
                  onChange={(e) => setNewPath(e.target.value)}
                  onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); addExtraPath(); } }}
                  placeholder={tn.extraPathPlaceholder(isWindowsPlatform(desktopInfo?.platform))}
                  className="flex-1 font-mono"
                  aria-label={tn.extraPathLabel}
                />
                <Button variant="secondary" size="sm" disabled={!newPath.trim()} onClick={addExtraPath}>
                  <Plus className="h-3.5 w-3.5" />
                  {tn.addPath}
                </Button>
              </div>
              {draft.extra_path.length > 0 ? (
                <div className="flex flex-wrap gap-1.5">
                  {draft.extra_path.map((item) => (
                    <span
                      key={item}
                      className="inline-flex items-center gap-1.5 rounded-lg border border-border-default bg-subtle px-2.5 py-1 font-mono text-xs text-stone-700"
                    >
                      <span className="max-w-[260px] truncate" title={item}>{item}</span>
                      <button
                        type="button"
                        aria-label={`${tn.removePath} ${item}`}
                        onClick={() => removeExtraPath(item)}
                        className="rounded text-stone-400 transition hover:text-stone-900"
                      >
                        <X className="h-3 w-3" />
                      </button>
                    </span>
                  ))}
                </div>
              ) : (
                <p className="text-xs text-stone-400">{tn.extraPathEmpty}</p>
              )}
            </div>

            {dirty && (
              <div className="flex items-center justify-end gap-2 pt-3.5">
                <Button variant="ghost" size="sm" disabled={saving} onClick={() => { setDraft(saved); setNewPath(""); }}>
                  <RotateCcw className="h-3.5 w-3.5" />
                  {tn.revert}
                </Button>
                <Button variant="primary" size="sm" loading={saving} onClick={() => void handleSaveRuntime()}>
                  <Save className="h-3.5 w-3.5" />
                  {saving ? tn.saving : tn.save}
                </Button>
              </div>
            )}
          </div>
        )}
      </SettingSection>

      {/* Keyboard Shortcuts */}
      <SettingSection icon={<Keyboard className="h-4 w-4" />} title={tsk.title}>
        <div className="divide-y divide-border-subtle rounded-xl border border-border-default bg-white px-4 py-3.5">
          <SettingRow
            label={tsk.globalLabel}
            hint={desktopInfo ? (recording ? tsk.recordingHint : tsk.globalHint) : tsk.globalUnavailableHint}
          >
            <div className="flex flex-wrap items-center gap-2">
              <div className="inline-flex items-center gap-1">
                {activeTokens.map((tok, idx) => <Kbd key={`${tok}-${idx}`}>{tok}</Kbd>)}
              </div>
              {desktopInfo && (
                <>
                  {recording ? (
                    <Button variant="primary" size="sm" onClick={() => setRecording(false)}>
                      {tsk.recording} ({tsk.cancelRecord})
                    </Button>
                  ) : (
                    <Button
                      variant="secondary"
                      size="sm"
                      loading={savingShortcut}
                      onClick={() => setRecording(true)}
                    >
                      {tsk.record}
                    </Button>
                  )}
                  {activeShortcut !== DEFAULT_SHORTCUT && !recording && (
                    <Button
                      variant="ghost"
                      size="sm"
                      disabled={savingShortcut}
                      onClick={() => {
                        setSavingShortcut(true);
                        void onPatchDesktop({ shortcut: DEFAULT_SHORTCUT }).then((ok) => {
                          if (ok) onToast(tsk.saved(formatAcceleratorTokens(DEFAULT_SHORTCUT, isMac).join(isMac ? "" : "+")));
                          else onToast(tsk.saveFailed, { tone: "error" });
                        }).finally(() => setSavingShortcut(false));
                      }}
                    >
                      <RotateCcw className="h-3.5 w-3.5" />
                      {tsk.resetDefault}
                    </Button>
                  )}
                </>
              )}
            </div>
          </SettingRow>

          <SettingRow label={tsk.singleKeyLabel} hint={tsk.singleKeyHint}>
            <Switch
              checked={singleKeyShortcuts}
              onCheckedChange={setSingleKeyShortcuts}
            />
          </SettingRow>

          {/* Embedded Console Shortcut Reference */}
          <div className="space-y-3 pt-3.5">
            <div className="space-y-0.5">
              <div className="text-sm font-medium text-stone-900">{tsk.cheatSheetTitle}</div>
              <p className="text-xs text-stone-500">{tsk.cheatSheetHint}</p>
            </div>
            <div className="grid grid-cols-1 gap-x-6 gap-y-2 sm:grid-cols-2">
              {shortcutItems.map(({ keys, singleKeys, desc }) => (
                <div key={desc} className="flex items-center justify-between gap-2 rounded-lg bg-subtle px-3 py-1.5 text-xs">
                  <span className="text-stone-700">{t.shell.shortcuts[desc]}</span>
                  <span className="inline-flex shrink-0 items-center gap-1">
                    {keys.map((k, idx) => <Kbd key={`${desc}-${idx}`}>{k}</Kbd>)}
                    {singleKeys && (
                      <>
                        <span className="px-0.5 text-2xs text-stone-400">{tsk.orLabel}</span>
                        {singleKeys.map((k, idx) => <Kbd key={`${desc}-s-${idx}`}>{k}</Kbd>)}
                      </>
                    )}
                  </span>
                </div>
              ))}
            </div>
          </div>
        </div>
      </SettingSection>
    </div>
  );
}
