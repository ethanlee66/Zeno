import type { DomainRegistry } from "../../domains";
import type { WechatConfig, WechatField, WechatPatch } from "../../configTypes";
import { tr } from "../../i18n";
import type { BucketsConfig, RulesPolicy } from "../../types";
import { classifyLocal, isRegexPattern, normalizeBuckets, type LocalClassify } from "../../utils/rules";

export interface RoutingRules { buckets: BucketsConfig; policy: RulesPolicy; registry: DomainRegistry; }
export interface RoutingChange { chat: string; from: string; to: string; }

const outcome = (r: LocalClassify, reg: DomainRegistry) => {
  if (r.denied && !r.mentionOnly) return { key: "deny", label: tr().wechat.routing.denied };
  const label = reg.labelOf(r.domain);
  return r.denied ? { key: `mention:${r.domain}`, label: tr().wechat.routing.mentionOnly(label) } : { key: `dom:${r.domain}`, label };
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
    const before = outcome(classifyLocal(savedN, chat, saved.registry, "", saved.policy), saved.registry);
    const after = outcome(classifyLocal(draftN, chat, draft.registry, "", draft.policy), draft.registry);
    if (before.key !== after.key) out.push({ chat, from: before.label, to: after.label });
  }
  return out;
}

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
/** Console-editable WeChat fields; local-snapshot fields are hidden when the backend build lacks that feature. */
export const editableWechatFields = (fields: WechatField[] | undefined, vaultAvailable = true): WechatField[] =>
  (fields ?? []).filter((f) => f.key !== "wxvault3.redaction_mode" && (vaultAvailable || !f.key.startsWith("wxvault3.")));
export const wechatDirty = (fields: WechatField[], base: WechatConfig, draft: WechatConfig): boolean =>
  fields.some((f) => JSON.stringify(getPath(base, f.key)) !== JSON.stringify(getPath(draft, f.key)));
export function wechatPatch(fields: WechatField[], base: WechatConfig, draft: WechatConfig): WechatPatch {
  const patch: WechatPatch = {};
  for (const f of fields) {
    const after = getPath(draft, f.key);
    if (JSON.stringify(getPath(base, f.key)) === JSON.stringify(after)) continue;
    const val = after === undefined ? (f.type === "enum" ? "" : null) : after, [h, t] = f.key.split(".", 2);
    patch[h] = t === undefined ? val : { ...((patch[h] as Record<string, unknown>) ?? {}), [t]: val };
  }
  return patch;
}
export function wechatClientError(fields: WechatField[], draft: WechatConfig): { key: string; message: string } | null {
  for (const f of fields) {
    const v = getPath(draft, f.key);
    if (v !== undefined && f.type === "int" && !(typeof v === "number" && Number.isInteger(v) && v > 0)) return { key: f.key, message: tr().wechat.routing.positiveInt(f.label) };
  }
  return null;
}
export const boolField = (fields: WechatField[], draft: WechatConfig, key: string): boolean => {
  const v = getPath(draft, key);
  return v === undefined ? fields.find((f) => f.key === key)?.default === true : v === true;
};
