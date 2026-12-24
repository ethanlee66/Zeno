import type { DomainRegistry } from "../../domains";
import type { WechatConfig, WechatField, WechatPatch } from "../../configTypes";
import { tr } from "../../i18n";
import type { BucketsConfig, RulesPolicy } from "../../types";
import { classifyLocal, isRegexPattern, normalizeBuckets, type LocalClassify } from "../../utils/rules";

export interface RoutingRules { buckets: BucketsConfig; policy: RulesPolicy; registry: DomainRegistry; }
export interface RoutingChange { chat: string; from: string; to: string; }

/** Where a chat ends up, as a comparable key and a label. A chat that is not collected has no workspace. */
export const outcomeInfo = (r: Pick<LocalClassify, "domain" | "ignored" | "mentionOnly">, reg: DomainRegistry) => {
  if (r.ignored) return { key: "deny", label: tr().wechat.routing.denied };
  const label = reg.labelOf(r.domain);
  return r.mentionOnly ? { key: `mention:${r.domain}`, label: tr().wechat.routing.mentionOnly(label) } : { key: `dom:${r.domain}`, label };
};

export function routingChanges(recentChats: string[], saved: RoutingRules, draft: RoutingRules): RoutingChange[] {
  const savedN = normalizeBuckets(saved.buckets, saved.registry), draftN = normalizeBuckets(draft.buckets, draft.registry);
  const names = new Map<string, string>();
  const add = (n: string) => { const t = n.trim(); if (t && !isRegexPattern(t) && !names.has(t.toLowerCase())) names.set(t.toLowerCase(), t); };
  recentChats.forEach(add);
  for (const doc of [savedN, draftN]) for (const b of Object.values(doc.buckets)) b.chat_keywords.forEach(add);
  [...saved.policy.deny_chats, ...draft.policy.deny_chats].forEach(add);
  const out: RoutingChange[] = [];
  for (const chat of names.values()) {
    const before = outcomeInfo(classifyLocal(savedN, chat, saved.registry, "", saved.policy), saved.registry);
    const after = outcomeInfo(classifyLocal(draftN, chat, draft.registry, "", draft.policy), draft.registry);
    if (before.key !== after.key) out.push({ chat, from: before.label, to: after.label });
  }
  return out;
}

/** Chat names and keywords that differ only in case or outer spaces count as the same entry. */
export const chatKey = (name: string): string => name.trim().toLowerCase();
/** The same for any pattern: regexes keep their case (`\d` is not `\D`). */
export const patternKey = (pattern: string): string => (isRegexPattern(pattern) ? pattern.trim() : chatKey(pattern));

const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);
export function getPath(obj: WechatConfig, key: string): unknown {
  const [h, t] = key.split(".", 2);
  return t === undefined ? obj[h] : isObj(obj[h]) ? (obj[h] as Record<string, unknown>)[t] : undefined;
}
export function setPath(obj: WechatConfig, key: string, value: unknown): WechatConfig {
  const [h, t] = key.split(".", 2), next: WechatConfig = { ...obj };
  if (t === undefined) { if (value === undefined) delete next[h]; else next[h] = value; return next; }
  const sub: Record<string, unknown> = isObj(next[h]) ? { ...(next[h] as Record<string, unknown>) } : {};
  if (value === undefined) delete sub[t]; else sub[t] = value;
  next[h] = sub;
  return next;
}
/** Upper limits of the collector plugin numbers (docs/design/collector-plugins.md §2). */
export const PLUGIN_MAX: Record<string, number> = { "plugin.lookback_hours_initial": 720, "plugin.max_messages_per_sync": 2000 };
/** Plugin fields have console labels in both languages; schema labels are Chinese only. */
export function pluginFieldLabel(f: WechatField): string {
  const labels: Record<string, string> = tr().wechat.plugin.fields;
  return labels[f.key.slice("plugin.".length)] ?? f.label;
}
/** Local snapshot and collector plugin both on: the server refuses to save that. */
export const pluginConflict = (draft: WechatConfig): boolean => getPath(draft, "plugin.enabled") === true && getPath(draft, "wxvault3.enabled") === true;
/** Console-editable WeChat fields. Without the local-snapshot feature only its switch stays (not rendered), so that a
 *  leftover `true` can still be turned off when it blocks the collector plugin. */
export const editableWechatFields = (fields: WechatField[] | undefined, vaultAvailable = true): WechatField[] =>
  (fields ?? []).filter((f) => f.key !== "wxvault3.redaction_mode" && (vaultAvailable || !f.key.startsWith("wxvault3.") || f.key === "wxvault3.enabled"));
/** Collector plugin options as compared, checked and saved: trimmed, without empty values, in a stable key order. */
export function pluginOptions(cfg: WechatConfig): Record<string, string> {
  const raw = getPath(cfg, "plugin.options");
  const entries = Object.entries(isObj(raw) ? raw : {}).flatMap(([k, v]) => (typeof v === "string" && v.trim() ? [[k, v.trim()] as const] : []));
  return Object.fromEntries(entries.sort(([a], [b]) => (a < b ? -1 : 1)));
}
/** Field value for comparing and saving: text is trimmed; empty text, an empty list or an empty map counts as not set. */
function fieldValue(f: WechatField, cfg: WechatConfig): unknown {
  if (f.type === "string_map") { const map = pluginOptions(cfg); return Object.keys(map).length > 0 ? map : undefined; }
  const raw = getPath(cfg, f.key), v = f.type === "string" && typeof raw === "string" ? raw.trim() : raw;
  return (f.type === "string" && v === "") || (f.type === "string_list" && Array.isArray(v) && v.length === 0) ? undefined : v;
}
export const wechatDirty = (fields: WechatField[], base: WechatConfig, draft: WechatConfig): boolean =>
  fields.some((f) => JSON.stringify(fieldValue(f, base)) !== JSON.stringify(fieldValue(f, draft)));
export function wechatPatch(fields: WechatField[], base: WechatConfig, draft: WechatConfig): WechatPatch {
  const patch: WechatPatch = {};
  for (const f of fields) {
    const after = fieldValue(f, draft);
    if (JSON.stringify(fieldValue(f, base)) === JSON.stringify(after)) continue;
    const val = after === undefined ? (f.type === "enum" ? "" : null) : after, [h, t] = f.key.split(".", 2);
    patch[h] = t === undefined ? val : { ...((patch[h] as Record<string, unknown>) ?? {}), [t]: val };
  }
  return patch;
}
export function wechatClientError(fields: WechatField[], draft: WechatConfig): { key: string; message: string } | null {
  for (const f of fields) {
    const v = getPath(draft, f.key);
    if (v === undefined || f.type !== "int") continue;
    const label = f.key.startsWith("plugin.") ? pluginFieldLabel(f) : f.label, max = PLUGIN_MAX[f.key];
    if (!(typeof v === "number" && Number.isInteger(v) && v > 0)) return { key: f.key, message: tr().wechat.routing.positiveInt(label) };
    if (max !== undefined && v > max) return { key: f.key, message: tr().wechat.plugin.tooLarge(label, max) };
  }
  if (pluginConflict(draft)) return { key: "plugin.enabled", message: tr().wechat.plugin.conflict };
  return null;
}
/** WeChat and its collector plugin are both on. */
export const pluginCollects = (fields: WechatField[], config: WechatConfig): boolean => boolField(fields, config, "enabled") && getPath(config, "plugin.enabled") === true;
export const boolField = (fields: WechatField[], draft: WechatConfig, key: string): boolean => {
  const v = getPath(draft, key);
  return v === undefined ? fields.find((f) => f.key === key)?.default === true : v === true;
};
