import type { DomainRegistry } from "../../domains";
import type {
  BucketsConfig, ConnectionInfo, ConnectionPayload, DomainConfig, DomainId, RulesPolicy, WechatConfig, WechatRoutingEntry,
} from "../../types";
import { cloneJson as clone, stableStringify } from "../../utils/common";

// Draft model behind the Sources / Workspaces settings panels (GET/POST /api/config, Phase 3 contract).

/** One connection being edited: `config` carries `enabled` because the collector editors read the on/off state from it. */
export interface ConnectionDraft {
  id: string; kind: string; label: string; workspace: DomainId; primary: boolean; config: Record<string, unknown>;
}
/** One WeChat routing rule; `key` is the hidden bucket name (or a local placeholder for a rule not saved yet). */
export interface RoutingDraft extends WechatRoutingEntry { key: string; }
export interface ConfigDraft {
  domains: DomainConfig[]; connections: ConnectionDraft[]; wechat: WechatConfig; routing: RoutingDraft[]; policy: RulesPolicy;
}

/** Prefix for local keys of unsaved routing rules (never numeric, so object key order stays insertion order). */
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
