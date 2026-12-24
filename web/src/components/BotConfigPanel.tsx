import { useCallback, useEffect, useMemo, useState } from "react";
import {
  Bot, ChevronDown, ChevronRight, Info, KeyRound, Plus, RotateCcw,
  Send, Trash2, Webhook,
} from "lucide-react";
import { fetchBotConfig, fetchHooksConfig, saveBotConfig, saveHookSecret, saveHooksConfig, testBotPush } from "../api";
import { DOM_CLS, domStyle, useDomains } from "../domains";
import { tr, useT } from "../i18n";
import type { BotConfig, BotConfigResponse, HookRule, HooksConfigResponse } from "../types";
import { errMsg, formatShortTime, useCopyFeedback } from "../utils/common";
import type { ToastFn } from "../utils/useTodoActions";
import { LabeledField, StatusDot } from "./FormBits";
import { SettingsTabBar } from "./settings/SettingsTabBar";
import { Badge, Button, Checkbox, CopyIcon, Input, SegmentedControl, Select, Skeleton, Switch, Tooltip } from "./ui";

type BotPanelTab = "feishu" | "hooks";

const PUSH_GROUPS = [
  { title: "groupScheduled", items: ["due_soon_15m"] },
  { title: "groupEvents", items: ["session_proposal", "session_finished", "evolution_proposal", "inbound_hook"] },
] as const;

const ALL_PUSH_EVENT_IDS: string[] = PUSH_GROUPS.flatMap((g) => [...g.items]);

type HooksCfg = { allowed_hosts: string[]; hooks: HookRule[] };

const cloneBot = (c: BotConfig): BotConfig => ({
  ...c,
  feishu: { ...c.feishu, push_events: [...(c.feishu.push_events ?? [])] },
});
const cloneHooks = (c: HooksCfg): HooksCfg => ({
  allowed_hosts: [...(c.allowed_hosts ?? [])],
  hooks: (c.hooks ?? []).map((h) => ({ ...h })),
});

export function BotConfigPanel({ onToast, onChanged, onDirtyChange }: {
  onToast: ToastFn; onChanged?: () => void; onDirtyChange?: (dirty: boolean) => void;
}) {
  const domains = useDomains();
  const tb = useT().settings.bot;
  const HOOK_AUTH_OPTIONS = [
    { value: "hmac_sha256", label: tb.authHmac },
    { value: "bearer", label: "Bearer Token" },
  ];
  const HOOK_ACTION_OPTIONS = [
    { value: "notify_main", label: tb.actionNotifyMain },
    { value: "ingest_signal", label: tb.actionIngest },
    { value: "run_skill", label: tb.actionRunSkill },
  ];
  const { copied, copy } = useCopyFeedback();
  const [copiedEndpoint, setCopiedEndpoint] = useState<string | null>(null);
  const copyEndpoint = (ep: string) => { setCopiedEndpoint(ep); copy(ep); };

  const [tab, setTab] = useState<BotPanelTab>("feishu");
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);

  const [savedConfig, setSavedConfig] = useState<BotConfig | null>(null);
  const [draft, setDraft] = useState<BotConfig | null>(null);
  const [meta, setMeta] = useState<Pick<BotConfigResponse, "ready" | "state"> | null>(null);
  const [errorText, setErrorText] = useState("");

  const [hooksSaved, setHooksSaved] = useState<HooksCfg | null>(null);
  const [hooksDraft, setHooksDraft] = useState<HooksCfg | null>(null);
  const [hookLogs, setHookLogs] = useState<HooksConfigResponse["recent_logs"]>([]);
  const [secretInputs, setSecretInputs] = useState<Record<string, string>>({});
  const [expandedHooks, setExpandedHooks] = useState<Record<number, boolean>>({});

  const load = useCallback(async () => {
    setLoading(true); setErrorText("");
    try {
      const [res, hRes] = await Promise.all([fetchBotConfig(), fetchHooksConfig()]);
      setSavedConfig(cloneBot(res.config));
      setDraft(cloneBot(res.config));
      setMeta({ ready: res.ready, state: res.state });
      setHooksSaved(cloneHooks(hRes.config));
      setHooksDraft(cloneHooks(hRes.config));
      setHookLogs(hRes.recent_logs ?? []);
    } catch (err) {
      setErrorText(errMsg(err, tr().settings.bot.loadFailed));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => { void load(); }, [load]);

  const botDirty = useMemo(() => Boolean(savedConfig && draft && JSON.stringify(savedConfig) !== JSON.stringify(draft)), [savedConfig, draft]);
  const hooksDirty = useMemo(() => Boolean(hooksSaved && hooksDraft && JSON.stringify(hooksSaved) !== JSON.stringify(hooksDraft)), [hooksSaved, hooksDraft]);
  const anyDirty = botDirty || hooksDirty;
  useEffect(() => { onDirtyChange?.(anyDirty); }, [anyDirty, onDirtyChange]);

  const updateFeishu = (patch: Partial<BotConfig["feishu"]>) =>
    setDraft((p) => (p ? { ...p, feishu: { ...p.feishu, ...patch } } : p));

  const togglePushEvent = (eventId: string, checked: boolean) =>
    setDraft((p) => {
      if (!p) return p;
      const cur = p.feishu.push_events ?? [];
      return {
        ...p,
        feishu: {
          ...p.feishu,
          push_events: checked ? Array.from(new Set([...cur, eventId])) : cur.filter((id) => id !== eventId),
        },
      };
    });

  const setAllPushEvents = (on: boolean) => updateFeishu({ push_events: on ? [...ALL_PUSH_EVENT_IDS] : [] });

  const patchHook = (idx: number, patch: Partial<HookRule>) =>
    setHooksDraft((p) => (p ? { ...p, hooks: p.hooks.map((row, i) => (i === idx ? { ...row, ...patch } : row)) } : p));

  function handleReset() {
    if (savedConfig) setDraft(cloneBot(savedConfig));
    if (hooksSaved) setHooksDraft(cloneHooks(hooksSaved));
    setErrorText("");
  }

  async function handleSaveAll() {
    if (!anyDirty || saving) return;
    setSaving(true); setErrorText("");
    try {
      const done: string[] = [];
      if (botDirty && draft) {
        const res = await saveBotConfig(draft);
        setSavedConfig(cloneBot(res.config));
        setDraft(cloneBot(res.config));
        setMeta((p) => ({ ready: res.ready, state: p?.state ?? {} }));
        done.push(res.config.enabled ? tb.feishuAssistant : tb.feishuAssistantPaused);
      }
      if (hooksDirty && hooksDraft) {
        const res = await saveHooksConfig(hooksDraft);
        setHooksSaved(cloneHooks(res.config));
        setHooksDraft(cloneHooks(res.config));
        setHookLogs(res.recent_logs ?? []);
        done.push(tb.inboundWebhook);
      }
      onToast(tb.saved(done));
      onChanged?.();
    } catch (err) {
      const msg = errMsg(err, tb.saveFailed);
      setErrorText(msg);
      onToast(msg, { tone: "error" });
    } finally {
      setSaving(false);
    }
  }

  async function handleTest() {
    if (testing) return;
    setTesting(true); setErrorText("");
    try {
      onToast((await testBotPush()).message || tb.testSent);
    } catch (err) {
      const msg = errMsg(err, tb.testFailed);
      setErrorText(msg);
      onToast(msg, { tone: "error" });
    } finally {
      setTesting(false);
    }
  }

  function addHook() {
    if (!hooksDraft) return;
    const nextIdx = hooksDraft.hooks.length;
    const num = nextIdx + 1, id = `hook-${num}`;
    setHooksDraft({
      ...hooksDraft,
      hooks: [...hooksDraft.hooks, {
        id, enabled: true, domain: domains.list[0]?.id ?? domains.defaultId, label: tb.newHookLabel(num),
        auth_type: "bearer", secret_keychain: `zeno-hook-${id}`, secret_env: "", action: "notify_main",
        skill_id: "", min_interval_seconds: 15, match_field: "", match_equals: "", has_secret: false,
      }],
    });
    setExpandedHooks((prev) => ({ ...prev, [nextIdx]: true }));
  }

  function removeHook(idx: number) {
    setHooksDraft((p) => (p ? { ...p, hooks: p.hooks.filter((_, i) => i !== idx) } : p));
    setExpandedHooks((prev) => {
      const next: Record<number, boolean> = {};
      for (const [k, v] of Object.entries(prev)) {
        const i = Number(k);
        if (i < idx) next[i] = v;
        else if (i > idx) next[i - 1] = v;
      }
      return next;
    });
  }

  async function saveSecret(keychain: string) {
    const val = (secretInputs[keychain] ?? "").trim();
    if (!val) return;
    try {
      await saveHookSecret(keychain, val, false);
      setSecretInputs((p) => ({ ...p, [keychain]: "" }));
      onToast(tb.keychainSaved);
      const hRes = await fetchHooksConfig();
      setHooksSaved(cloneHooks(hRes.config));
      setHooksDraft((cur) => {
        if (!cur) return cloneHooks(hRes.config);
        const secretMap = new Map(hRes.config.hooks.map((h) => [h.secret_keychain, Boolean(h.has_secret)]));
        return { ...cur, hooks: cur.hooks.map((h) => ({ ...h, has_secret: secretMap.get(h.secret_keychain) ?? h.has_secret })) };
      });
    } catch (err) {
      onToast(errMsg(err, tb.keychainFailed), { tone: "error" });
    }
  }

  if (loading || !draft) {
    return (
      <div className="space-y-4">
        <Skeleton className="h-9 w-72 rounded-lg" />
        <Skeleton className="h-44 w-full rounded-xl" />
        <Skeleton className="h-44 w-full rounded-xl" />
      </div>
    );
  }

  const domainOpts = domains.list.map((d) => ({ value: d.id, label: d.label }));
  const enabledPushSet = new Set(draft.feishu.push_events ?? []);
  const enabledPushCount = ALL_PUSH_EVENT_IDS.filter((id) => enabledPushSet.has(id)).length;
  const hooksCount = hooksDraft?.hooks.length ?? 0;

  const profileOk = Boolean(draft.feishu.profile.trim());
  const openIdOk = draft.feishu.owner_open_id.trim().startsWith("ou_");
  const canTest = !botDirty && profileOk && openIdOk;
  const testDisabledHint = botDirty
    ? tb.testHintDirty
    : !profileOk
      ? tb.testHintProfile
      : !openIdOk
        ? tb.testHintOpenId
        : tb.testHintReady;

  const dirtyTargets: Array<{ label: string; tab: BotPanelTab }> = [
    ...(botDirty ? [{ label: tb.feishuAssistant, tab: "feishu" as const }] : []),
    ...(hooksDirty ? [{ label: tb.inboundWebhook, tab: "hooks" as const }] : []),
  ];

  const hasRuntimeStats = Boolean(meta?.state && (meta.state.messages_handled || meta.state.actions_handled || meta.state.started_at));

  return (
    <div className="space-y-4">
      {/* Lightweight Top Bar */}
      <SettingsTabBar tab={tab}>
        <SegmentedControl
          size="md"
          value={tab}
          onChange={setTab}
          options={[
            {
              value: "feishu",
              label: (
                <span className="inline-flex items-center gap-1.5">
                  {tb.feishuAssistant}
                  {botDirty && <span className="h-1.5 w-1.5 rounded-full bg-amber-500" aria-label={tb.unsavedChanges} />}
                </span>
              ),
              count: meta?.ready ? <span className="text-emerald-600">{tb.ready}</span> : draft.enabled ? tb.incomplete : tb.off,
            },
            {
              value: "hooks",
              label: (
                <span className="inline-flex items-center gap-1.5">
                  {tb.inboundWebhook}
                  {hooksDirty && <span className="h-1.5 w-1.5 rounded-full bg-amber-500" aria-label={tb.unsavedChanges} />}
                </span>
              ),
              count: hooksCount,
            },
          ]}
        />

        <div className="flex items-center gap-2">
          {tab === "feishu" && (
            <Tooltip content={testDisabledHint}>
              <span className="inline-flex">
                <Button variant="secondary" size="sm" loading={testing} disabled={!canTest} onClick={() => void handleTest()}>
                  <Send className="h-3.5 w-3.5" />{tb.sendTest}
                </Button>
              </span>
            </Tooltip>
          )}
          {tab === "hooks" && hooksDraft && (
            <Button variant="secondary" size="sm" onClick={addHook}>
              <Plus className="h-3.5 w-3.5" />{tb.addWebhook}
            </Button>
          )}
        </div>
      </SettingsTabBar>

      {errorText && <div role="alert" className="rounded-lg border border-rose-200 bg-rose-50 px-3 py-2 text-xs text-rose-700">{errorText}</div>}

      {/* TAB 1: Feishu Personal Bot */}
      {tab === "feishu" && (
        <div className="space-y-4">
          {/* Connection & Scope Card */}
          <section className="space-y-4 rounded-xl border border-stone-200/90 bg-white p-4">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="flex flex-wrap items-center gap-2">
                <Bot className="h-4 w-4 text-stone-700" />
                <h3 className="text-sm font-semibold text-stone-900">{tb.feishuTitle}</h3>
                {draft.enabled && !meta?.ready && <Badge tone="warn">{tb.incomplete}</Badge>}
              </div>
              <Switch
                checked={draft.enabled}
                onCheckedChange={(enabled) => setDraft((p) => (p ? { ...p, enabled } : p))}
                label={draft.enabled ? tb.enabled : tb.paused}
              />
            </div>

            <div className={`space-y-3.5 border-t border-stone-100 pt-3.5 transition-opacity ${draft.enabled ? "" : "opacity-65"}`}>
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <LabeledField
                  label="lark-cli Profile"
                  tooltip={tb.profileTip}
                >
                  <Input size="sm" value={draft.feishu.profile} onChange={(e) => updateFeishu({ profile: e.target.value })} placeholder={tb.profilePlaceholder} className="font-mono" />
                </LabeledField>
                <LabeledField
                  label={tb.ownerOpenId}
                  tooltip={tb.ownerOpenIdTip}
                >
                  <Input size="sm" value={draft.feishu.owner_open_id} onChange={(e) => updateFeishu({ owner_open_id: e.target.value })} placeholder="ou_xxxxxxxxxxxxxxxx" className="font-mono" />
                </LabeledField>
              </div>

              <div className="grid grid-cols-1 items-end gap-3 border-t border-stone-100 pt-3 sm:grid-cols-2">
                <LabeledField label={tb.defaultDomain}>
                  <Select
                    size="md"
                    value={draft.feishu.default_domain || "all"}
                    onValueChange={(default_domain) => updateFeishu({ default_domain })}
                    options={[{ value: "all", label: tb.allDomains }, ...domainOpts]}
                    triggerClassName="w-full"
                  />
                </LabeledField>
                <div className="flex h-9 items-center rounded-lg border border-stone-200/80 bg-stone-50/60 px-3">
                  <Switch
                    checked={draft.feishu.allow_all_domains}
                    onCheckedChange={(allow_all_domains) => updateFeishu({ allow_all_domains })}
                    label={tb.allowAllDomains}
                  />
                </div>
              </div>

              {hasRuntimeStats && (
                <div className="flex flex-wrap items-center gap-x-4 gap-y-1 rounded-lg bg-stone-50/80 px-3 py-2 text-xs text-stone-500">
                  <span>{tb.statsMessages(<strong className="font-medium text-stone-700">{meta?.state?.messages_handled ?? 0}</strong>)}</span>
                  <span>{tb.statsActions(<strong className="font-medium text-stone-700">{meta?.state?.actions_handled ?? 0}</strong>)}</span>
                  {meta?.state?.focus_domain && <span>{tb.statsFocus(<strong className="font-medium text-stone-700">{meta.state.focus_domain}</strong>)}</span>}
                </div>
              )}
            </div>
          </section>

          {/* Push Cards — Grouped & Compact */}
          <section className={`space-y-3 rounded-xl border border-stone-200/90 bg-white p-4 transition-opacity ${draft.enabled ? "" : "opacity-65"}`}>
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <h3 className="text-sm font-semibold text-stone-900">{tb.pushTitle}</h3>
                <span className="text-xs tabular-nums text-stone-400">{enabledPushCount} / {ALL_PUSH_EVENT_IDS.length}</span>
              </div>
              <div className="flex items-center gap-1">
                <Button variant="ghost" size="xs" disabled={enabledPushCount === ALL_PUSH_EVENT_IDS.length} onClick={() => setAllPushEvents(true)}>{tb.selectAll}</Button>
                <Button variant="ghost" size="xs" disabled={enabledPushCount === 0} onClick={() => setAllPushEvents(false)}>{tb.clearAll}</Button>
              </div>
            </div>

            <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
              {PUSH_GROUPS.map((group) => (
                <div key={group.title} className="space-y-1.5">
                  <div className="text-xs font-medium text-stone-400">{tb.push[group.title]}</div>
                  <div className="divide-y divide-stone-100 overflow-hidden rounded-lg border border-stone-200/80">
                    {group.items.map((id) => {
                      const checked = enabledPushSet.has(id), ev = { id, ...tb.push[id] };
                      return (
                        <Tooltip key={ev.id} content={ev.desc}>
                          <label
                            className={`flex cursor-pointer items-center gap-2.5 px-3 py-2 transition-colors ${checked ? "bg-white hover:bg-stone-50/70" : "bg-stone-50/50 hover:bg-stone-50"}`}
                          >
                            <Checkbox checked={checked} onCheckedChange={(next) => togglePushEvent(ev.id, next)} />
                            <span className={`min-w-0 flex-1 truncate text-xs font-medium ${checked ? "text-stone-900" : "text-stone-500"}`}>{ev.label}</span>
                          </label>
                        </Tooltip>
                      );
                    })}
                  </div>
                </div>
              ))}
            </div>
          </section>
        </div>
      )}

      {/* TAB 2: Inbound Webhooks */}
      {tab === "hooks" && hooksDraft && (
        <div className="space-y-4">
          <section className="space-y-3 rounded-xl border border-stone-200/90 bg-white p-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <Webhook className="h-4 w-4 text-stone-700" />
                <h3 className="text-sm font-semibold text-stone-900">{tb.hooksTitle}</h3>
                <Badge tone="neutral">{tb.hookRules(hooksCount)}</Badge>
                <Tooltip content={tb.hooksInfo}>
                  <span tabIndex={0} role="note" className="inline-flex text-stone-400 hover:text-stone-600"><Info className="h-3.5 w-3.5" aria-hidden /></span>
                </Tooltip>
              </div>
            </div>

            {hooksCount === 0 ? (
              <div className="flex flex-col items-center justify-center gap-2 rounded-lg border border-dashed border-stone-200 bg-stone-50/50 px-4 py-8 text-center">
                <p className="text-xs text-stone-500">{tb.noHooks}</p>
                <Button variant="secondary" size="xs" onClick={addHook}><Plus className="h-3 w-3" />{tb.addWebhook}</Button>
              </div>
            ) : (
              <div className="space-y-2.5">
                {hooksDraft.hooks.map((h, idx) => {
                  const isOpen = expandedHooks[idx] ?? (!h.has_secret || !h.id.trim());
                  const dom = domains.byId[h.domain];
                  const endpoint = `/api/hooks/${h.id || "<id>"}`;
                  const actionLabel = HOOK_ACTION_OPTIONS.find((a) => a.value === h.action)?.label ?? h.action;
                  return (
                    <div key={`${h.id}-${idx}`} className="overflow-hidden rounded-xl border border-stone-200/90 bg-white">
                      {/* Compact Hook Summary Row */}
                      <div className="flex flex-wrap items-center gap-2 bg-stone-50/50 px-3 py-2">
                        <button
                          type="button"
                          onClick={() => setExpandedHooks((p) => ({ ...p, [idx]: !isOpen }))}
                          className="flex min-w-0 flex-1 cursor-pointer items-center gap-2 text-left"
                        >
                          {isOpen ? <ChevronDown className="h-3.5 w-3.5 shrink-0 text-stone-400" /> : <ChevronRight className="h-3.5 w-3.5 shrink-0 text-stone-400" />}
                          <StatusDot ok={h.enabled && h.has_secret} warn={h.enabled && !h.has_secret} />
                          <span className="truncate text-xs font-semibold text-stone-900">{h.label || h.id || tb.unnamedRule}</span>
                          {dom && (
                            <span style={domStyle(dom.color)} className={`inline-flex shrink-0 items-center rounded-md px-2 py-0.5 text-xs font-medium leading-4 ${DOM_CLS.chip}`}>
                              {dom.short_label || dom.label}
                            </span>
                          )}
                          <span className="hidden truncate font-mono text-2xs text-stone-400 sm:inline">{endpoint}</span>
                          <span className="hidden text-2xs text-stone-400 md:inline">· {actionLabel}</span>
                        </button>

                        <div className="flex shrink-0 items-center gap-1.5">
                          <Badge tone={h.has_secret ? "success" : "warn"}>{h.has_secret ? tb.secretSet : tb.secretMissing}</Badge>
                          <Tooltip content={copied && copiedEndpoint === endpoint ? tb.pathCopied : tb.copyPath(endpoint)}>
                            <Button variant="ghost" size="icon-xs" onClick={() => copyEndpoint(endpoint)} aria-label={tb.copyPathAria}>
                              <CopyIcon copied={copied && copiedEndpoint === endpoint} className="h-3 w-3" />
                            </Button>
                          </Tooltip>
                          <Switch checked={h.enabled} onCheckedChange={(enabled) => patchHook(idx, { enabled })} aria-label={tb.enableAria(h.label || h.id)} />
                          <Tooltip content={tb.removeRule}>
                            <Button variant="danger-ghost" size="icon-xs" onClick={() => removeHook(idx)} aria-label={tb.removeAria(h.label || h.id)}>
                              <Trash2 className="h-3.5 w-3.5" />
                            </Button>
                          </Tooltip>
                        </div>
                      </div>

                      {/* Expanded Hook Form */}
                      {isOpen && (
                        <div className="grid grid-cols-1 gap-3 border-t border-stone-100 p-3.5 sm:grid-cols-3">
                          <LabeledField label="Hook ID">
                            <Input size="sm" value={h.id} placeholder={tb.hookIdPlaceholder} className="font-mono" onChange={(e) => patchHook(idx, { id: e.target.value, secret_keychain: `zeno-hook-${e.target.value.trim().toLowerCase() || "custom"}` })} />
                          </LabeledField>
                          <LabeledField label={tb.displayName}>
                            <Input size="sm" value={h.label} placeholder={tb.displayNamePlaceholder} onChange={(e) => patchHook(idx, { label: e.target.value })} />
                          </LabeledField>
                          <LabeledField label={tb.boundDomain}>
                            <Select size="md" value={h.domain} onValueChange={(domain) => patchHook(idx, { domain })} options={domainOpts} triggerClassName="w-full" />
                          </LabeledField>
                          <LabeledField label={tb.authType}>
                            <Select size="md" value={h.auth_type} onValueChange={(v) => patchHook(idx, { auth_type: v as HookRule["auth_type"] })} options={HOOK_AUTH_OPTIONS} triggerClassName="w-full" />
                          </LabeledField>
                          <LabeledField label={tb.action}>
                            <Select size="md" value={h.action} onValueChange={(v) => patchHook(idx, { action: v as HookRule["action"] })} options={HOOK_ACTION_OPTIONS} triggerClassName="w-full" />
                          </LabeledField>
                          <LabeledField label={tb.secret} tooltip={tb.secretTip}>
                            <div className="flex items-center gap-1.5">
                              <Input size="sm" type="password" value={secretInputs[h.secret_keychain] ?? ""} onChange={(e) => setSecretInputs((p) => ({ ...p, [h.secret_keychain]: e.target.value }))} placeholder={h.has_secret ? tb.secretOverwrite : tb.secretNew} wrapperClassName="flex-1" className="font-mono" />
                              <Tooltip content={tb.storeInKeychain}>
                                <Button variant="secondary" size="sm" className="h-8" disabled={!(secretInputs[h.secret_keychain] ?? "").trim()} onClick={() => void saveSecret(h.secret_keychain)}>
                                  <KeyRound className="h-3.5 w-3.5" />
                                </Button>
                              </Tooltip>
                            </div>
                          </LabeledField>
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </section>

          {hookLogs.length > 0 && (
            <section className="overflow-hidden rounded-xl border border-stone-200/90 bg-white">
              <div className="border-b border-stone-100 bg-stone-50/50 px-4 py-2 text-xs font-semibold text-stone-700">
                {tb.recentLogs(hookLogs.length)}
              </div>
              <div className="divide-y divide-stone-100">
                {hookLogs.slice(0, 10).map((log, i) => (
                  <div key={`${log.at}-${i}`} className="flex items-center gap-2 px-4 py-2 text-xs text-stone-500">
                    <Badge tone={log.status === "accepted" ? "success" : "danger"}>{log.status}</Badge>
                    <span className="font-mono font-medium text-stone-700">{log.hook_id}</span>
                    <span className="min-w-0 flex-1 truncate">{log.title || log.action || ""}</span>
                    <span className="shrink-0 font-mono text-2xs text-stone-400">{formatShortTime(log.at)}</span>
                  </div>
                ))}
              </div>
            </section>
          )}
        </div>
      )}

      {/* Unified Sticky Save Bar */}
      {anyDirty && (
        <div className="sticky -bottom-4 z-10 -mx-4 -mb-4 border-t border-stone-200/90 bg-white/95 px-4 py-2.5 backdrop-blur sm:-bottom-5 sm:-mx-5 sm:-mb-5 sm:px-5">
          <div className="flex flex-wrap items-center justify-between gap-2">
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
            <div className="flex items-center gap-1.5">
              <Button variant="secondary" size="sm" disabled={saving} onClick={handleReset}><RotateCcw className="h-3.5 w-3.5" />{tb.revert}</Button>
              <Button variant="primary" size="sm" loading={saving} onClick={() => void handleSaveAll()}>{saving ? tb.saving : tb.saveSettings}</Button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
