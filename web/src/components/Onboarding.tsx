import { useCallback, useEffect, useMemo, useState } from "react";
import { FlaskConical, KeyRound, X, Zap } from "lucide-react";
import { apiErrorText, fetchBrainSettings, saveBrainSettings, saveFastBrainKey, testBrainSettings, testFastBrain } from "../api";
import { brainConfigChanged } from "../configBus";
import { LOCALE_NAMES, LOCALES, tr, useLocale, useT, type Locale } from "../i18n";
import type { BrainConfig, BrainProviderId, BrainProviderInfo, BrainTestResponse, FastBrainConfig, FastBrainProviderId } from "../types";
import { errMsg, useCopyFeedback } from "../utils/common";
import type { ToastFn } from "../utils/useTodoActions";
import { ProviderIcon } from "./ask/engineDisplay";
import { StatusDot } from "./FormBits";
import {
  Badge, Button, CopyIcon, Dialog, DialogContent, DialogDescription, DialogTitle,
  Input, Popover, PopoverContent, PopoverTrigger, SegmentedControl, Select, Skeleton, Tooltip,
} from "./ui";
import { ZenoLogo } from "./ZenoLogo";

const WELCOME_DISMISSED_KEY = "zeno.welcome.dismissed";
const DEMO_COMMAND = "zeno-server --demo";
const REAL_COMMAND = "zeno-server";
const CHAT_CLI_IDS: ReadonlySet<string> = new Set(["claude", "agy"]);

const DEFAULT_FAST_BRAIN: FastBrainConfig = {
  enabled: false, provider: "openai_compatible", base_url: "https://api.deepseek.com/v1", model: "deepseek-chat",
  keychain_service: "zeno-fast-llm-api-key", env_var: "ZENO_FAST_LLM_API_KEY", timeout_seconds: 60,
  fallback_on_deep_failure: true, allow_oneshot_fallback: false,
};

const FAST_PRESETS: Array<{ id: string; label: string; provider: FastBrainProviderId; base_url: string; model: string }> = [
  { id: "deepseek", label: "DeepSeek", provider: "openai_compatible", base_url: "https://api.deepseek.com/v1", model: "deepseek-chat" },
  { id: "openrouter", label: "OpenRouter", provider: "openai_compatible", base_url: "https://openrouter.ai/api/v1", model: "openai/gpt-4o-mini" },
  { id: "openai", label: "OpenAI", provider: "openai_compatible", base_url: "https://api.openai.com/v1", model: "gpt-4o-mini" },
  { id: "anthropic", label: "Anthropic", provider: "anthropic", base_url: "https://api.anthropic.com", model: "claude-3-5-haiku-latest" },
  { id: "gemini", label: "Gemini", provider: "gemini", base_url: "https://generativelanguage.googleapis.com", model: "gemini-2.5-flash" },
  { id: "ollama", label: "Ollama", provider: "ollama", base_url: "http://127.0.0.1:11434/v1", model: "qwen2.5:7b" },
];

const isLocalUrl = (raw: string): boolean => {
  try {
    const h = new URL(raw.trim()).hostname.toLowerCase();
    return h === "127.0.0.1" || h === "localhost" || h === "::1" || h === "[::1]";
  } catch { return false; }
};

const trimSlash = (u: string): string => u.trim().replace(/\/+$/, "");

const matchesPresetUrl = (cfg: Pick<FastBrainConfig, "provider" | "base_url">): boolean => {
  const b = trimSlash(cfg.base_url);
  return FAST_PRESETS.some((p) => p.provider === cfg.provider && trimSlash(p.base_url) === b);
};

function normalizeLoadedFast(raw?: Partial<FastBrainConfig> | null): FastBrainConfig {
  const merged: FastBrainConfig = { ...DEFAULT_FAST_BRAIN, ...(raw ?? {}) };
  if (!merged.enabled && !merged.base_url.trim() && !merged.model.trim()) {
    return { ...merged, base_url: DEFAULT_FAST_BRAIN.base_url, model: DEFAULT_FAST_BRAIN.model };
  }
  const fallback = FAST_PRESETS.find((p) => (p.id === "openai" && merged.provider === "openai_compatible") || (p.id !== "deepseek" && p.id !== "openrouter" && p.provider === merged.provider));
  return {
    ...merged,
    base_url: merged.base_url.trim() || fallback?.base_url || DEFAULT_FAST_BRAIN.base_url,
    model: merged.model.trim() || fallback?.model || DEFAULT_FAST_BRAIN.model,
  };
}

export function readWelcomeDismissed(): boolean {
  try { return window.localStorage.getItem(WELCOME_DISMISSED_KEY) === "1"; } catch { return false; }
}
export function writeWelcomeDismissed(dismissed: boolean) {
  try {
    if (dismissed) window.localStorage.setItem(WELCOME_DISMISSED_KEY, "1");
    else window.localStorage.removeItem(WELCOME_DISMISSED_KEY);
  } catch { /* storage unavailable */ }
}

function CommandLine({ command }: { command: string }) {
  const t = useT().onboarding.welcome;
  const { copied, copy } = useCopyFeedback();
  return (
    <div className="flex items-center gap-2 rounded-lg bg-stone-900 py-1 pr-1 pl-3 font-mono text-xs text-stone-100">
      <span className="select-none text-stone-500">$</span>
      <span className="min-w-0 flex-1 truncate">{command}</span>
      <Tooltip content={copied ? t.copied : t.copy}>
        <Button variant="ghost" size="icon-xs" onClick={() => copy(command)} aria-label={t.copy} className="text-stone-300 hover:bg-stone-700 hover:text-white">
          <CopyIcon copied={copied} checkClassName="text-emerald-400" />
        </Button>
      </Tooltip>
    </div>
  );
}

type EngineTab = "cli" | "fast";

/**
 * Minimal first-run welcome: pick a local chat CLI or API / Ollama and land straight on a usable Today view
 * (the built-in default domain needs no setup).
 */
export function WelcomePanel({
  open, isDesktop = false, firstRun = true, onStartChatSetup, onOpenManualSettings, onDismiss, onHide, onToast,
}: {
  open: boolean;
  isDesktop?: boolean;
  firstRun?: boolean;
  onStartChatSetup: () => void;
  onOpenManualSettings: () => void;
  onDismiss: () => void;
  onHide: () => void;
  onToast?: ToastFn;
}) {
  const t = useT().onboarding.welcome;
  const tb = useT().settings.brain;
  const { locale, setLocale } = useLocale();
  const [showDemo, setShowDemo] = useState(false);

  const [loading, setLoading] = useState(true);
  const [loadErr, setLoadErr] = useState(false);
  const [version, setVersion] = useState("");
  const [baseConfig, setBaseConfig] = useState<BrainConfig | null>(null);
  const [providers, setProviders] = useState<BrainProviderInfo[]>([]);
  const [fastProviders, setFastProviders] = useState<Array<{ id: FastBrainProviderId; label: string; default_base_url: string; default_model: string }>>([]);

  const [engineTab, setEngineTab] = useState<EngineTab>("cli");
  const [selectedCli, setSelectedCli] = useState<BrainProviderId>("claude");
  const [fast, setFast] = useState<FastBrainConfig>(DEFAULT_FAST_BRAIN);
  const [customFast, setCustomFast] = useState(false);
  const [fastKeyConfigured, setFastKeyConfigured] = useState(false);
  const [fastKeyInput, setFastKeyInput] = useState("");
  const [fieldErr, setFieldErr] = useState("");

  const [probing, setProbing] = useState(false);
  const [probeRes, setProbeRes] = useState<BrainTestResponse | null>(null);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    if (!open) return;
    let cancelled = false;
    setLoading(true);
    setLoadErr(false);
    setProbeRes(null);
    setFieldErr("");
    fetchBrainSettings()
      .then((res) => {
        if (cancelled) return;
        const cliList = (res.providers ?? []).filter((p) => p.id !== "custom");
        const installedChat = cliList.filter((p) => p.installed && CHAT_CLI_IDS.has(p.id));
        const curCfg = res.config;
        const curFast = normalizeLoadedFast(curCfg.fast_brain);
        setVersion(res.version ?? "");
        setBaseConfig(curCfg);
        setProviders(cliList);
        setFastProviders(res.schema?.fast_providers ?? []);
        setFast(curFast);
        setCustomFast(!matchesPresetUrl(curFast));
        setFastKeyConfigured(Boolean(res.fast_key_configured));
        if (installedChat.length > 0 && !(curFast.enabled && res.fast_key_configured && curCfg.mode === "disabled")) {
          const preferred = installedChat.find((p) => p.id === curCfg.provider) ?? installedChat[0];
          setSelectedCli(preferred.id);
          setEngineTab("cli");
        } else {
          if (installedChat[0]) setSelectedCli(installedChat[0].id);
          setEngineTab("fast");
        }
      })
      .catch(() => { if (!cancelled) { setLoadErr(true); setEngineTab("fast"); } })
      .finally(() => { if (!cancelled) setLoading(false); });
    return () => { cancelled = true; };
  }, [open]);

  const chatProviders = useMemo(() => providers.filter((p) => CHAT_CLI_IDS.has(p.id)), [providers]);
  const installedChatClis = useMemo(() => chatProviders.filter((p) => p.installed), [chatProviders]);
  const selectedCliInfo = useMemo(() => chatProviders.find((p) => p.id === selectedCli), [chatProviders, selectedCli]);
  const needsApiKey = fast.provider !== "ollama" && !isLocalUrl(fast.base_url || FAST_PRESETS[2].base_url);

  const selectFastProvider = useCallback((nextId: FastBrainProviderId) => {
    setProbeRes(null);
    setFieldErr("");
    setFast((cur) => {
      const oldSpec = fastProviders.find((p) => p.id === cur.provider);
      const nextSpec = fastProviders.find((p) => p.id === nextId) ?? FAST_PRESETS.find((p) => p.provider === nextId);
      const nextBase = !cur.base_url.trim() || cur.base_url === oldSpec?.default_base_url
        ? (nextSpec && "default_base_url" in nextSpec ? nextSpec.default_base_url : nextSpec?.base_url ?? cur.base_url)
        : cur.base_url;
      const nextModel = !cur.model.trim() || cur.model === oldSpec?.default_model
        ? (nextSpec && "default_model" in nextSpec ? nextSpec.default_model : nextSpec?.model ?? cur.model)
        : cur.model;
      return { ...cur, provider: nextId, base_url: nextBase, model: nextModel };
    });
  }, [fastProviders]);

  const flushKeyIfNeeded = async (): Promise<boolean> => {
    if (!needsApiKey) return true;
    if (fastKeyInput.trim()) {
      const res = await saveFastBrainKey({ keychain_service: fast.keychain_service, api_key: fastKeyInput.trim(), clear: false });
      setFastKeyConfigured(Boolean(res.key_configured));
      setFastKeyInput("");
      return true;
    }
    if (fastKeyConfigured) return true;
    setFieldErr(t.fastKeyRequired);
    return false;
  };

  async function handleTest() {
    if (!baseConfig) return;
    setFieldErr("");
    setProbeRes(null);
    setProbing(true);
    try {
      if (engineTab === "fast") {
        if (!(await flushKeyIfNeeded())) return;
        const res = await testFastBrain({ ...fast, enabled: true });
        setProbeRes(res);
      } else {
        const res = await testBrainSettings({ ...baseConfig, mode: "local_cli", provider: selectedCli });
        setProbeRes(res);
      }
    } catch (err) {
      setProbeRes({ ok: false, mode: engineTab === "fast" ? "fast_brain" : "local_cli", provider: engineTab === "fast" ? fast.provider : selectedCli, error: errMsg(err, t.testFail) });
    } finally {
      setProbing(false);
    }
  }

  async function handleSaveAndContinue() {
    if (!baseConfig) { onStartChatSetup(); return; }
    setFieldErr("");
    setSaving(true);
    try {
      let nextCfg: BrainConfig;
      if (engineTab === "cli") {
        if (!selectedCliInfo?.installed) {
          setEngineTab("fast");
          setSaving(false);
          return;
        }
        nextCfg = { ...baseConfig, mode: "local_cli", provider: selectedCli };
      } else {
        if (!(await flushKeyIfNeeded())) { setSaving(false); return; }
        const anyInstalledCli = providers.some((p) => p.installed);
        nextCfg = {
          ...baseConfig,
          mode: anyInstalledCli ? baseConfig.mode : "disabled",
          fast_brain: { ...fast, enabled: true },
        };
      }
      const res = await saveBrainSettings({ config: nextCfg, expected_version: version });
      if (!res.ok) {
        const msg = apiErrorText(res, tr().onboarding.welcome.saveFailed);
        setFieldErr(msg);
        onToast?.(msg, { tone: "error" });
        return;
      }
      brainConfigChanged.emit("settings");
      onStartChatSetup();
    } catch (err) {
      const msg = errMsg(err, tr().onboarding.welcome.saveFailed);
      setFieldErr(msg);
      onToast?.(msg, { tone: "error" });
    } finally {
      setSaving(false);
    }
  }

  const providerOptions = useMemo(() => {
    const list = fastProviders.length > 0 ? fastProviders : [
      { id: "openai_compatible" as const, label: tb.fastProviders.openai_compatible },
      { id: "anthropic" as const, label: "Anthropic" },
      { id: "gemini" as const, label: "Gemini API" },
      { id: "ollama" as const, label: tb.fastProviders.ollama },
    ];
    return list.map((p) => ({ value: p.id, label: (tb.fastProviders as Record<string, string>)[p.id] ?? p.label }));
  }, [fastProviders, tb.fastProviders]);

  return (
    <Dialog open={open} onOpenChange={(o) => { if (!o) onHide(); }}>
      <DialogContent aria-label={t.aria} className="max-h-[calc(100dvh-2rem)] max-w-md overflow-y-auto">
        <div className="relative space-y-4 p-5">
          <div className="zeno-stagger-up flex items-center justify-between gap-3 pr-8">
            <div className="flex items-center gap-2.5">
              <ZenoLogo size={36} initialReaction="happy_orbit" className="shrink-0" />
              <div className="min-w-0">
                <DialogTitle className="text-base font-semibold tracking-tight text-stone-900">{t.title}</DialogTitle>
                <DialogDescription className="text-xs text-stone-500">{t.subtitle}</DialogDescription>
              </div>
            </div>
            <SegmentedControl<Locale>
              value={locale}
              onChange={(l) => void setLocale(l)}
              options={LOCALES.map((l) => ({ value: l, label: LOCALE_NAMES[l] }))}
            />
          </div>

          <div className="space-y-3 border-t border-stone-100 pt-3.5">
            <div className="flex items-center justify-between gap-2">
              <SegmentedControl<EngineTab>
                value={engineTab}
                onChange={(next) => { setEngineTab(next); setProbeRes(null); setFieldErr(""); }}
                options={[
                  { value: "cli", label: t.modeCli },
                  { value: "fast", label: <span className="inline-flex items-center gap-1"><Zap className="h-3 w-3 text-amber-500" aria-hidden="true" />{t.modeFast}</span> },
                ]}
              />
              {!loading && !loadErr && (engineTab === "fast" || Boolean(selectedCliInfo?.installed)) && (
                <Button variant="ghost" size="xs" loading={probing} onClick={() => void handleTest()}>
                  {probing ? t.testing : t.testBtn}
                </Button>
              )}
            </div>

            {loading ? (
              <div className="grid grid-cols-2 gap-2" aria-label={t.enginesLoading}>
                <Skeleton className="h-10 rounded-xl" />
                <Skeleton className="h-10 rounded-xl" />
              </div>
            ) : loadErr ? (
              <p className="text-xs text-stone-500">{t.enginesFailed}</p>
            ) : engineTab === "cli" ? (
              <div className="space-y-2">
                <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                  {chatProviders.map((p) => {
                    const selectable = p.installed;
                    const active = selectable && selectedCli === p.id;
                    return (
                      <Tooltip key={p.id} content={p.installed ? (p.version || t.installed) : t.notDetected}>
                        <button
                          type="button"
                          disabled={!selectable}
                          aria-pressed={active}
                          onClick={() => { if (selectable) { setSelectedCli(p.id); setProbeRes(null); } }}
                          className={`flex items-center justify-between gap-2 rounded-xl border px-3 py-2.5 text-left text-sm font-medium transition focus-visible:ring-2 focus-visible:ring-brand/30 ${
                            active
                              ? "border-stone-900 bg-stone-900 text-white"
                              : selectable
                                ? "border-stone-200 bg-white text-stone-800 hover:border-stone-300"
                                : "cursor-not-allowed border-stone-200/70 bg-stone-50 text-stone-400"
                          }`}
                        >
                          <span className="inline-flex min-w-0 items-center gap-2">
                            <ProviderIcon engine="local_cli" provider={p.id} size={16} />
                            <span className="truncate">{p.label}</span>
                          </span>
                          <StatusDot ok={p.installed} />
                        </button>
                      </Tooltip>
                    );
                  })}
                </div>
                {installedChatClis.length === 0 && (
                  <div className="flex items-center justify-between gap-2 pt-0.5 text-xs text-amber-800">
                    <span>{t.cliNoChat}</span>
                    <Button variant="secondary" size="xs" onClick={() => setEngineTab("fast")}>{t.switchToFast}</Button>
                  </div>
                )}
              </div>
            ) : (
              <div className="space-y-2.5">
                <div className="flex flex-wrap items-center gap-1.5">
                  {FAST_PRESETS.map((preset) => {
                    const active = !customFast && fast.provider === preset.provider && trimSlash(fast.base_url) === trimSlash(preset.base_url);
                    return (
                      <button
                        key={preset.id}
                        type="button"
                        aria-pressed={active}
                        onClick={() => {
                          setCustomFast(false);
                          setProbeRes(null);
                          setFieldErr("");
                          setFast((cur) => ({ ...cur, enabled: true, provider: preset.provider, base_url: preset.base_url, model: preset.model }));
                        }}
                        className={`rounded-md border px-2 py-1 text-xs font-medium transition focus-visible:ring-2 focus-visible:ring-brand/30 ${
                          active
                            ? "border-stone-900 bg-stone-900 text-white"
                            : "border-stone-200 bg-white text-stone-700 hover:border-stone-300"
                        }`}
                      >
                        {preset.label}
                      </button>
                    );
                  })}
                  <button
                    type="button"
                    aria-pressed={customFast}
                    onClick={() => { setCustomFast(true); setProbeRes(null); setFieldErr(""); }}
                    className={`rounded-md border px-2 py-1 text-xs font-medium transition focus-visible:ring-2 focus-visible:ring-brand/30 ${
                      customFast
                        ? "border-stone-900 bg-stone-900 text-white"
                        : "border-stone-200 bg-white text-stone-700 hover:border-stone-300"
                    }`}
                  >
                    {t.fastCustom}
                  </button>
                </div>

                {customFast ? (
                  <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                    <Select
                      size="md"
                      aria-label={t.fastProvider}
                      value={fast.provider}
                      onValueChange={(v) => selectFastProvider(v as FastBrainProviderId)}
                      options={providerOptions}
                      triggerClassName="w-full"
                    />
                    <Input
                      size="sm"
                      aria-label={t.fastModel}
                      value={fast.model}
                      onChange={(e) => { setFast((c) => ({ ...c, model: e.target.value })); setProbeRes(null); }}
                      placeholder={t.fastModel}
                      className="font-mono"
                    />
                  </div>
                ) : (
                  <Input
                    size="sm"
                    aria-label={t.fastModel}
                    value={fast.model}
                    onChange={(e) => { setFast((c) => ({ ...c, model: e.target.value })); setProbeRes(null); }}
                    placeholder={t.fastModel}
                    className="font-mono"
                  />
                )}

                {(customFast || !needsApiKey) && (
                  <Input
                    size="sm"
                    aria-label={t.fastBaseUrl}
                    value={fast.base_url}
                    onChange={(e) => { setFast((c) => ({ ...c, base_url: e.target.value })); setProbeRes(null); }}
                    placeholder="https://api.openai.com/v1"
                    className="font-mono"
                  />
                )}

                {needsApiKey && (
                  <div className="flex items-center gap-2">
                    <Input
                      size="sm"
                      type="password"
                      aria-label={t.fastApiKey}
                      leftIcon={<KeyRound className="h-3.5 w-3.5 text-stone-400" aria-hidden="true" />}
                      wrapperClassName="min-w-0 flex-1"
                      value={fastKeyInput}
                      onChange={(e) => { setFastKeyInput(e.target.value); setFieldErr(""); setProbeRes(null); }}
                      placeholder={fastKeyConfigured ? t.fastKeyKeepPlaceholder : t.fastKeyPlaceholder}
                      className="font-mono"
                    />
                    {fastKeyConfigured && <Badge tone="success" className="shrink-0">{t.fastKeySaved}</Badge>}
                  </div>
                )}
              </div>
            )}

            {probeRes && (
              <div role="status" className={`text-xs ${probeRes.ok ? "text-emerald-700" : "text-rose-600"}`}>
                {probeRes.ok ? t.testOk(probeRes.model) : (probeRes.error || probeRes.message || t.testFail)}
              </div>
            )}
            {fieldErr && <div role="alert" className="text-xs text-rose-600">{fieldErr}</div>}
          </div>

          <div className="space-y-2.5 pt-1">
            <Button
              variant="primary"
              size="md"
              className="w-full"
              loading={saving}
              disabled={loading || (engineTab === "cli" && installedChatClis.length === 0)}
              onClick={() => void handleSaveAndContinue()}
            >
              {saving ? t.saving : firstRun ? t.getStarted : t.saveOnly}
            </Button>

            <div className="flex items-center justify-between gap-2 text-xs text-stone-400">
              <button
                type="button"
                onClick={onOpenManualSettings}
                className="transition hover:text-stone-700 focus-visible:ring-2 focus-visible:ring-brand/30"
              >
                {t.manualSettings}
              </button>
              {!isDesktop && (
                <button
                  type="button"
                  onClick={() => setShowDemo((v) => !v)}
                  aria-expanded={showDemo}
                  className="transition hover:text-stone-700 focus-visible:ring-2 focus-visible:ring-brand/30"
                >
                  {t.demo}
                </button>
              )}
              <button
                type="button"
                onClick={onDismiss}
                className="transition hover:text-stone-700 focus-visible:ring-2 focus-visible:ring-brand/30"
              >
                {t.dismiss}
              </button>
            </div>

            {!isDesktop && showDemo && (
              <div className="zeno-detail-enter space-y-1.5 pt-1">
                <p className="text-xs text-stone-500">{t.demoHint}</p>
                <CommandLine command={DEMO_COMMAND} />
              </div>
            )}
          </div>

          <Tooltip content={t.close}>
            <Button variant="ghost" size="icon-sm" onClick={onHide} aria-label={t.close} className="absolute top-3 right-3 text-stone-400">
              <X className="h-4 w-4" />
            </Button>
          </Tooltip>
        </div>
      </DialogContent>
    </Dialog>
  );
}

/** Slim in-flow banner (not fixed) so it pushes content down instead of overlapping on narrow screens. */
export function DemoBanner() {
  const t = useT().onboarding.demo;
  return (
    <div role="status" className="flex shrink-0 flex-wrap items-center justify-center gap-x-2 gap-y-0.5 border-b border-brand-border/80 bg-brand-tint/70 px-3 py-1.5 text-center text-xs text-brand-ink">
      <FlaskConical className="h-3.5 w-3.5 shrink-0 text-brand" />
      <span className="min-w-0">{t.banner}</span>
      <Popover>
        <PopoverTrigger asChild>
          <button type="button" className="font-medium underline underline-offset-2 hover:text-brand-hover">{t.howTo}</button>
        </PopoverTrigger>
        <PopoverContent align="center" className="w-80 max-w-[calc(100vw-2rem)] space-y-2 p-3">
          <p className="text-xs leading-relaxed text-stone-600">{t.howToBody}</p>
          <CommandLine command={REAL_COMMAND} />
        </PopoverContent>
      </Popover>
    </div>
  );
}
