import type { DomainRegistry } from "../../domains";
import type {
  DomainConfig, DomainId, RulesPolicy, WechatChat, WechatCleanupItem, WechatPatternSuggestion, WechatRoutingSuggestion, WechatRoutingSuggestRequest,
  WechatRoutingSuggestResponse, WechatSuggestAction, WechatSuggestScope,
} from "../../types";
import { matchPattern } from "../../utils/rules";
import { addPattern, assignChat, removePattern, routingPayload, sortRouting, type RoutingDraft } from "../settings/model";
import { chatKey, outcomeInfo, patternKey } from "./routing";
import { routingOverview, type ChatOutcome, type RoutingOverview } from "./routingOverview";

// Review of AI routing suggestions: what is checked, what applying it does to the draft, and what else it would change. No React.

/** What a chat is set to. `workspace: null` with `mention_only`: it stays where it is. */
export interface ChatTarget { action: WechatSuggestAction; workspace: DomainId | null; }
export interface AutoClassifySelection {
  chats: Array<ChatTarget & { chat_name: string }>;
  patterns: Array<{ workspace: DomainId; pattern: string; matched_chats: string[] }>;
  cleanup: Array<{ workspace: DomainId; pattern: string }>;
}
/** The suggestions of all batches so far with the owner's choices: `checked` item keys, `targets` changed by hand (by `chatKey`). */
export interface Review { data: WechatRoutingSuggestResponse; checked: Set<string>; targets: Map<string, ChatTarget>; }

export const chatItemKey = (s: Pick<WechatRoutingSuggestion, "chat_name">) => `chat\u0000${chatKey(s.chat_name)}`;
export const patternItemKey = (p: Pick<WechatPatternSuggestion, "workspace" | "pattern">) => `pattern\u0000${p.workspace}\u0000${patternKey(p.pattern)}`;
export const cleanupItemKey = (c: Pick<WechatCleanupItem, "workspace" | "pattern">) => `cleanup\u0000${c.workspace}\u0000${patternKey(c.pattern)}`;

/** Checked without asking. Blocking and @me-only lose messages, so the owner always picks those by hand. */
export const isPreselected = (s: WechatRoutingSuggestion): boolean => s.confidence === "high" && s.action === "workspace" && s.workspace !== null;

const defaultKeys = (suggestions: WechatRoutingSuggestion[], cleanup: WechatCleanupItem[]): string[] =>
  [...suggestions.filter(isPreselected).map(chatItemKey), ...cleanup.filter((c) => c.kind === "blacklisted").map(cleanupItemKey)];

export const newReview = (data: WechatRoutingSuggestResponse): Review => ({ data, checked: new Set(defaultKeys(data.suggestions, data.cleanup)), targets: new Map() });

export const checkAll = (r: Review): Review =>
  ({ ...r, checked: new Set([...r.data.suggestions.map(chatItemKey), ...r.data.pattern_suggestions.map(patternItemKey), ...r.data.cleanup.map(cleanupItemKey)]) });

export const targetOf = (r: Review, s: WechatRoutingSuggestion): ChatTarget => r.targets.get(chatKey(s.chat_name)) ?? { action: s.action, workspace: s.workspace };

export function selectionOf(r: Review): AutoClassifySelection {
  return {
    chats: r.data.suggestions.filter((s) => r.checked.has(chatItemKey(s))).map((s) => ({ chat_name: s.chat_name, ...targetOf(r, s) })),
    patterns: r.data.pattern_suggestions.filter((p) => r.checked.has(patternItemKey(p))).map(({ workspace, pattern, matched_chats }) => ({ workspace, pattern, matched_chats })),
    cleanup: r.data.cleanup.filter((c) => r.checked.has(cleanupItemKey(c))).map(({ workspace, pattern }) => ({ workspace, pattern })),
  };
}
export const defaultSelection = (data: WechatRoutingSuggestResponse): AutoClassifySelection => selectionOf(newReview(data));

/** Joins chat names; ones that differ only in case or outer spaces count once. */
export const mergeNames = (a: string[], b: string[]): string[] => [...new Map([...b, ...a].map((n) => [chatKey(n), n])).values()];

/** Reviewed names after closing without applying: chats whose suggestions were dropped come up again. */
export function withoutSuggested(reviewed: string[], data: WechatRoutingSuggestResponse): string[] {
  const dropped = new Set(data.suggestions.map((s) => chatKey(s.chat_name)));
  return reviewed.filter((n) => !dropped.has(chatKey(n)));
}

/** Adds the next batch. The owner's choices stay; only items not seen before get the default check. */
export function mergeBatch(prev: Review, next: WechatRoutingSuggestResponse): Review {
  const old = prev.data, known = new Set(old.suggestions.map(chatItemKey)), knownCleanup = new Set(old.cleanup.map(cleanupItemKey));
  const added = next.suggestions.filter((s) => !known.has(chatItemKey(s)));
  const patterns = new Map(old.pattern_suggestions.map((p) => [patternItemKey(p), p]));
  for (const p of next.pattern_suggestions) {
    const same = patterns.get(patternItemKey(p));
    patterns.set(patternItemKey(p), same ? { ...same, matched_chats: mergeNames(same.matched_chats, p.matched_chats) } : p);
  }
  return {
    ...prev,
    checked: new Set([...prev.checked, ...defaultKeys(added, next.cleanup.filter((c) => !knownCleanup.has(cleanupItemKey(c))))]),
    data: {
      ...next, ai_called: old.ai_called || next.ai_called, used_messages: old.used_messages || next.used_messages, model: next.model ?? old.model,
      // Unanswered chats are sent again with the next batch: counting them in both would count them twice.
      analyzed_chats: old.analyzed_chats - old.unanswered + next.analyzed_chats, kept_default: old.kept_default + next.kept_default,
      reviewed_chats: mergeNames(old.reviewed_chats, next.reviewed_chats),
      suggestions: [...old.suggestions, ...added], pattern_suggestions: [...patterns.values()],
    },
  };
}

/** The selected rule that already brings a chat to its target workspace, so its own name is not needed as a rule. */
export const coveringPattern = (selection: AutoClassifySelection, chat: ChatTarget & { chat_name: string }): string | null =>
  selection.patterns.find((p) => chat.action !== "deny" && p.workspace === chat.workspace && matchPattern(p.pattern, chat.chat_name))?.pattern ?? null;

/** Writes the selection into the draft's rules and privacy policy; what it does not change keeps its reference. */
export function applySelection(routing: RoutingDraft[], policy: RulesPolicy, selection: AutoClassifySelection): { routing: RoutingDraft[]; policy: RulesPolicy } {
  let rules = routing, deny = policy.deny_chats, mention = policy.mention_only_chats;
  const withChat = (list: string[], name: string) => (list.some((x) => patternKey(x) === patternKey(name)) ? list : [...list, name]);
  for (const c of selection.cleanup) rules = removePattern(rules, c.workspace, "chat_keywords", c.pattern);
  for (const p of selection.patterns) rules = addPattern(rules, p.workspace, "chat_keywords", p.pattern);
  for (const chat of selection.chats) {
    const name = chat.chat_name;
    if (chat.action !== "workspace") deny = withChat(deny, name);
    if (chat.action === "mention_only") mention = withChat(mention, name);
    // An @me-only entry would keep a blocked chat collected.
    if (chat.action === "deny" && mention.some((x) => patternKey(x) === patternKey(name))) mention = mention.filter((x) => patternKey(x) !== patternKey(name));
    if (chat.action !== "deny" && chat.workspace && coveringPattern(selection, chat) === null) rules = assignChat(rules, chat.workspace, name);
  }
  const same = deny === policy.deny_chats && mention === policy.mention_only_chats;
  return { routing: rules, policy: same ? policy : { ...policy, deny_chats: deny, mention_only_chats: mention } };
}

/** A selected chat that would not end up as chosen: where it goes instead, and the entry that decides it (null: no rule does). */
export interface SelectionConflict { chat: string; actual: string; by: string | null; }
/** A chat the owner did not pick that changes as well. */
export interface CollateralChange { chat: string; from: string; to: string; }
export interface SelectionPreview { conflicts: SelectionConflict[]; collateral: CollateralChange[]; }

/** Every chat the preview checks: the listed ones plus the names in the response, which the list may not have. */
export function previewChats(listed: WechatChat[], data: WechatRoutingSuggestResponse): WechatChat[] {
  const out = new Map(listed.map((c) => [chatKey(c.chat_name), c]));
  const add = (chat_name: string, chat_type = "", last_at: string | null = null) => { if (!out.has(chatKey(chat_name))) out.set(chatKey(chat_name), { chat_name, chat_type, last_at }); };
  for (const s of data.suggestions) add(s.chat_name, s.chat_type ?? "", s.last_at);
  for (const name of [...data.reviewed_chats, ...data.pattern_suggestions.flatMap((p) => p.matched_chats)]) add(name);
  return [...out.values()];
}

/** Compares where every chat goes before and after applying the selection. Rules match by "contains", so a chat's name can catch
 *  others too. `suggested`: every chat with a suggestion of its own; one left unchecked must not move unnoticed.
 *  `before`: the overview of `chats` without the selection, to compute it only once. */
export function previewSelection({ routing, policy, selection, chats, registry, suggested = [], before }: {
  routing: RoutingDraft[]; policy: RulesPolicy; selection: AutoClassifySelection; chats: WechatChat[]; registry: DomainRegistry;
  suggested?: string[]; before?: RoutingOverview;
}): SelectionPreview {
  const next = applySelection(routing, policy, selection);
  const was = before ?? routingOverview(sortRouting(routing, registry), policy, chats, registry);
  const now = routingOverview(sortRouting(next.routing, registry), next.policy, chats, registry);
  const firstOf = (list: string[], name: string): string | null => list.find((p) => matchPattern(p, name)) ?? null;

  const conflicts: SelectionConflict[] = [], selected = new Set<string>();
  for (const c of selection.chats) {
    const key = chatKey(c.chat_name), outcome = now.outcomes.get(key), previous = was.outcomes.get(key);
    selected.add(key);
    if (!outcome) continue;
    const wanted: ChatOutcome = {
      domain: (c.workspace && (registry.resolve(c.workspace) ?? c.workspace)) || previous?.domain || registry.defaultId,
      matched: null, ignored: c.action === "deny", mentionOnly: c.action === "mention_only",
    };
    const actual = outcomeInfo(outcome, registry);
    if (actual.key === outcomeInfo(wanted, registry).key) continue;
    let by: string | null = outcome.matched;
    if (outcome.ignored) by = firstOf(next.policy.deny_chats, c.chat_name);
    else if (outcome.mentionOnly && !wanted.mentionOnly) by = firstOf(next.policy.mention_only_chats, c.chat_name);
    conflicts.push({ chat: c.chat_name, actual: actual.label, by });
  }

  const own = new Set(suggested.map(chatKey));
  /** Workspaces the selected rules are shown to bring a chat to: going there is no surprise. */
  const announced = new Map<string, Set<DomainId>>();
  for (const p of selection.patterns) {
    for (const name of p.matched_chats) {
      const key = chatKey(name);
      if (!own.has(key)) announced.set(key, (announced.get(key) ?? new Set<DomainId>()).add(p.workspace));
    }
  }
  const collateral: CollateralChange[] = [];
  for (const [key, chat] of now.chats) {
    const a = was.outcomes.get(key), b = now.outcomes.get(key);
    if (selected.has(key) || !a || !b) continue;
    const from = outcomeInfo(a, registry), to = outcomeInfo(b, registry);
    if (from.key === to.key) continue;
    if (!b.ignored && a.mentionOnly === b.mentionOnly && b.domain && announced.get(key)?.has(b.domain)) continue;
    collateral.push({ chat: chat.chat_name, from: from.label, to: to.label });
  }
  return { conflicts, collateral };
}

export const suggestRequest = ({ runId, scope, includeMessages, reviewed, domains, routing, policy }: {
  runId: string; scope: WechatSuggestScope; includeMessages: boolean; reviewed: string[]; domains: DomainConfig[]; routing: RoutingDraft[]; policy: RulesPolicy;
}): WechatRoutingSuggestRequest => ({
  run_id: runId, include_messages: includeMessages, scope, exclude_chats: reviewed, draft_domains: domains, draft_routing: routingPayload(routing), draft_policy: policy,
});
