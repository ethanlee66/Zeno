import { useEffect, useId, useState } from "react";
import { Check, Lock, PlugZap, Plus, RefreshCw, ShieldCheck, Trash2, TriangleAlert } from "lucide-react";
import {
  fetchFeishuChats, saveSourceKeychainToken, testSourceCollector, testSourceConnection,
  type FeishuChatItem, type SourceDiscovery,
} from "../../api";
import { tr, useT } from "../../i18n";
import type { CollectorField, CollectorSchemaEntry, DomainId } from "../../types";
import { errMsg, stableStringify } from "../../utils/common";
import { isWindowsPlatform } from "../../utils/shortcuts";
import { CollapsibleSection, FieldError, QuickPickChips } from "../FormBits";
import { LabelRow } from "../settings/formBits";
import { Badge, Button, Input, Select, Skeleton, Switch, Textarea, Tooltip, useConfirm } from "../ui";
import { CollectorAuthBanner, FeishuAuthBanner } from "./CollectorAuthBanners";
import { FeishuStreamsEditor } from "./FeishuStreamsEditor";
import { configuredMailKeychainItems, MailAccountsEditor } from "./MailAccountsEditor";
import { ObjectListEditor, visibleOptions, type Item } from "./ObjectListEditor";
import type { StatusMsg } from "./AuthBannerBits";
import { WecomAuthBanner } from "./WecomAuthBanner";

// Collector editors shared by the Sources settings panel: one connection's fields, auth banners and object lists.

const MASK_RE = /^•+$/;
const norm = (s: string) => s.trim().toLowerCase();
/** `settings.domains` messages for module-level helpers (components use `useT()`). */
const dt = () => tr().settings.domains;

/** Default Keychain service for a connection's secret, mirroring `sources::collector_keychain_service` /
 *  `extra_keychain_service` (the hashed form for over-long ids is not mirrored; the chosen name is saved in the config). */
export function defaultKeychainService(workspace: DomainId, kind: string, connectionId: string, primary: boolean): string {
  const dom = (workspace || "domain").trim().slice(0, 24).replace(/-+$/, "");
  const suffix = kind === "dingtalk" || kind === "wecom" ? "secret" : "token";
  return primary ? `zeno-${dom}-${kind}-${suffix}` : `zeno-${dom}-${kind}-${connectionId.trim().replace(/^-+|-+$/g, "")}-${suffix}`.slice(0, 64);
}

/** A freshly added collector: enabled unless its CLI is not installed yet, with its object lists (e.g. mail accounts) present but empty. */
export function newCollectorValue(entry: CollectorSchemaEntry | undefined, enabled = true): Record<string, unknown> {
  const out: Record<string, unknown> = { enabled };
  for (const f of entry?.fields ?? []) if (f.type === "object_list" && f.key !== "streams") out[f.key] = [];
  return out;
}

export function collectorChipInfo(type: string, entry: CollectorSchemaEntry | undefined, value: Record<string, unknown> | undefined): { ok: boolean; warn?: boolean; label: string; meta?: string } {
  const baseLabel = entry?.label ?? type;
  const on = value?.enabled !== false;
  if (type === "mail" && Array.isArray(value?.accounts)) {
    const accounts = value.accounts as Item[];
    const active = accounts.filter((a) => a.enabled !== false);
    if (accounts.length === 0) return { ok: false, warn: on, label: baseLabel, meta: dt().chip.needAccount };
    if (accounts.length === 1) {
      const first = accounts[0];
      const name = (typeof first.label === "string" && first.label.trim()) || (typeof first.username === "string" && first.username.trim()) || (typeof first.id === "string" && first.id.trim()) || dt().chip.oneAccount;
      return { ok: on && active.length > 0, warn: on && active.length === 0, label: `${baseLabel} · ${name}` };
    }
    return {
      ok: on && active.length > 0,
      warn: on && active.length === 0,
      label: baseLabel,
      meta: active.length === accounts.length ? dt().chip.accounts(accounts.length) : dt().chip.activeOf(active.length, accounts.length),
    };
  }
  const f = entry?.fields.find((x) => x.type === "object_list"), list = f && value?.[f.key];
  return { ok: on, label: baseLabel, meta: f && Array.isArray(list) ? dt().chip.items(list.length, f.item_noun ?? "") : undefined };
}

export function scopeSummary(type: string, value: Record<string, unknown>, scopeFields: CollectorField[]): string {
  const arr = (k: string) => (Array.isArray(value[k]) ? value[k].filter((x) => String(x).trim()).length : 0);
  const boolOn = (k: string, def: boolean) => (value[k] === undefined ? def : value[k] === true);
  const m = dt().scope;
  if (type === "feishu") {
    const p = [boolOn("collect_recent_messages", true) && m.recentMessages, boolOn("collect_flags", true) && m.flags, boolOn("collect_tasks", false) && m.tasks, boolOn("collect_shortcuts", false) && m.shortcuts, boolOn("collect_mail", false) && m.mail, arr("watch_chat_ids") > 0 && m.watchChats(arr("watch_chat_ids"))].filter(Boolean);
    return p.length ? p.join(" · ") : m.default;
  }
  if (type === "wecom") {
    const p = [boolOn("collect_todos", true) && m.wecomTodos, boolOn("collect_schedules", true) && m.wecomSchedules, boolOn("collect_meetings", true) && m.wecomMeetings, boolOn("collect_sessions", true) && m.wecomSessions, boolOn("collect_approvals", false) && m.wecomApprovals, boolOn("stream_enabled", false) && m.wecomStreamOn].filter(Boolean);
    return p.length ? p.join(" · ") : m.default;
  }
  if (type === "github") {
    const p = [arr("repos") > 0 && m.repos(arr("repos")), arr("local_repo_roots") > 0 && m.localDirs(arr("local_repo_roots"))].filter(Boolean);
    return p.length ? p.join(" · ") : m.githubDefault;
  }
  if (type === "dingtalk") {
    const p = [boolOn("stream_enabled", true) && m.streamOn, typeof value.union_id === "string" && value.union_id.trim() && m.unionId].filter(Boolean);
    return p.length ? p.join(" · ") : m.default;
  }
  if (type === "slack") {
    return [m.slackDefault, arr("watch_channels") > 0 && m.slackWatched(arr("watch_channels")), arr("exclude_channels") > 0 && m.slackExcluded(arr("exclude_channels"))].filter(Boolean).join(" · ");
  }
  const locals = arr("local_repo_roots");
  return locals > 0 ? m.localSet(locals) : scopeFields.length === 1 && scopeFields[0].key === "local_repo_roots" ? m.localOptional : m.default;
}

export function CollectorBlock({ type, domainId, connectionId, primary, testConnectionId, schema, value, savedValue, discovery, onRefreshDiscovery, onRegisterPreSave, errorKey, errorMessage, onChange }: {
  /** The connection's workspace (mail account names, Keychain defaults, auth banners). */
  type: string; domainId: string; connectionId: string; primary: boolean; schema: CollectorSchemaEntry;
  /** Saved, unchanged connection: the test runs against the stored config (`{connection_id}`). */
  testConnectionId?: string;
  value: Record<string, unknown> | undefined; savedValue?: Record<string, unknown>; discovery: SourceDiscovery | null; onRefreshDiscovery: () => void;
  onRegisterPreSave?: (fn: (() => Promise<boolean>) | null) => void;
  errorKey: string | null; errorMessage?: string; onChange: (v: Record<string, unknown> | undefined) => void;
}) {
  const label = schema.label || type;
  const { confirm, dialog } = useConfirm();
  const tc = useT().settings.domains.collector;
  // Nested lists (mail accounts) get their own list editor below the flat fields; Feishu `streams` has a dedicated one.
  const fields = schema.fields.filter((f) => f.key !== "enabled" && f.type !== "object_list");
  const listFields = schema.fields.filter((f) => f.type === "object_list" && f.key !== "streams");
  const hasStreams = schema.fields.some((f) => f.key === "streams" && f.type === "object_list");
  const connectFields = fields.filter((f) => !f.advanced && f.section !== "scope");
  const scopeFields = fields.filter((f) => !f.advanced && f.section === "scope");
  const advancedFields = fields.filter((f) => f.advanced);
  const hasScopeError = Boolean(errorKey && scopeFields.some((f) => f.key === errorKey));
  const hasAdvancedError = Boolean(errorKey && advancedFields.some((f) => f.key === errorKey));
  const [scopeOpen, setScopeOpen] = useState(hasScopeError), [advancedOpen, setAdvancedOpen] = useState(hasAdvancedError);
  const [testing, setTesting] = useState(false), [testResult, setTestResult] = useState<StatusMsg>(null);
  useEffect(() => { if (hasScopeError) setScopeOpen(true); }, [hasScopeError]);
  useEffect(() => { if (hasAdvancedError) setAdvancedOpen(true); }, [hasAdvancedError]);
  if (!value) return <div className="flex items-center justify-between gap-2 rounded-lg border border-stone-200/90 bg-white px-3 py-2"><span className="text-xs font-medium text-stone-500">{label}</span><Button variant="soft" size="xs" onClick={() => onChange({ enabled: true })}><Plus className="h-3 w-3" />{tc.add(label)}</Button></div>;

  const enabled = value.enabled !== false, known = new Set(["enabled", ...schema.fields.map((f) => f.key)]), extraKeys = Object.keys(value).filter((k) => !known.has(k));
  const configuredService = typeof value.keychain_service === "string" ? value.keychain_service.trim() : "";
  const defaultService = defaultKeychainService(domainId, type, connectionId, primary);
  const gitlabBase = type === "gitlab" && typeof value.base_url === "string" ? value.base_url.trim().replace(/\/+$/, "") : "";
  const tokenUrl = gitlabBase ? `${gitlabBase}/-/user_settings/personal_access_tokens?name=Zeno&scopes=read_api`
    : type === "cnb" ? "https://cnb.cool/profile/tokens" : type === "github" ? "https://github.com/settings/tokens/new?description=Zeno&scopes=repo,read:user,notifications" : type === "dingtalk" ? "https://open-dev.dingtalk.com" : type === "wecom" ? "https://work.weixin.qq.com/wework_admin/frame" : type === "slack" ? schema.setup_url : undefined;

  const setField = (key: string, v: unknown) => { const next = { ...value }; if (v === undefined) delete next[key]; else next[key] = v; onChange(next); setTestResult(null); };
  async function runTest() {
    setTesting(true); setTestResult(null);
    try { setTestResult({ ok: true, text: (await (testConnectionId ? testSourceConnection(testConnectionId) : testSourceCollector(type, value!, primary))).message || tc.testOk }); }
    catch (err) { setTestResult({ ok: false, text: errMsg(err, tc.testFailed) }); }
    finally { setTesting(false); }
  }
  async function remove() {
    // Mail: name the Keychain items the accounts point to so removing the collector never orphans them silently.
    const secrets = type === "mail" && Array.isArray(value?.accounts) ? await configuredMailKeychainItems(domainId, value.accounts as Item[]) : [];
    const listed = secrets.length ? tc.secretsListed(secrets) : "";
    if (!(await confirm({ title: tc.removeTitle(label), description: tc.removeDesc(listed), confirmText: tc.removeConfirm, tone: "danger" }))) return;
    onChange(undefined);
    if (secrets.length && await confirm({
      title: tc.removeSecretsTitle(secrets.length),
      description: tc.removeSecretsDesc(secrets.map((x) => x.service), isWindowsPlatform(window.zenoDesktop?.platform)),
      confirmText: tc.removeSecretsConfirm, cancelText: tc.keep, tone: "danger",
    })) {
      await Promise.all(secrets.map((x) => saveSourceKeychainToken({ keychain_service: x.service, clear: true }).catch(() => null)));
    }
  }
  const renderField = (f: CollectorField) => (
    <CollectorFieldInput key={f.key} field={f} collectorType={type} collectorValue={value} discovery={discovery} value={value[f.key]} enabled={enabled} error={errorKey === f.key ? errorMessage || tc.invalid : null} onChange={(v) => setField(f.key, v)} />
  );
  const renderItemField = (lf: CollectorField) => (f: CollectorField, item: Item, v: unknown, error: string | null, onItem: (v: unknown) => void) => (
    <CollectorFieldInput key={f.key} field={f} collectorType={type} collectorValue={item} siblings={lf.item_fields} discovery={discovery} value={v} enabled={enabled && item.enabled !== false} error={error} onChange={onItem} />
  );
  const renderList = (lf: CollectorField) => {
    const items = Array.isArray(value[lf.key]) ? (value[lf.key] as Item[]) : [];
    const saved = Array.isArray(savedValue?.[lf.key]) ? (savedValue[lf.key] as Item[]) : [];
    const common = { field: lf, items, active: value.enabled === true, errorKey, errorMessage, onChange: (v: Item[]) => setField(lf.key, v), renderField: renderItemField(lf) };
    return type === "mail"
      ? <MailAccountsEditor key={lf.key} {...common} domainId={domainId} savedItems={saved} keychainSupported={discovery?.keychain_supported ?? discovery?.macos ?? true} onRegisterPreSave={onRegisterPreSave} />
      : (
        <div key={lf.key} className="space-y-1.5">
          <div className="text-xs font-medium text-stone-600">{lf.label}</div>
          {lf.help && <div className="text-xs leading-relaxed text-stone-400">{lf.help}</div>}
          <ObjectListEditor {...common} savedKeys={new Set(saved.map((x) => String(x[lf.item_key ?? "id"] ?? "")).filter(Boolean))} />
        </div>
      );
  };

  const savedStreams = Array.isArray(savedValue?.streams) ? (savedValue.streams as Item[]) : [];
  const mailAccounts = type === "mail" && Array.isArray(value.accounts) ? (value.accounts as Item[]) : null;
  const mailActiveCount = mailAccounts ? mailAccounts.filter((a) => a.enabled !== false).length : 0;

  return (
    <div className="space-y-3">
      {dialog}
      {/* Flat tab control bar — avoids repeating the selected tab title or wrapping everything in a nested card */}
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2 text-xs text-stone-500">
          {type === "mail" ? (
            <>
              <Tooltip content={tc.readOnlyTip}>
                <span>
                  <Badge tone="neutral" ring>
                    <ShieldCheck className="h-3 w-3 text-emerald-600" />{tc.readOnly}
                  </Badge>
                </span>
              </Tooltip>
              <span>
                {mailAccounts && mailAccounts.length > 0
                  ? tc.mailAccounts(mailActiveCount, mailAccounts.length)
                  : tc.mailNoWrite}
              </span>
            </>
          ) : (
            <>
              {type === "dingtalk" && <Badge tone="warn">Beta</Badge>}
              <span>{enabled ? tc.enabledHint : tc.disabledHint}</span>
            </>
          )}
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
          {type !== "mail" && (
            <Button variant="secondary" size="xs" disabled={testing || (type === "feishu" && discovery != null && !discovery.lark_cli.installed) || (type === "wecom" && value.stream_enabled !== true && discovery != null && !discovery.wecom_cli?.installed)} onClick={() => void runTest()}>
              <PlugZap className={`h-3 w-3 ${testing ? "animate-pulse" : ""}`} />{testing ? tc.testing : tc.testConnection}
            </Button>
          )}
          <Switch checked={enabled} onCheckedChange={(v) => setField("enabled", v)} label={enabled ? tc.enabled : tc.disabled} />
          <Tooltip content={tc.removeTip(label)}>
            <Button variant="danger-ghost" size="icon-xs" onClick={() => void remove()} aria-label={tc.removeTip(label)}>
              <Trash2 className="h-3.5 w-3.5" />
            </Button>
          </Tooltip>
        </div>
      </div>

      {testResult && (
        <div className={`flex items-center gap-1.5 rounded-lg border px-3 py-2 text-xs ${testResult.ok ? "border-emerald-200/80 bg-emerald-50/75 text-emerald-800" : "border-rose-200/80 bg-rose-50/75 text-rose-700"}`}>
          {testResult.ok ? <Check className="h-3.5 w-3.5 shrink-0" /> : <TriangleAlert className="h-3.5 w-3.5 shrink-0" />}<span>{testResult.text}</span>
        </div>
      )}
      {errorKey === "*" && <FieldError message={errorMessage} />}

      <div className={`space-y-3 ${enabled ? "" : "opacity-60"}`}>
        {connectFields.length > 0 && (
          <div className={`grid grid-cols-1 gap-x-4 gap-y-3 rounded-xl border bg-white p-4 md:grid-cols-2 ${errorKey && connectFields.some((f) => f.key === errorKey) ? "border-rose-300 ring-2 ring-rose-100" : "border-stone-200/90"}`}>
            {connectFields.map(renderField)}
          </div>
        )}
        {listFields.map(renderList)}
        {type === "feishu" && (
          discovery === null
            ? <Skeleton className="h-16 w-full rounded-xl" />
            : <FeishuAuthBanner domainId={domainId} profile={typeof value.profile === "string" ? value.profile.trim() : ""} larkInstalled={discovery.lark_cli.installed} profiles={discovery.lark_cli.profiles ?? []} onSelectProfile={(p) => onChange({ ...value, profile: p, enabled: true })} onRefreshDiscovery={onRefreshDiscovery} />
        )}
        {type === "wecom" && (
          discovery === null
            ? <Skeleton className="h-16 w-full rounded-xl" />
            : <WecomAuthBanner domainId={domainId} profile={typeof value.profile === "string" ? value.profile.trim() : ""} configDir={typeof value.config_dir === "string" ? value.config_dir.trim() : ""} installed={discovery.wecom_cli?.installed ?? false} profiles={discovery.wecom_cli?.profiles ?? []} onSelectProfile={(p) => onChange({ ...value, profile: p, enabled: true })} onRefreshDiscovery={onRefreshDiscovery} />
        )}
        {schema.fields.some((f) => f.key === "keychain_service") && (type !== "wecom" || value.stream_enabled === true || Boolean(typeof value.bot_id === "string" && value.bot_id.trim())) && (
          <CollectorAuthBanner
            collectorType={type} label={label} keychainSupported={discovery?.keychain_supported ?? discovery?.macos ?? true} ghAuthenticated={discovery?.gh.authenticated ?? false}
            gitCredentialAvailable={type === "cnb" ? Boolean(discovery?.git_credentials?.cnb) : type === "github" ? Boolean(discovery?.git_credentials?.github) : false}
            host={type === "gitlab" && typeof value.base_url === "string" ? value.base_url.trim() : type === "cnb" && typeof value.host === "string" ? value.host.trim() : undefined}
            service={configuredService} defaultService={defaultService} initialConfigured={configuredService ? discovery?.keychain?.[configuredService] : undefined}
            tokenUrl={tokenUrl} onEnsureService={(svc) => setField("keychain_service", svc)}
          />
        )}
      </div>

      {hasStreams && (
        <FeishuStreamsEditor streams={Array.isArray(value.streams) ? (value.streams as Item[]) : []} saved={savedStreams} connectionOn={enabled} errorKey={errorKey} errorMessage={errorMessage}
          onChange={(next) => setField("streams", next.length > 0 || savedValue?.streams !== undefined ? next : undefined)} />
      )}

      {[
        { fields: scopeFields, title: tc.scope, summary: `· ${scopeSummary(type, value, scopeFields)}`, open: scopeOpen, toggle: () => setScopeOpen((v) => !v) },
        { fields: advancedFields, title: tc.advanced(advancedFields.length), open: advancedOpen, toggle: () => setAdvancedOpen((v) => !v) },
      ].map((sec) => sec.fields.length > 0 && (
        <CollapsibleSection key={sec.title} title={sec.title} summary={sec.summary} open={sec.open} onToggle={sec.toggle}>
          <div className={`grid grid-cols-1 gap-x-4 gap-y-3 bg-white px-4 py-3.5 md:grid-cols-2 ${enabled ? "" : "opacity-60"}`}>{sec.fields.map(renderField)}</div>
        </CollapsibleSection>
      ))}
      {extraKeys.length > 0 && <div className="px-1 text-xs text-stone-400">{tc.extraKeys(extraKeys)}</div>}
    </div>
  );
}

const isEmptyValue = (v: unknown) => v === undefined || v === null || v === "" || (Array.isArray(v) && v.length === 0);

export function CollectorFieldInput({ field: f, collectorType, collectorValue, siblings, discovery, value, enabled, error, onChange }: {
  field: CollectorField; collectorType: string; collectorValue: Record<string, unknown>; siblings?: CollectorField[];
  discovery: SourceDiscovery | null; value: unknown; enabled: boolean; error: string | null; onChange: (v: unknown) => void;
}) {
  const id = useId();
  const tc = useT().settings.domains.collector;
  const showErr = error ?? (enabled && f.required && isEmptyValue(value) && f.type !== "bool" ? tc.required : null);
  const help = f.help ? <div className="mt-1 text-xs leading-relaxed text-stone-400">{f.help}</div> : null;

  if (f.type === "bool") return <div className="min-w-0"><div className={`flex h-7 items-center ${error ? "rounded-md ring-2 ring-rose-300" : ""}`}><Switch checked={value === undefined ? f.default === true : value === true} onCheckedChange={onChange} label={f.label} />{f.required && <span className="ml-0.5 text-xs text-rose-500">*</span>}</div>{help}<FieldError message={error} className="mt-1" /></div>;
  if (f.type === "string_list") {
    const list = Array.isArray(value) ? value.map(String) : [];
    const suggestedRepos = f.key === "repos" ? (collectorType === "cnb" ? discovery?.git_remotes?.cnb_repos : collectorType === "github" ? discovery?.git_remotes?.github_repos : []) ?? [] : [];
    return (
      <div className="min-w-0 md:col-span-2">
        <LabelRow htmlFor={id} label={f.label} required={f.required} />
        {collectorType === "feishu" && f.key === "watch_chat_ids" && <FeishuChatPicker profile={typeof collectorValue.profile === "string" ? collectorValue.profile.trim() : ""} selected={list} onChange={onChange} />}
        {suggestedRepos.length > 0 && (
          <div className="mb-1.5 flex flex-wrap items-center gap-1.5">
            <span className="text-xs text-stone-500">{tc.repoQuickPick}</span>
            {suggestedRepos.map((repo) => {
              const active = list.includes(repo);
              return <button key={repo} type="button" onClick={() => onChange(active ? list.filter((x) => x !== repo) : [...list, repo])} className={`rounded-md border px-2 py-0.5 font-mono text-xs transition-colors ${active ? "border-stone-900 bg-stone-900 text-white" : "border-stone-200 bg-stone-50 text-stone-600 hover:border-stone-300 hover:bg-stone-100"}`}>{active ? `✓ ${repo}` : `+ ${repo}`}</button>;
            })}
          </div>
        )}
        <StringListInput id={id} value={list} placeholder={f.placeholder} error={!!showErr} onChange={onChange} />
        {help}<FieldError message={showErr} className="mt-1" />
      </div>
    );
  }
  if (f.options && f.type === "string") {
    const opts = visibleOptions(f, collectorValue, siblings ?? []);
    const fallback = typeof f.default === "string" ? f.default : opts.find((o) => !o.disabled)?.value ?? "";
    const cur = typeof value === "string" && value ? value : fallback;
    return (
      <div className="min-w-0">
        <LabelRow label={f.label} required={f.required} />
        <Select value={cur} onValueChange={(v) => onChange(v)} aria-label={f.label} triggerClassName="h-8 w-full text-sm"
          options={opts.map((o) => ({ value: o.value, label: o.disabled && o.hint ? dt().optionWithHint(o.label, o.hint) : o.label, description: o.disabled ? undefined : o.hint, disabled: o.disabled }))} />
        {help}<FieldError message={showErr} className="mt-1" />
      </div>
    );
  }
  if (f.type === "int") {
    return (
      <div className="min-w-0">
        <LabelRow htmlFor={id} label={f.label} required={f.required} />
        <Input id={id} size="sm" type="number" inputMode="numeric" step={1} error={!!showErr} placeholder={f.placeholder} aria-invalid={!!showErr || undefined} value={typeof value === "number" ? String(value) : typeof value === "string" ? value : ""}
          onChange={(e) => { const r = e.target.value.trim(); if (!r) onChange(undefined); else { const n = Number(r); onChange(Number.isFinite(n) ? Math.trunc(n) : r); } }} />
        {help}<FieldError message={showErr} className="mt-1" />
      </div>
    );
  }

  const str = typeof value === "string" ? value : value == null ? "" : String(value);
  const masked = MASK_RE.test(str);
  const isFeishuProfile = collectorType === "feishu" && f.key === "profile", isGitlabBase = collectorType === "gitlab" && f.key === "base_url";
  const quickPick = isGitlabBase
    ? { label: tc.gitlabFound, selected: str.trim().replace(/\/+$/, ""), items: (discovery?.git_remotes?.gitlab_hosts ?? []).filter((h) => /^https?:\/\/[^/\s]+/i.test(h.trim())).map((h) => ({ value: h, label: h })) }
    : isFeishuProfile ? { label: tc.larkLoggedIn, selected: str.trim(), items: (discovery?.lark_cli.profiles ?? []).map((p) => ({ value: p.name, label: p.name })) } : null;

  return (
    <div className={`min-w-0 ${isFeishuProfile || isGitlabBase ? "md:col-span-2" : ""}`}>
      <LabelRow htmlFor={id} label={f.label} required={f.required} />
      <div className="relative">
        <Input id={id} size="sm" value={str} error={!!showErr} placeholder={f.placeholder} aria-invalid={!!showErr || undefined} onFocus={(e) => masked && e.target.select()} onChange={(e) => onChange(e.target.value)} className={masked ? "pr-16 text-stone-400" : ""} />
        {masked && <span className="pointer-events-none absolute top-1/2 right-2 inline-flex -translate-y-1/2 items-center gap-1 text-xs text-stone-400"><Lock className="h-3 w-3" />{tc.masked}</span>}
      </div>
      {quickPick && quickPick.items.length > 0 && (
        <div className="mt-1.5 flex flex-wrap items-center gap-1.5">
          <span className="text-xs text-stone-500">{quickPick.label}</span>
          <QuickPickChips items={quickPick.items} selected={quickPick.selected} onPick={(v) => onChange(v)} className="font-mono" />
        </div>
      )}
      {isFeishuProfile && discovery && !discovery.lark_cli.installed && <div className="mt-1 text-xs text-amber-600">{tc.larkMissing}</div>}
      {masked && <div className="mt-1 text-xs text-stone-400">{tc.maskedHint}</div>}
      {help}<FieldError message={showErr} className="mt-1" />
    </div>
  );
}

function FeishuChatPicker({ profile, selected, onChange }: { profile: string; selected: string[]; onChange: (next: string[]) => void }) {
  const tch = useT().settings.domains.chats;
  const [loading, setLoading] = useState(false), [open, setOpen] = useState(false), [chats, setChats] = useState<FeishuChatItem[]>([]), [query, setQuery] = useState(""), [err, setErr] = useState("");
  async function loadChats() {
    if (!profile) { setErr(tch.needProfile); return; }
    setLoading(true); setErr("");
    try { setChats((await fetchFeishuChats(profile)).chats || []); setOpen(true); }
    catch (e) { setErr(errMsg(e, tch.fetchFailed)); }
    finally { setLoading(false); }
  }
  const q = norm(query), filtered = q ? chats.filter((c) => c.name.toLowerCase().includes(q) || c.chat_id.toLowerCase().includes(q)) : chats;
  return (
    <div className="mb-2 space-y-1.5">
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="soft" size="xs" disabled={loading} onClick={() => void loadChats()}>
          <RefreshCw className={`h-3 w-3 ${loading ? "animate-spin" : ""}`} />{loading ? tch.fetching : chats.length > 0 ? tch.refresh : tch.fetch}
        </Button>
        {chats.length > 0 && <button type="button" onClick={() => setOpen((v) => !v)} className="text-xs text-stone-500 hover:text-stone-800">{open ? tch.collapse : tch.expand(chats.length)}</button>}
      </div>
      <FieldError message={err} />
      {open && chats.length > 0 && (
        <div className="rounded-lg border border-stone-200 bg-stone-50/60 p-2">
          <Input size="sm" value={query} onChange={(e) => setQuery(e.target.value)} placeholder={tch.searchPlaceholder} className="mb-2 bg-white" />
          <div className="max-h-44 space-y-1 overflow-y-auto pr-1">
            {filtered.map((c) => {
              const checked = selected.includes(c.chat_id);
              return (
                <button key={c.chat_id} type="button" role="checkbox" aria-checked={checked} onClick={() => onChange(checked ? selected.filter((x) => x !== c.chat_id) : [...selected, c.chat_id])}
                  className={`flex w-full cursor-pointer items-center justify-between gap-2 rounded-md px-2 py-1 text-left text-xs transition-colors ${checked ? "bg-stone-900 text-white" : "bg-white text-stone-700 hover:bg-stone-100"}`}>
                  <span className="truncate font-medium">{c.name}</span>
                  <span className={`shrink-0 font-mono text-xs ${checked ? "text-stone-300" : "text-stone-400"}`}>{c.chat_id}</span>
                </button>
              );
            })}
            {filtered.length === 0 && <div className="py-2 text-center text-xs text-stone-400">{tch.noMatch}</div>}
          </div>
        </div>
      )}
    </div>
  );
}

export function StringListInput({ id, value, placeholder, error, onChange }: { id: string; value: string[]; placeholder?: string; error?: boolean; onChange: (v: string[]) => void }) {
  const tc = useT().settings.domains.collector;
  const [text, setText] = useState(() => value.join("\n"));
  const parse = (t: string) => t.split("\n").map((s) => s.trim()).filter(Boolean);
  useEffect(() => { setText((cur) => (stableStringify(parse(cur)) === stableStringify(value) ? cur : value.join("\n"))); }, [value]);
  return <Textarea id={id} rows={Math.min(6, Math.max(2, text.split("\n").length))} value={text} error={error} placeholder={placeholder ? tc.perLineSuffix(placeholder) : tc.perLine} onChange={(e) => { setText(e.target.value); onChange(parse(e.target.value)); }} className="rounded-lg px-2.5 py-1.5 font-mono text-sm" />;
}
