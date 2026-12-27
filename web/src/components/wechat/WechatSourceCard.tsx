import type { ReactNode } from "react";
import { ChevronDown, ChevronUp, FlaskConical, PlugZap, ShieldCheck, Split } from "lucide-react";
import type { WechatConfig, WechatSchema } from "../../configTypes";
import { useT } from "../../i18n";
import type { RecentChat, RulesPolicy } from "../../types";
import { SourceIcon } from "../SourceIcon";
import { Badge, Switch } from "../ui";
import { PrivacyEditor, type PrivacyFocusRequest } from "./PrivacyEditor";
import { boolField, getPath, setPath, wechatDirty } from "./routing";
import type { ConfirmFn, WechatFieldError } from "./shared";
import type { ChatDirectory } from "./useChatDirectory";
import { WechatPluginSection } from "./WechatPluginSection";

export type WechatTab = "privacy" | "routing" | "recent" | "plugin";

export function WechatSourceCard({
  schema, draft, onChange, policy, onPolicyChange, recentChats, directory, routingEditor, routingDirty = false, routingError = false,
  expanded, onExpandedChange, tab, onTabChange, focusPattern, policyDirty, saved, error, confirm, testTool,
}: {
  schema: WechatSchema | null; draft: WechatConfig; onChange: (next: WechatConfig) => void;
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
  const fields = schema?.fields ?? [];
  const pluginFields = fields.filter((f) => f.key.startsWith("plugin."));
  const hasPlugin = pluginFields.length > 0;
  const errKey = error?.field?.startsWith("wechat.") ? error.field.slice(7) : null;
  const policyErr = Boolean(error?.field?.startsWith("policy."));
  const pluginErr = Boolean(errKey && /^plugin(\.|$)/.test(errKey));
  const dirty = policyDirty || routingDirty || wechatDirty(fields, saved, draft);

  const activeTab: WechatTab = (tab === "plugin" && !hasPlugin) || (tab === "routing" && !routingEditor) ? "privacy" : tab;
  const channelOn = schema ? boolField(fields, draft, "enabled") : true;
  const set = (key: string, value: unknown) => onChange(setPath(draft, key, value));
  const errFor = (key: string) => (errKey === key ? error?.message ?? null : null);
  const generalErr = error && !errKey && !error.field?.startsWith("policy.") ? error : null;

  const tabs: Array<{ id: WechatTab; label: string; icon: ReactNode; count?: number; dirty?: boolean; hasErr?: boolean }> = [
    { id: "privacy", label: m.tabPrivacy, icon: <ShieldCheck className="h-3.5 w-3.5" />, count: policy.deny_chats.length, dirty: policyDirty, hasErr: policyErr },
    ...(routingEditor ? [{ id: "routing" as const, label: m.tabRouting, icon: <Split className="h-3.5 w-3.5" />, dirty: routingDirty, hasErr: routingError }] : []),
    { id: "recent", label: routingEditor ? m.tabRecentRouting : m.tabRecent, icon: <FlaskConical className="h-3.5 w-3.5" />, count: recentChats.length > 0 ? recentChats.length : undefined },
    ...(hasPlugin ? [{ id: "plugin" as const, label: m.tabPlugin, icon: <PlugZap className="h-3.5 w-3.5" />, dirty: wechatDirty(pluginFields, saved, draft), hasErr: pluginErr }] : []),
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
            confirm={confirm} onSet={set}
          />
        )}
        </div>
      )}
      {generalErr && <div role="alert" className="border-t border-rose-100 bg-rose-50 px-4 py-2 text-xs text-rose-700">{generalErr.message}</div>}
    </div>
  );
}
