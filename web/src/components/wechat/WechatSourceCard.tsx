import { useEffect, type ReactNode } from "react";
import { ArrowUpRight, ChevronDown, ChevronUp, FlaskConical, Info, ShieldCheck, SlidersHorizontal } from "lucide-react";
import type { WechatConfig, WechatSchema } from "../../configTypes";
import { DOM_CLS, domStyle } from "../../domains";
import { useT } from "../../i18n";
import type { DomainId, RecentChat, RulesPolicy } from "../../types";
import { FieldError } from "../FormBits";
import { SourceIcon } from "../SourceIcon";
import { Badge, Input, Select, Switch, Tooltip } from "../ui";
import { PrivacyEditor, type PrivacyFocusRequest } from "./PrivacyEditor";
import { boolField, editableWechatFields, getPath, setPath } from "./routing";
import type { ConfirmFn, WechatFieldError } from "./shared";

export type WechatTab = "privacy" | "routing" | "advanced";

export interface DomainBucketShortcut {
  id: DomainId;
  label: string;
  color: string;
  bucketCount: number;
}

export function WechatSourceCard({
  schema, vaultAvailable = true, draft, onChange, policy, onPolicyChange, recentChats, domainShortcuts, onOpenDomainWechat,
  expanded, onExpandedChange, tab, onTabChange, focusPattern, policyDirty, wechatDirty, error, usingExample, confirm, testTool,
}: {
  schema: WechatSchema | null; vaultAvailable?: boolean; draft: WechatConfig; onChange: (next: WechatConfig) => void;
  policy: RulesPolicy; onPolicyChange: (p: RulesPolicy) => void; recentChats: RecentChat[];
  domainShortcuts: DomainBucketShortcut[]; onOpenDomainWechat: (domainId: DomainId) => void;
  expanded: boolean; onExpandedChange: (expanded: boolean) => void;
  tab: WechatTab; onTabChange: (tab: WechatTab) => void; focusPattern: PrivacyFocusRequest | null;
  policyDirty: boolean; wechatDirty: boolean; error: WechatFieldError | null;
  usingExample: boolean; confirm: ConfirmFn; testTool: ReactNode;
}) {
  const t = useT();
  const m = t.wechat.card;
  const fields = editableWechatFields(schema?.fields, vaultAvailable);
  const advancedFields = fields.filter((f) => f.key !== "enabled");
  const hasAdvanced = Boolean(schema && advancedFields.length > 0);
  const errKey = error?.field?.startsWith("wechat.") ? error.field.slice(7) : null;
  const policyErr = Boolean(error?.field?.startsWith("policy."));
  const advancedErr = Boolean(errKey && errKey !== "enabled");
  const dirty = policyDirty || wechatDirty;
  const usedBy = domainShortcuts.filter((d) => d.bucketCount > 0).length;

  useEffect(() => {
    if (policyErr) { onTabChange("privacy"); onExpandedChange(true); }
    else if (advancedErr && hasAdvanced) { onTabChange("advanced"); onExpandedChange(true); }
  }, [policyErr, advancedErr, hasAdvanced, error, onTabChange, onExpandedChange]);

  const activeTab: WechatTab = tab === "advanced" && !hasAdvanced ? "privacy" : tab;
  const channelOn = schema ? boolField(fields, draft, "enabled") : true;
  const vaultOn = boolField(fields, draft, "wxvault3.enabled");
  const set = (key: string, value: unknown) => onChange(setPath(draft, key, value));
  const errFor = (key: string) => (errKey === key ? error?.message ?? null : null);
  const dimmed = (key: string) => !channelOn || (key.startsWith("wxvault3.") && key !== "wxvault3.enabled" && !vaultOn);
  const generalErr = error && !errKey && !error.field?.startsWith("policy.") ? error : null;

  const tabs: Array<{ id: WechatTab; label: string; icon: ReactNode; count?: number; dirty?: boolean; hasErr?: boolean }> = [
    { id: "privacy", label: m.tabPrivacy, icon: <ShieldCheck className="h-3.5 w-3.5" />, count: policy.deny_chats.length, dirty: policyDirty, hasErr: policyErr },
    { id: "routing", label: m.tabRouting, icon: <FlaskConical className="h-3.5 w-3.5" />, count: recentChats.length > 0 ? recentChats.length : undefined },
    ...(hasAdvanced ? [{ id: "advanced" as const, label: m.tabAdvanced, icon: <SlidersHorizontal className="h-3.5 w-3.5" />, dirty: wechatDirty, hasErr: advancedErr }] : []),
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
              <Badge tone="neutral" ring>{m.usedBy(usedBy)}</Badge>
              {dirty && <Badge tone="warn">{m.unsaved}</Badge>}
            </div>
            <div className="mt-1 flex flex-wrap items-center gap-1.5 text-xs text-stone-500">
              <span>{m.jumpTo}</span>
              {domainShortcuts.map((d) => (
                <Tooltip key={d.id} content={m.editBucketsTip(d.label, d.bucketCount)}>
                  <button
                    type="button"
                    onClick={() => onOpenDomainWechat(d.id)}
                    style={d.bucketCount > 0 ? domStyle(d.color) : undefined}
                    className={`inline-flex cursor-pointer items-center gap-1 rounded-md px-2 py-0.5 text-xs font-medium leading-4 ring-1 ring-inset transition hover:brightness-95 ${
                      d.bucketCount > 0
                        ? `${DOM_CLS.chip} ${DOM_CLS.ring}`
                        : "bg-white text-stone-500 ring-stone-200 hover:bg-stone-50 hover:text-stone-800"
                    }`}
                  >
                    <span className={`h-1.5 w-1.5 rounded-full ${d.bucketCount > 0 ? DOM_CLS.dot : "bg-stone-300"}`} />
                    <span>{d.label}</span>
                    {d.bucketCount > 0 && <span className="opacity-70">{d.bucketCount}</span>}
                    <ArrowUpRight className="h-2.5 w-2.5 opacity-60" />
                  </button>
                </Tooltip>
              ))}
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
            confirm={confirm}
            error={error}
            focusRequest={focusPattern}
          />
        )}

        {activeTab === "routing" && testTool}

        {activeTab === "advanced" && schema && advancedFields.length > 0 && (
          <div className="space-y-4">
            <div className="text-xs text-stone-500">{m.advancedIntro(vaultAvailable, <code className="font-mono text-stone-600">config/sources.json</code>, <code className="font-mono text-stone-600">wechat</code>)}</div>
            <div className="flex flex-wrap items-start gap-x-6 gap-y-2">
              {advancedFields.filter((f) => f.type === "bool").map((f) => {
                const v = getPath(draft, f.key);
                return (
                  <div key={f.key} className={`flex h-7 items-center gap-1 ${dimmed(f.key) ? "opacity-60" : ""} ${errFor(f.key) ? "rounded-md ring-2 ring-rose-300" : ""}`}>
                    <Switch checked={v === undefined ? f.default === true : v === true} onCheckedChange={(on) => set(f.key, on)} label={f.label} />
                    {v === undefined && <span className="text-xs text-stone-400">{m.default}</span>}
                    {f.help && <Tooltip content={f.help}><span tabIndex={0} role="note" aria-label={f.help} className="inline-flex"><Info className="h-3 w-3 text-stone-400" aria-hidden /></span></Tooltip>}
                  </div>
                );
              })}
            </div>
            <div className="grid grid-cols-1 gap-x-4 gap-y-3 sm:grid-cols-3">
              {advancedFields.filter((f) => f.type === "int").map((f) => {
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
            {advancedFields.filter((f) => f.type === "enum").map((f) => {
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
            <div className="text-xs text-stone-400">{m.advancedFooter(usingExample)}</div>
          </div>
        )}
        </div>
      )}
      {generalErr && <div role="alert" className="border-t border-rose-100 bg-rose-50 px-4 py-2 text-xs text-rose-700">{generalErr.message}</div>}
    </div>
  );
}
