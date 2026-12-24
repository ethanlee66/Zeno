import { useState, type ReactNode } from "react";
import { ChevronDown, ChevronUp, FlaskConical, Info, PlugZap, ShieldCheck, SlidersHorizontal, Split } from "lucide-react";
import type { WechatConfig, WechatSchema } from "../../configTypes";
import { useT } from "../../i18n";
import type { RecentChat, RulesPolicy } from "../../types";
import { FieldError } from "../FormBits";
import { SourceIcon } from "../SourceIcon";
import { Badge, Input, Select, Switch, Tooltip } from "../ui";
import { PrivacyEditor, type PrivacyFocusRequest } from "./PrivacyEditor";
import { boolField, editableWechatFields, getPath, pluginConflict, setPath, wechatDirty } from "./routing";
import type { ConfirmFn, WechatFieldError } from "./shared";
import type { ChatDirectory } from "./useChatDirectory";
import { WechatPluginSection } from "./WechatPluginSection";

export type WechatTab = "privacy" | "routing" | "recent" | "plugin" | "advanced";

export function WechatSourceCard({
  schema, vaultAvailable = true, draft, onChange, policy, onPolicyChange, recentChats, directory, routingEditor, routingDirty = false, routingError = false,
  expanded, onExpandedChange, tab, onTabChange, focusPattern, policyDirty, saved, error, confirm, testTool,
}: {
  schema: WechatSchema | null; vaultAvailable?: boolean; draft: WechatConfig; onChange: (next: WechatConfig) => void;
  policy: RulesPolicy; onPolicyChange: (p: RulesPolicy) => void; recentChats: RecentChat[]; directory: ChatDirectory;
  /** Workspace routing rules (multi-workspace installs only); the tab is hidden when absent. */
  routingEditor?: ReactNode; routingDirty?: boolean; routingError?: boolean;
  expanded: boolean; onExpandedChange: (expanded: boolean) => void;
  tab: WechatTab; onTabChange: (tab: WechatTab) => void; focusPattern: PrivacyFocusRequest | null;
  policyDirty: boolean; saved: WechatConfig; error: WechatFieldError | null;
  confirm: ConfirmFn; testTool: ReactNode;
}) {
  const t = useT();
  const m = t.wechat.card;
  const fields = editableWechatFields(schema?.fields, vaultAvailable);
  const pluginFields = fields.filter((f) => f.key.startsWith("plugin."));
  const snapshotFields = vaultAvailable ? fields.filter((f) => f.key !== "enabled" && !f.key.startsWith("plugin.")) : [];
  const hasAdvanced = snapshotFields.length > 0, hasPlugin = pluginFields.length > 0;
  const conflict = pluginConflict(draft);
  // Which of the two switches was turned on last: that is where the "not both" message goes.
  const [conflictAt, setConflictAt] = useState<"snapshot" | "plugin">("plugin");
  const errKey = error?.field?.startsWith("wechat.") ? error.field.slice(7) : null;
  const policyErr = Boolean(error?.field?.startsWith("policy."));
  const pluginErr = Boolean(errKey && /^plugin(\.|$)/.test(errKey));
  const advancedErr = Boolean(errKey && errKey !== "enabled" && !pluginErr);
  const dirty = policyDirty || routingDirty || wechatDirty(fields, saved, draft);

  const activeTab: WechatTab = (tab === "advanced" && !hasAdvanced) || (tab === "plugin" && !hasPlugin) || (tab === "routing" && !routingEditor) ? "privacy" : tab;
  const channelOn = schema ? boolField(fields, draft, "enabled") : true;
  const vaultOn = boolField(fields, draft, "wxvault3.enabled");
  const set = (key: string, value: unknown) => onChange(setPath(draft, key, value));
  const errFor = (key: string) => (errKey === key ? error?.message ?? null : null);
  const dimmed = (key: string) => !channelOn || (key.startsWith("wxvault3.") && key !== "wxvault3.enabled" && !vaultOn);
  const generalErr = error && !errKey && !error.field?.startsWith("policy.") ? error : null;

  const tabs: Array<{ id: WechatTab; label: string; icon: ReactNode; count?: number; dirty?: boolean; hasErr?: boolean }> = [
    { id: "privacy", label: m.tabPrivacy, icon: <ShieldCheck className="h-3.5 w-3.5" />, count: policy.deny_chats.length, dirty: policyDirty, hasErr: policyErr },
    ...(routingEditor ? [{ id: "routing" as const, label: m.tabRouting, icon: <Split className="h-3.5 w-3.5" />, dirty: routingDirty, hasErr: routingError }] : []),
    { id: "recent", label: routingEditor ? m.tabRecentRouting : m.tabRecent, icon: <FlaskConical className="h-3.5 w-3.5" />, count: recentChats.length > 0 ? recentChats.length : undefined },
    ...(hasPlugin ? [{ id: "plugin" as const, label: m.tabPlugin, icon: <PlugZap className="h-3.5 w-3.5" />, dirty: wechatDirty(pluginFields, saved, draft), hasErr: pluginErr }] : []),
    ...(hasAdvanced ? [{ id: "advanced" as const, label: m.tabAdvanced, icon: <SlidersHorizontal className="h-3.5 w-3.5" />, dirty: wechatDirty(snapshotFields, saved, draft), hasErr: advancedErr }] : []),
  ];

  return (
    <div data-wechat-source className={`overflow-hidden rounded-xl border bg-white transition-shadow duration-300 ${error ? "border-rose-300 ring-2 ring-rose-100" : "border-stone-200/90"}`}>
      {/* Card Header */}
      <div className="bg-stone-50/60 px-4 pt-3 pb-2.5">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-1.5">
              <SourceIcon source="wechat" size={16} />
              <span className="text-sm font-semibold text-stone-900">{m.title}</span>
              {dirty && <Badge tone="warn">{m.unsaved}</Badge>}
            </div>
          </div>
          {schema ? (
            <div className={`flex h-7 items-center gap-1 ${errFor("enabled") ? "rounded-md ring-2 ring-rose-300" : ""}`}>
              <Switch checked={channelOn} onCheckedChange={(on) => set("enabled", on)} label={channelOn ? t.common.enabled : t.common.disabled} />
              {getPath(draft, "enabled") === undefined && <span className="text-xs text-stone-400">{m.default}</span>}
            </div>
          ) : <span className="text-xs text-stone-400">{m.schemaMissing}</span>}
        </div>
      </div>

      {/* Section Tabs + Collapse Toggle */}
      <div className={`flex flex-wrap items-center justify-between gap-2 border-t border-stone-200/80 bg-stone-50/30 px-4 ${expanded ? "border-b" : ""}`}>
        <div role="tablist" aria-label={m.tabsAria} className="flex flex-wrap items-center gap-1">
          {tabs.map((tb) => {
            const active = expanded && activeTab === tb.id;
            return (
              <button
                key={tb.id}
                type="button"
                role="tab"
                aria-selected={active}
                onClick={() => {
                  if (expanded && activeTab === tb.id) {
                    onExpandedChange(false);
                  } else {
                    onTabChange(tb.id);
                    onExpandedChange(true);
                  }
                }}
                className={`relative inline-flex cursor-pointer items-center gap-1.5 px-3 py-2 text-xs font-medium transition ${
                  active ? "text-stone-900" : "text-stone-500 hover:text-stone-800"
                }`}
              >
                <span className={active ? "text-stone-800" : "text-stone-400"}>{tb.icon}</span>
                <span>{tb.label}</span>
                {tb.count !== undefined && (
                  <span className={`rounded-full px-1.5 py-0.5 text-xs tabular-nums leading-4 ${active ? "bg-stone-200/80 text-stone-700" : "bg-stone-100 text-stone-400"}`}>
                    {tb.count}
                  </span>
                )}
                {tb.hasErr ? (
                  <span className="h-1.5 w-1.5 rounded-full bg-rose-500" aria-label={m.hasError} />
                ) : tb.dirty ? (
                  <span className="h-1.5 w-1.5 rounded-full bg-amber-500" aria-label={m.hasUnsaved} />
                ) : null}
                {active && <span className="absolute right-1.5 bottom-0 left-1.5 h-0.5 rounded-full bg-stone-900" />}
              </button>
            );
          })}
        </div>
        <button
          type="button"
          onClick={() => onExpandedChange(!expanded)}
          aria-expanded={expanded}
          className="inline-flex cursor-pointer items-center gap-1 rounded-md px-2 py-1 text-xs font-medium text-stone-500 transition hover:bg-stone-100 hover:text-stone-800"
        >
          {expanded ? <><ChevronUp className="h-3.5 w-3.5" />{m.collapse}</> : <><ChevronDown className="h-3.5 w-3.5" />{m.expand}</>}
        </button>
      </div>

      {/* Tab Body */}
      {expanded && (
        <div className={`px-4 py-3.5 ${channelOn ? "" : "opacity-70"}`}>
        {activeTab === "privacy" && (
          <PrivacyEditor
            policy={policy}
            onChange={onPolicyChange}
            recentChats={recentChats}
            directory={directory}
            confirm={confirm}
            error={error}
            focusRequest={focusPattern}
          />
        )}

        {activeTab === "routing" && routingEditor}
        {activeTab === "recent" && testTool}

        {activeTab === "plugin" && (
          <WechatPluginSection
            fields={pluginFields} draft={draft} saved={saved} channelOn={channelOn} errKey={pluginErr ? errKey : null} errMessage={error?.message ?? ""}
            conflict={conflict && (conflictAt === "plugin" || errFor("plugin.enabled")) ? t.wechat.plugin.conflict : null} confirm={confirm}
            onSet={(key, v) => { if (key === "plugin.enabled") setConflictAt("plugin"); set(key, v); }}
            onTurnOffSnapshot={() => set("wxvault3.enabled", false)}
          />
        )}

        {activeTab === "advanced" && hasAdvanced && (
          <div className="space-y-4">
            <div className="text-xs text-stone-500">{m.advancedIntro(<code className="font-mono text-stone-600">config/sources.json</code>, <code className="font-mono text-stone-600">wechat</code>)}</div>
            <section className="space-y-4" aria-label={m.snapshotTitle}>
              <div className="text-xs font-semibold text-stone-700">{m.snapshotTitle}</div>
              <div className="flex flex-wrap items-start gap-x-6 gap-y-2">
                {snapshotFields.filter((f) => f.type === "bool").map((f) => {
                  const v = getPath(draft, f.key);
                  return (
                    <div key={f.key} className={`flex h-7 items-center gap-1 ${dimmed(f.key) ? "opacity-60" : ""} ${errFor(f.key) ? "rounded-md ring-2 ring-rose-300" : ""}`}>
                      <Switch checked={v === undefined ? f.default === true : v === true} onCheckedChange={(on) => { if (f.key === "wxvault3.enabled") setConflictAt("snapshot"); set(f.key, on); }} label={f.label} />
                      {v === undefined && <span className="text-xs text-stone-400">{m.default}</span>}
                      {f.help && <Tooltip content={f.help}><span tabIndex={0} role="note" aria-label={f.help} className="inline-flex"><Info className="h-3 w-3 text-stone-400" aria-hidden /></span></Tooltip>}
                    </div>
                  );
                })}
              </div>
              {conflict && conflictAt === "snapshot" && <FieldError message={t.wechat.plugin.conflict} />}
              <div className="grid grid-cols-1 gap-x-4 gap-y-3 sm:grid-cols-3">
                {snapshotFields.filter((f) => f.type === "int").map((f) => {
                  const v = getPath(draft, f.key), err = errFor(f.key);
                  return (
                    <div key={f.key} className={`min-w-0 ${dimmed(f.key) ? "opacity-60" : ""}`}>
                      <label className="mb-1 block text-xs font-medium text-stone-600" htmlFor={`wx-${f.key}`}>{f.label}</label>
                      <Input
                        id={`wx-${f.key}`} size="sm" type="number" inputMode="numeric" min={1} step={1} error={!!err} aria-invalid={!!err || undefined}
                        value={typeof v === "number" ? String(v) : typeof v === "string" ? v : ""}
                        placeholder={f.placeholder ?? (f.default !== undefined ? String(f.default) : undefined)}
                        onChange={(e) => { const r = e.target.value.trim(); if (!r) set(f.key, undefined); else { const n = Number(r); set(f.key, Number.isFinite(n) ? Math.trunc(n) : r); } }}
                      />
                      {f.help && <div className="mt-1 text-xs leading-relaxed text-stone-400">{f.help}</div>}
                      <FieldError message={err} className="mt-1" />
                    </div>
                  );
                })}
              </div>
              {snapshotFields.filter((f) => f.type === "enum").map((f) => {
                const v = getPath(draft, f.key), err = errFor(f.key);
                return (
                  <div key={f.key} className={`grid grid-cols-1 items-start gap-x-4 gap-y-1 sm:grid-cols-[minmax(0,1fr)_minmax(0,2fr)] ${dimmed(f.key) ? "opacity-60" : ""}`}>
                    <div className="min-w-0">
                      <span className="mb-1 block text-xs font-medium text-stone-600">{f.label}</span>
                      <Select value={typeof v === "string" ? v : ""} onValueChange={(nv) => set(f.key, nv === "" ? undefined : nv)} options={(f.options ?? []).map((o) => ({ value: o.value, label: o.label }))} aria-label={f.label} triggerClassName={`w-full ${err ? "border-rose-300" : ""}`} />
                      <FieldError message={err} className="mt-1" />
                    </div>
                    {f.help && <div className="text-xs leading-relaxed text-stone-400 sm:pt-6">{f.help}</div>}
                  </div>
                );
              })}
            </section>
            <div className="text-xs text-stone-400">{m.advancedFooter}</div>
          </div>
        )}
        </div>
      )}
      {generalErr && <div role="alert" className="border-t border-rose-100 bg-rose-50 px-4 py-2 text-xs text-rose-700">{generalErr.message}</div>}
    </div>
  );
}
