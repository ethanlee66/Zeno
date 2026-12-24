import type { DomainRegistry } from "../domains";
import type { BucketsConfig, DomainId, RulesPolicy } from "../types";
import { tr } from "../i18n";
import { cloneJson } from "./common";

/** A pattern prepared for checking many texts; `lower` is the text in lower case. */
export function patternMatcher(pattern: string): (text: string, lower: string) => boolean {
  const pat = pattern.trim();
  if (!pat) return () => false;
  if (pat.startsWith("re:")) { try { const re = new RegExp(pat.slice(3), "i"); return (text) => re.test(text); } catch { return () => false; } }
  const needle = pat.toLowerCase();
  return (_text, lower) => lower.includes(needle);
}
export const matchPattern = (pattern: string, text: string): boolean => patternMatcher(pattern)(text, text.toLowerCase());

export const isRegexPattern = (pattern: string): boolean => pattern.trim().startsWith("re:");

export function patternError(pattern: string): string | null {
  const pat = pattern.trim();
  if (!pat) return tr().wechat.pattern.empty;
  if (!pat.startsWith("re:")) return null;
  if (!pat.slice(3)) return tr().wechat.pattern.regexEmpty;
  try { new RegExp(pat.slice(3), "i"); return null; } catch (err) { return tr().wechat.pattern.regexInvalid(err instanceof Error ? err.message : String(err)); }
}

const firstMatch = (patterns: string[], text: string) => patterns.find((p) => matchPattern(p, text)) ?? null;

export interface LocalAlsoMatched { bucket: string; domain: DomainId; matched: string; }
export interface LocalClassify {
  bucket: string | null; domain: DomainId | null; matched: string | null;
  ignored: boolean; denied: boolean; mentionOnly: boolean; denyMatched: string | null; also: LocalAlsoMatched[];
}

export const bucketDomainOf = (domains: DomainRegistry, raw: string | null | undefined): DomainId => domains.resolve(raw) ?? domains.defaultId;

export function classifyLocal(cfg: BucketsConfig, chatName: string, domains: DomainRegistry, content = "", policy?: RulesPolicy | null): LocalClassify {
  const denyMatched = policy ? firstMatch(policy.deny_chats, chatName) : null;
  const denied = !!denyMatched;
  const mentionOnly = !!(denied && policy && firstMatch(policy.mention_only_chats, chatName));
  const flags = { ignored: denied && !mentionOnly, denied, mentionOnly, denyMatched };
  let hit: { bucket: string; domain: DomainId; matched: string } | null = null;
  const also: LocalAlsoMatched[] = [], entries = Object.entries(cfg.buckets);
  for (const [name, b] of entries) {
    const kw = firstMatch(b.chat_keywords, chatName);
    if (!kw) continue;
    const dom = bucketDomainOf(domains, b.domain);
    if (!hit) hit = { bucket: name, domain: dom, matched: kw };
    else if (dom !== hit.domain && !also.some((a) => a.domain === dom)) also.push({ bucket: name, domain: dom, matched: kw });
  }
  if (hit) return { ...hit, ...flags, also };
  if (content) {
    for (const [name, b] of entries) {
      for (const rule of b.scoped_rules ?? []) {
        const kw = firstMatch(rule.chat_keywords, chatName) && firstMatch(rule.content_keywords, content);
        if (kw) return { bucket: name, domain: bucketDomainOf(domains, b.domain), matched: kw, ...flags, also };
      }
    }
    for (const [name, b] of entries) {
      const kw = firstMatch(b.content_keywords ?? [], content);
      if (kw) return { bucket: name, domain: bucketDomainOf(domains, b.domain), matched: kw, ...flags, also };
    }
  }
  const def = cfg.default_bucket ?? "", defCfg = def ? cfg.buckets[def] : undefined;
  return { bucket: defCfg ? def : null, domain: defCfg ? bucketDomainOf(domains, defCfg.domain) : domains.defaultId, matched: null, ...flags, also };
}

export function uniqueBucketName(base: string, taken: string[]): string {
  const lc = new Set(taken.map((t) => t.trim().toLowerCase())), root = base.trim() || tr().wechat.routingRules.defaultName;
  if (!lc.has(root.toLowerCase())) return root;
  for (let i = 2; i < 1000; i++) if (!lc.has(`${root} ${i}`.toLowerCase())) return `${root} ${i}`;
  return `${root} ${Date.now().toString(36).slice(-4)}`;
}

export function normalizeBuckets(cfg: BucketsConfig, domains: DomainRegistry): BucketsConfig {
  const rank = (id: DomainId) => { const i = domains.ids.indexOf(id); return i < 0 ? domains.ids.length : i; };
  const entries = Object.entries(cloneJson(cfg).buckets)
    .map(([name, b], i) => { const dom = bucketDomainOf(domains, b.domain); return { name, b: { ...b, domain: dom }, i, r: rank(dom) }; })
    .sort((a, b) => a.r - b.r || a.i - b.i);
  const buckets: BucketsConfig["buckets"] = Object.fromEntries(entries.map((e) => [e.name, e.b]));
  const def = domains.defaultId;
  let defaultBucket = cfg.default_bucket ?? "";
  if (!buckets[defaultBucket] || buckets[defaultBucket].domain !== def) {
    const first = entries.find((e) => e.b.domain === def)?.name;
    if (first) defaultBucket = first;
    else {
      defaultBucket = uniqueBucketName(domains.labelOf(def), Object.keys(buckets));
      const out: BucketsConfig["buckets"] = {};
      let placed = false;
      for (const e of entries) {
        if (!placed && e.r > rank(def)) { out[defaultBucket] = { domain: def, chat_keywords: [] }; placed = true; }
        out[e.name] = e.b;
      }
      if (!placed) out[defaultBucket] = { domain: def, chat_keywords: [] };
      return { default_bucket: defaultBucket, buckets: out };
    }
  }
  return { default_bucket: defaultBucket, buckets };
}

export const normalizePolicy = (p: Partial<RulesPolicy> | undefined | null): RulesPolicy => ({
  deny_chats: [...(p?.deny_chats ?? [])], mention_only_chats: [...(p?.mention_only_chats ?? [])], allow_chats: [...(p?.allow_chats ?? [])],
  redaction_mode: p?.redaction_mode ?? "standard", ignore_official_accounts: p?.ignore_official_accounts ?? true,
  ignore_filehelper: p?.ignore_filehelper ?? true, ignore_system_messages: p?.ignore_system_messages ?? true,
});
