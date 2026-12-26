import type { DomainRegistry } from "../../domains";
import type {
  BucketsConfig, ConnectionInfo, ConnectionPayload, DomainConfig, DomainId, RepoConfig, RepoEditMode, RepoPayload, RulesPolicy, WechatConfig, WechatRoutingEntry,
} from "../../types";
import { cloneJson as clone, stableStringify } from "../../utils/common";
import { patternKey } from "../wechat/routing";

// Draft model behind the Sources settings page (GET/POST /api/config, Phase 3 contract).

/** One connection being edited: `config` carries `enabled` because the collector editors read the on/off state from it. */
export interface ConnectionDraft {
  id: string; kind: string; label: string; workspace: DomainId; primary: boolean; config: Record<string, unknown>;
}
/** One WeChat routing rule; `key` is the hidden bucket name (or a local placeholder for a rule not saved yet). */
export interface RoutingDraft extends WechatRoutingEntry { key: string; }
/** One registered repository; `key` is local. `stored_path` is set for saved entries only. `facts` hold for `facts.path`,
 *  so they stop applying once the path is edited. */
export interface RepoDraft {
  key: string; workspace: DomainId; name: string; path: string; stored_path?: string; keywords: string[]; about: string; cnb_repo: string | null; edit_mode: RepoEditMode;
  has_verify: boolean; facts?: RepoFacts;
}
export interface RepoFacts { path: string; exists: boolean; is_git: boolean; resolved?: string; }
export interface ConfigDraft {
  domains: DomainConfig[]; connections: ConnectionDraft[]; wechat: WechatConfig; routing: RoutingDraft[]; policy: RulesPolicy; repos: RepoDraft[];
}

/** Prefix for local keys of unsaved routing rules and repositories (never numeric, so object key order stays insertion order). */
const NEW_KEY = "\u0000new:";
let seq = 0;

export const connectionFromInfo = (c: ConnectionInfo): ConnectionDraft => ({
  id: c.id, kind: c.kind, label: c.label, workspace: c.workspace, primary: c.primary !== false,
  config: { ...clone(c.config ?? {}), enabled: c.enabled === true },
});

export function connectionPayload(c: ConnectionDraft, saved: boolean): ConnectionPayload {
  const { enabled, ...config } = c.config;
  const out: ConnectionPayload = { id: c.id, kind: c.kind, label: c.label, enabled: enabled !== false, workspace: c.workspace, config };
  if (saved) out.primary = c.primary;
  return out;
}

export const routingFromEntries = (entries: WechatRoutingEntry[] | undefined): RoutingDraft[] =>
  (entries ?? []).map((e) => ({
    bucket: e.bucket, key: e.bucket || `${NEW_KEY}${++seq}`, workspace: e.workspace,
    chat_keywords: [...(e.chat_keywords ?? [])], content_keywords: [...(e.content_keywords ?? [])],
    scoped_rules: clone(e.scoped_rules ?? []), is_default: e.is_default === true,
  }));

export const newRoutingRule = (workspace: DomainId): RoutingDraft => ({
  key: `${NEW_KEY}${++seq}`, workspace, chat_keywords: [], content_keywords: [], scoped_rules: [], is_default: false,
});

/** Stable sort by workspace order: the server stores buckets sorted by domain (`rules::sort_by_domain`), so rules
 *  only reorder within their workspace and the console previews the order that will actually be matched. */
export function sortRouting(list: RoutingDraft[], reg: DomainRegistry): RoutingDraft[] {
  const rank = (id: DomainId) => { const i = reg.ids.indexOf(id); return i < 0 ? reg.ids.length : i; };
  return list.map((r, i) => ({ r, i })).sort((a, b) => rank(a.r.workspace) - rank(b.r.workspace) || a.i - b.i).map((x) => x.r);
}

export type PatternField = "chat_keywords" | "content_keywords";
export type ScopedRule = RoutingDraft["scoped_rules"][number];
/** One combined condition and where it is stored. */
export interface CombinedCondition { ruleKey: string; index: number; rule: ScopedRule; }
/** All stored rules of a workspace read as one: how they are split or ordered never changes where a chat goes. */
export interface WorkspaceRules { ruleKeys: string[]; chat_keywords: string[]; content_keywords: string[]; combined: CombinedCondition[]; }

export function workspaceRules(list: RoutingDraft[], workspace: DomainId): WorkspaceRules {
  const own = list.filter((r) => r.workspace === workspace);
  const unique = (patterns: string[]) => [...new Map(patterns.map((p) => [patternKey(p), p])).values()];
  return {
    ruleKeys: own.map((r) => r.key),
    chat_keywords: unique(own.flatMap((r) => r.chat_keywords)), content_keywords: unique(own.flatMap((r) => r.content_keywords)),
    combined: own.flatMap((r) => r.scoped_rules.map((rule, index) => ({ ruleKey: r.key, index, rule }))),
  };
}

const isEmptyRule = (r: RoutingDraft) => r.chat_keywords.length + r.content_keywords.length + r.scoped_rules.length === 0;
/** Drops unsaved rules that hold nothing, so undoing an edit leaves no change behind. Saved ones stay: other data names them. */
const dropEmptyNew = (list: RoutingDraft[]) => list.filter((r) => r.bucket || !isEmptyRule(r));

/** Applies `fn` to the rule that takes additions for a workspace: its first ordinary one, else its first, else a new one. */
function editTargetRule(list: RoutingDraft[], workspace: DomainId, fn: (r: RoutingDraft) => RoutingDraft): RoutingDraft[] {
  const own = list.filter((r) => r.workspace === workspace);
  const target = own.find((r) => !r.is_default) ?? own[0];
  return target ? list.map((r) => (r === target ? fn(r) : r)) : [...list, fn(newRoutingRule(workspace))];
}

/** Adds a chat name, keyword or regex to a workspace, unless one of its rules has it already. */
export function addPattern(list: RoutingDraft[], workspace: DomainId, field: PatternField, value: string): RoutingDraft[] {
  const key = patternKey(value);
  if (list.some((r) => r.workspace === workspace && r[field].some((p) => patternKey(p) === key))) return list;
  return editTargetRule(list, workspace, (r) => ({ ...r, [field]: [...r[field], value] }));
}

/** Takes a pattern out of every rule whose workspace `inWorkspace` accepts. */
function withoutPattern(list: RoutingDraft[], inWorkspace: (id: DomainId) => boolean, field: PatternField, value: string): RoutingDraft[] {
  const key = patternKey(value), isValue = (p: string) => patternKey(p) === key;
  return dropEmptyNew(list.map((r) => (inWorkspace(r.workspace) && r[field].some(isValue) ? { ...r, [field]: r[field].filter((p) => !isValue(p)) } : r)));
}
export const removePattern = (list: RoutingDraft[], workspace: DomainId, field: PatternField, value: string): RoutingDraft[] =>
  withoutPattern(list, (id) => id === workspace, field, value);

/** Puts a listed chat into a workspace; its exact name leaves the other workspaces, so it is not claimed twice. */
export const assignChat = (list: RoutingDraft[], workspace: DomainId, chat: string): RoutingDraft[] =>
  addPattern(withoutPattern(list, (id) => id !== workspace, "chat_keywords", chat), workspace, "chat_keywords", chat);

export const addCombined = (list: RoutingDraft[], workspace: DomainId): RoutingDraft[] =>
  editTargetRule(list, workspace, (r) => ({ ...r, scoped_rules: [...r.scoped_rules, { chat_keywords: [], content_keywords: [] }] }));

/** Changes one combined condition; `null` removes it. */
export function editCombined(list: RoutingDraft[], ruleKey: string, index: number, fn: ((rule: ScopedRule) => ScopedRule) | null): RoutingDraft[] {
  return dropEmptyNew(list.map((r) => {
    if (r.key !== ruleKey) return r;
    const scoped_rules = fn ? r.scoped_rules.map((rule, i) => (i === index ? fn(rule) : rule)) : r.scoped_rules.filter((_, i) => i !== index);
    return { ...r, scoped_rules };
  }));
}

export const routingPayload = (list: RoutingDraft[]): WechatRoutingEntry[] =>
  list.map(({ key: _key, bucket, ...rest }) => (bucket ? { bucket, ...rest } : rest));

/** BucketsConfig view of the routing draft for local classification (`classifyLocal`, routing-change preview). */
export function bucketsFromRouting(list: RoutingDraft[]): BucketsConfig {
  return {
    default_bucket: list.find((e) => e.is_default)?.key ?? "",
    buckets: Object.fromEntries(list.map((e) => [e.key, {
      domain: e.workspace, chat_keywords: e.chat_keywords, content_keywords: e.content_keywords, scoped_rules: e.scoped_rules,
    }])),
  };
}

export const routingKey = (list: RoutingDraft[]) => stableStringify(routingPayload(list));

/** `<workspace>-<kind>`, then `-2`, `-3`…; valid per `sources::valid_connection_id` (lowercase, digits, `-`, ≤ 48). */
export function newConnectionId(workspace: DomainId, kind: string, taken: string[]): string {
  const clean = (s: string) => s.toLowerCase().replace(/[^a-z0-9-]+/g, "-").replace(/-+/g, "-").replace(/^-+|-+$/g, "");
  const base = (clean(`${workspace}-${kind}`) || clean(kind) || "source").slice(0, 44).replace(/-+$/, "");
  const lc = new Set(taken.map((t) => t.toLowerCase()));
  if (!lc.has(base)) return base;
  for (let i = 2; i < 1000; i++) if (!lc.has(`${base}-${i}`)) return `${base}-${i}`;
  return `${base.slice(0, 40)}-${Date.now().toString(36).slice(-6)}`;
}

/** Whether `conn` may live in `workspace`: one feishu / wecom / mail per workspace, and never two primaries. */
export function workspaceAllowed(conn: ConnectionDraft, workspace: DomainId, all: ConnectionDraft[], multiKinds: Set<string>): boolean {
  const same = all.filter((o) => o.id !== conn.id && o.kind === conn.kind && o.workspace === workspace);
  if (same.length === 0) return true;
  if (!multiKinds.has(conn.kind)) return false;
  return !(conn.primary && same.some((o) => o.primary));
}

export const isConnectionDirty = (c: ConnectionDraft, saved: ConnectionDraft | undefined) =>
  !saved || stableStringify(c) !== stableStringify(saved);

const isBlankConfigValue = (v: unknown) =>
  v === undefined || v === null || (typeof v === "string" && !v.trim()) || (Array.isArray(v) && v.length === 0);

/** Whether a freshly added connection still matches its initial baseline (treating blank inputs as empty). */
export function isUntouchedConnection(c: ConnectionDraft, baseline: ConnectionDraft): boolean {
  if (c.id !== baseline.id || c.kind !== baseline.kind || c.workspace !== baseline.workspace) return false;
  if (c.label.trim() !== baseline.label.trim()) return false;
  const keys = new Set([...Object.keys(baseline.config), ...Object.keys(c.config)]);
  for (const k of keys) {
    const a = baseline.config[k], b = c.config[k];
    if (isBlankConfigValue(a) && isBlankConfigValue(b)) continue;
    if (stableStringify(a) !== stableStringify(b)) return false;
  }
  return true;
}

/** Keyed by position, so the saved copy and the draft made from the same config match; the path being edited is the one
 *  written in the file, not the resolved one. */
export const reposFromConfig = (repos: RepoConfig[]): RepoDraft[] => repos.map((r, i) => ({
  key: `repo:${i}`, workspace: r.workspace, name: r.name, path: r.stored_path, stored_path: r.stored_path, keywords: [...r.keywords], about: r.about,
  cnb_repo: r.cnb_repo, edit_mode: r.edit_mode, has_verify: r.has_verify, facts: { path: r.stored_path, exists: r.exists, is_git: r.is_git, resolved: r.path },
}));

export const newRepo = (workspace: DomainId, prefill?: Partial<RepoDraft>): RepoDraft => ({
  name: "", path: "", keywords: [], about: "", cnb_repo: null, edit_mode: null, has_verify: false, ...prefill, key: `${NEW_KEY}${++seq}`, workspace,
});

export const repoPayload = (r: RepoDraft): RepoPayload => ({
  workspace: r.workspace, name: r.name.trim() || pathName(r.path), path: r.path.trim(), ...(r.stored_path === undefined ? {} : { stored_path: r.stored_path }),
  keywords: r.keywords, about: r.about.trim(), cnb_repo: r.cnb_repo?.trim() || null, edit_mode: r.edit_mode,
});

export const isRepoDirty = (r: RepoDraft, saved: RepoDraft | undefined) => !saved || stableStringify(repoPayload(r)) !== stableStringify(repoPayload(saved));

/** Last folder name of a path. */
export const pathName = (path: string) => path.trim().replace(/[\\/]+$/, "").split(/[\\/]/).pop() ?? "";
const normPath = (path: string) => path.trim().replace(/(.)[\\/]+$/, "$1");
/** Spellings of a repository's folder: as entered and, while known, resolved. */
export const repoPaths = (r: RepoDraft): string[] => [r.path, ...(r.facts?.path === r.path && r.facts.resolved ? [r.facts.resolved] : [])].map(normPath);

export function repoPathError(r: RepoDraft, all: RepoDraft[]): "required" | "relative" | "duplicate" | null {
  if (!r.path.trim()) return "required";
  if (!/^(\/|~\/|[A-Za-z]:[\\/]|\\\\)/.test(r.path.trim())) return "relative";
  const mine = repoPaths(r);
  return all.some((o) => o.key !== r.key && o.workspace === r.workspace && o.path.trim() && repoPaths(o).some((p) => mine.includes(p))) ? "duplicate" : null;
}

/** Tab of the Sources page: everything, or one workspace of the draft. */
export type ConfigScope = "all" | DomainId;

/** Tabs with unsaved changes. A workspace: its own entry, its connections or repositories (incl. removed or moved away) or its
 *  routing rules differ from the saved config. "all": the shared WeChat parameters / privacy policy differ (`sharedDirty`). */
export function dirtyScopes(saved: ConfigDraft, draft: ConfigDraft, sharedDirty: boolean): Set<ConfigScope> {
  const out = new Set<ConfigScope>(sharedDirty ? ["all"] : []);
  const savedConns = new Map(saved.connections.map((c) => [c.id, c])), draftConns = new Map(draft.connections.map((c) => [c.id, c]));
  const savedRepos = new Map(saved.repos.map((r) => [r.key, r])), draftRepos = new Map(draft.repos.map((r) => [r.key, r]));
  const rulesOf = (d: ConfigDraft, id: DomainId) => routingKey(d.routing.filter((r) => r.workspace === id));
  for (const dom of draft.domains) {
    const base = saved.domains.find((d) => d.id === dom.id);
    if (!base || stableStringify(base) !== stableStringify(dom)
      || draft.connections.some((c) => c.workspace === dom.id && isConnectionDirty(c, savedConns.get(c.id)))
      || saved.connections.some((c) => c.workspace === dom.id && draftConns.get(c.id)?.workspace !== dom.id)
      || draft.repos.some((r) => r.workspace === dom.id && isRepoDirty(r, savedRepos.get(r.key)))
      || saved.repos.some((r) => r.workspace === dom.id && draftRepos.get(r.key)?.workspace !== dom.id)
      || rulesOf(saved, dom.id) !== rulesOf(draft, dom.id)) out.add(dom.id);
  }
  return out;
}
