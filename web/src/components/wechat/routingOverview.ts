import type { DomainRegistry } from "../../domains";
import type { DomainId, RulesPolicy, WechatChat } from "../../types";
import { bucketDomainOf, patternMatcher, type LocalClassify } from "../../utils/rules";
import type { RoutingDraft } from "../settings/model";
import { chatKey, patternKey } from "./routing";

/** Where a listed chat goes; the same answer as `classifyLocal` gives for its name. */
export type ChatOutcome = Pick<LocalClassify, "domain" | "matched" | "ignored" | "mentionOnly">;
export interface RoutingOverview {
  /** Listed chats and their outcome, by `chatKey` of the name. */
  chats: Map<string, WechatChat>; outcomes: Map<string, ChatOutcome>;
  /** Listed chats each chat-name pattern matches, by `patternKey`, whether or not another rule takes them first. */
  hits: Map<string, WechatChat[]>;
  /** Chats collected into each workspace. */
  counts: Map<DomainId, number>;
}

/** Checks every listed chat against every rule once. `routing` must be in match order (`sortRouting`). */
export function routingOverview(routing: RoutingDraft[], policy: RulesPolicy, list: WechatChat[], registry: DomainRegistry): RoutingOverview {
  const out: RoutingOverview = { chats: new Map(), outcomes: new Map(), hits: new Map(), counts: new Map() };
  // In match order. A pattern that comes back in a later rule can never win there, so its first place is enough.
  const patterns = new Map<string, { pattern: string; domain: DomainId; test: ReturnType<typeof patternMatcher>; hits: WechatChat[] }>();
  for (const rule of routing) {
    const domain = bucketDomainOf(registry, rule.workspace);
    for (const pattern of rule.chat_keywords) {
      const key = patternKey(pattern);
      if (patterns.has(key)) continue;
      const hits: WechatChat[] = [];
      patterns.set(key, { pattern, domain, test: patternMatcher(pattern), hits });
      out.hits.set(key, hits);
    }
  }
  const ordered = [...patterns.values()], deny = policy.deny_chats.map(patternMatcher), mention = policy.mention_only_chats.map(patternMatcher);
  const fallback = bucketDomainOf(registry, routing.find((r) => r.is_default)?.workspace);
  for (const chat of list) {
    const name = chat.chat_name, lower = name.toLowerCase();
    let winner: (typeof ordered)[number] | undefined;
    for (const p of ordered) {
      if (!p.test(name, lower)) continue;
      p.hits.push(chat);
      winner ??= p;
    }
    const denied = deny.some((test) => test(name, lower)), mentionOnly = denied && mention.some((test) => test(name, lower));
    const domain = winner?.domain ?? fallback, ignored = denied && !mentionOnly;
    out.chats.set(chatKey(name), chat);
    out.outcomes.set(chatKey(name), { domain, matched: winner?.pattern ?? null, ignored, mentionOnly });
    if (!ignored) out.counts.set(domain, (out.counts.get(domain) ?? 0) + 1);
  }
  return out;
}
