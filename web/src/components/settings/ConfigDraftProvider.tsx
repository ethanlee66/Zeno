import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { RefreshCw } from "lucide-react";
import { ApiError, apiErrorText, fetchConfig, fetchRules, saveConfig, triggerSync } from "../../api";
import { settingsSectionRequest } from "../../configBus";
import type { ConfigResponseWithWechat } from "../../configTypes";
import { isSingleSpace, useReloadDomains, type DomainRegistry } from "../../domains";
import { tr, useT } from "../../i18n";
import type { CollectorSchemaEntry, DomainId, WechatField } from "../../types";
import { clearDomainReposCache, cloneJson as clone, errMsg, stableStringify } from "../../utils/common";
import { normalizePolicy, patternError } from "../../utils/rules";
import type { ToastFn } from "../../utils/useTodoActions";
import { StatusDot } from "../FormBits";
import { mailAdjustField } from "../sources/MailAccountsEditor";
import { objectListError, type Item } from "../sources/ObjectListEditor";
import { Button, useConfirm } from "../ui";
import type { PrivacyFocusRequest } from "../wechat/PrivacyEditor";
import { editableWechatFields, pluginCollects, routingChanges, wechatClientError, wechatDirty as isWechatDirty, wechatPatch } from "../wechat/routing";
import { registryOf, type ConfirmFn } from "../wechat/shared";
import type { WechatTab } from "../wechat/WechatSourceCard";
import type { RecentChatsState } from "../wechat/WechatTestTool";
import { ErrorAlert } from "./formBits";
import {
  bucketsFromRouting, connectionFromInfo, connectionPayload, dirtyScopes as dirtyScopesOf, isConnectionDirty, isRepoDirty, pathName, repoPathError, repoPayload, reposFromConfig,
  routingFromEntries, routingKey, routingPayload, sortRouting, type ConfigDraft, type ConfigScope, type ConnectionDraft, type RepoDraft,
} from "./model";

// One draft + one save for the Sources settings page: connections, WeChat, repositories and workspaces (independent saves would race
// on `expected_versions`).

type LoadState = "loading" | "ok" | "missing" | "error";
export interface SaveError {
  code: string; message: string; field?: string;
  domainId?: DomainId; connectionId?: string; routingKey?: string; repoKey?: string; target?: "wechat" | "routing";
}
/** Ask the page to bring something into view (save error, "unsaved" shortcut). */
export type RevealRequest =
  | { kind: "domain"; id: DomainId; seq: number }
  | { kind: "connection"; id: string; seq: number }
  /** A workspace's repository list; with `repoKey`, that repository's dialog. */
  | { kind: "repos"; workspace: DomainId; repoKey?: string; seq: number }
  | { kind: "wechat"; tab?: WechatTab; routingKey?: string; seq: number };
type RevealTarget = RevealRequest extends infer R ? R extends RevealRequest ? Omit<R, "seq"> : never : never;

interface Dirty { domains: boolean; connections: boolean; wechat: boolean; routing: boolean; policy: boolean; repos: boolean; any: boolean; }

interface ConfigDraftValue {
  cfg: ConfigResponseWithWechat | null; draft: ConfigDraft | null; loadState: LoadState; loadError: string;
  load: () => Promise<boolean>; edit: (fn: (next: ConfigDraft) => void) => void;
  dirty: Dirty; saving: boolean; saveError: SaveError | null; setSaveError: (e: SaveError | null) => void;
  save: (confirmDefault?: boolean, routingConfirmed?: boolean) => Promise<boolean>; discard: () => void; handleReload: () => Promise<void>;
  reloadFromServer: () => Promise<void>;
  /** After a server-side change outside the draft (workspace merge): show its notices, reload config + registries. */
  refreshAfterExternalChange: (notices: string[]) => Promise<void>;
  notices: string[]; setNotices: (n: string[]) => void;
  confirm: ConfirmFn; savedRegistry: DomainRegistry; draftRegistry: DomainRegistry;
  multiKinds: Set<string>; savedConnections: Map<string, ConnectionDraft>; savedRepos: Map<string, RepoDraft>;
  wechatFields: WechatField[]; vaultAvailable: boolean; recent: RecentChatsState; loadRecent: (collect?: boolean) => Promise<void>;
  defaultConfirmed: boolean; setDefaultConfirmed: (v: boolean) => void;
  reveal: RevealRequest | null; requestReveal: (target: RevealTarget) => void;
  /** Active tab; "all" whenever the picked workspace is gone or there is only one space. */
  scope: ConfigScope; setScope: (s: ConfigScope) => void; dirtyScopes: Set<ConfigScope>;
  wechatExpanded: boolean; setWechatExpanded: (v: boolean) => void; wechatTab: WechatTab; setWechatTab: (t: WechatTab) => void;
  focusPattern: PrivacyFocusRequest | null; setFocusPattern: (f: PrivacyFocusRequest | null) => void;
}

const Ctx = createContext<ConfigDraftValue | null>(null);

export function useConfigDraft(): ConfigDraftValue {
  const v = useContext(Ctx);
  if (!v) throw new Error("useConfigDraft outside ConfigDraftProvider");
  return v;
}

function draftFromConfig(c: ConfigResponseWithWechat): ConfigDraft {
  return {
    domains: clone(c.domains), connections: c.connections.map(connectionFromInfo), wechat: clone(c.wechat),
    routing: routingFromEntries(c.wechat_routing),
    policy: normalizePolicy(c.policy), repos: reposFromConfig(c.repos),
  };
}

/** Map a server `field` path onto the draft (`connections[i]…` / `wechat_routing[i]…` / `domains[i]…` / `repos[i]…`; a
 *  `buckets.<name>` path names a stored rule that a domain save or the final routing check rejected). */
function locateField(field: string | undefined, sent: { domains: ConfigDraft["domains"]; connections: ConnectionDraft[]; routing: ConfigDraft["routing"]; repos: RepoDraft[] }): Omit<SaveError, "code" | "message"> {
  if (!field) return {};
  if (/^(wechat|policy)(\.|$)/.test(field)) return { target: "wechat", field: field.replace(/\[\d+\]$/, "") };
  const cm = field.match(/^connections\[(\d+)\](?:\.(.+))?$/);
  if (cm) {
    const conn = sent.connections[Number(cm[1])];
    return conn ? { connectionId: conn.id, field: cm[2] ?? "" } : {};
  }
  const rm = field.match(/^wechat_routing\[(\d+)\](?:\.(.+))?$/);
  if (rm) return { target: "routing", routingKey: sent.routing[Number(rm[1])]?.key, field: rm[2]?.replace(/\[\d+\].*$/, "") ?? "" };
  if (/^(wechat_routing|buckets)(\.|$)/.test(field)) {
    const name = field.startsWith("buckets.") ? field.slice(8) : "";
    const hit = name ? sent.routing.find((r) => r.bucket && (name === r.bucket || name.startsWith(`${r.bucket}.`) || name.startsWith(`${r.bucket}[`))) : undefined;
    const rest = hit?.bucket && name.length > hit.bucket.length ? name.slice(hit.bucket.length + 1).replace(/\[\d+\].*$/, "") : "";
    return { target: "routing", routingKey: hit?.key, field: rest };
  }
  const pm = field.match(/^repos\[(\d+)\](?:\.(.+))?$/);
  if (pm) return { repoKey: sent.repos[Number(pm[1])]?.key, field: pm[2]?.replace(/\[\d+\]$/, "") };
  const dm = field.match(/^domains\[(\d+)\](?:\.(.+))?$/);
  if (dm) return { domainId: sent.domains[Number(dm[1])]?.id, field: dm[2]?.replace(/\[\d+\]$/, "") };
  return {};
}

/** Tab of the WeChat card that shows a save error's field; undefined = no tab of its own (the card header or its error line). */
function wechatErrorTab(field = ""): WechatTab | undefined {
  if (field.startsWith("policy.")) return "privacy";
  if (/^wechat\.plugin(\.|$)/.test(field)) return "plugin";
  if (field.startsWith("wechat.") && field !== "wechat.enabled") return "advanced";
  return undefined;
}

export function ConfigDraftProvider({ onToast, onChanged, onDirtyChange, children }: {
  onToast: ToastFn; onChanged?: () => void; onDirtyChange?: (dirty: boolean) => void; children: ReactNode;
}) {
  const reloadDomains = useReloadDomains();
  const [cfg, setCfg] = useState<ConfigResponseWithWechat | null>(null), [draft, setDraft] = useState<ConfigDraft | null>(null);
  const [loadState, setLoadState] = useState<LoadState>("loading"), [loadError, setLoadError] = useState("");
  const [saving, setSaving] = useState(false), [saveError, setSaveError] = useState<SaveError | null>(null);
  const [notices, setNotices] = useState<string[]>([]);
  const [defaultConfirmed, setDefaultConfirmed] = useState(false);
  const [recent, setRecent] = useState<RecentChatsState>({ state: "idle", chats: [] });
  const [reveal, setReveal] = useState<RevealRequest | null>(null);
  const [pickedScope, setScope] = useState<ConfigScope>("all");
  const [wechatExpanded, setWechatExpanded] = useState(false), [wechatTab, setWechatTab] = useState<WechatTab>("privacy");
  const [focusPattern, setFocusPattern] = useState<PrivacyFocusRequest | null>(null);
  const { confirm, dialog: confirmDialog } = useConfirm();
  const td = useT().settings.domains, trepo = useT().settings.workspaces.repo;
  const revealSeq = useRef(0);

  const applyConfig = (next: ConfigResponseWithWechat) => { setCfg(next); setDraft(draftFromConfig(next)); setDefaultConfirmed(false); };
  const load = useCallback(async () => {
    try {
      const res = (await fetchConfig()) as ConfigResponseWithWechat;
      if (!res.ok || !Array.isArray(res.domains)) throw new ApiError(res.error || tr().settings.domains.loadDomainsFailed, 0, res);
      applyConfig({ ...res, policy: normalizePolicy(res.policy) });
      setLoadState("ok"); setLoadError("");
      return true;
    } catch (err) {
      setLoadState((s) => (s === "ok" ? s : err instanceof ApiError && (err.status === 404 || err.status === 0) ? "missing" : "error"));
      setLoadError(errMsg(err, tr().settings.domains.loadFailed));
      return false;
    }
  }, []);
  useEffect(() => { void load(); }, [load]);

  /** `collect`: sync WeChat first. A collector plugin's chats only change with a sync; reading the list again does not ask it. */
  const loadRecent = useCallback(async (collect = false) => {
    setRecent((r) => ({ ...r, state: "loading", collecting: collect, error: undefined }));
    try {
      const res = collect ? await triggerSync("wechat") : null;
      const failed = res && !res.ok ? apiErrorText(res, res.stderr || tr().settings.domains.recentFailed) : undefined;
      const rules = await fetchRules();
      setRecent({ state: "ok", chats: rules.recent_chats ?? [], plugin: rules.plugin, error: failed });
    }
    catch (err) { setRecent((r) => ({ ...r, state: "error", error: errMsg(err, tr().settings.domains.recentFailed) })); }
  }, []);

  const savedRegistry = useMemo(() => registryOf(cfg?.domains ?? []), [cfg?.domains]);
  const draftRegistry = useMemo(() => registryOf(draft?.domains ?? []), [draft?.domains]);
  const multiKinds = useMemo(() => new Set(cfg?.multi_instance_kinds ?? []), [cfg?.multi_instance_kinds]);
  const vaultAvailable = cfg?.capabilities.wechat_vault !== false;
  const wechatFields = useMemo(() => editableWechatFields(cfg?.wechat_schema.fields, vaultAvailable), [cfg?.wechat_schema, vaultAvailable]);
  const savedDraft = useMemo(() => (cfg ? draftFromConfig(cfg) : null), [cfg]);
  const savedConnections = useMemo(() => new Map((savedDraft?.connections ?? []).map((c) => [c.id, c])), [savedDraft]);
  const savedRepos = useMemo(() => new Map((savedDraft?.repos ?? []).map((r) => [r.key, r])), [savedDraft]);

  const dirty: Dirty = useMemo(() => {
    const d = {
      domains: !!(cfg && draft && stableStringify(cfg.domains) !== stableStringify(draft.domains)),
      connections: !!(savedDraft && draft && (savedDraft.connections.length !== draft.connections.length
        || draft.connections.some((c, i) => savedDraft.connections[i]?.id !== c.id || isConnectionDirty(c, savedConnections.get(c.id))))),
      wechat: !!(cfg && draft && isWechatDirty(wechatFields, cfg.wechat, draft.wechat)),
      routing: !!(savedDraft && draft && routingKey(savedDraft.routing) !== routingKey(draft.routing)),
      policy: !!(cfg && draft && stableStringify(normalizePolicy(cfg.policy)) !== stableStringify(draft.policy)),
      repos: !!(savedDraft && draft && (savedDraft.repos.length !== draft.repos.length || draft.repos.some((r) => isRepoDirty(r, savedRepos.get(r.key))))),
    };
    return { ...d, any: d.domains || d.connections || d.wechat || d.routing || d.policy || d.repos };
  }, [cfg, draft, savedDraft, savedConnections, savedRepos, wechatFields]);

  const sharedDirty = dirty.wechat || dirty.policy;
  const dirtyScopes = useMemo(() => (savedDraft && draft ? dirtyScopesOf(savedDraft, draft, sharedDirty) : new Set<ConfigScope>()), [savedDraft, draft, sharedDirty]);
  const scope: ConfigScope = draft && !isSingleSpace(draft.domains) && draft.domains.some((d) => d.id === pickedScope) ? pickedScope : "all";

  useEffect(() => { onDirtyChange?.(dirty.any); }, [dirty.any, onDirtyChange]);
  useEffect(() => {
    if (!dirty.any) return;
    const h = (e: BeforeUnloadEvent) => e.preventDefault();
    window.addEventListener("beforeunload", h);
    return () => window.removeEventListener("beforeunload", h);
  }, [dirty.any]);

  // Current draft / tab for `requestReveal`, which is stable and may run long after the render that captured it.
  const latest = useRef({ draft, scope });
  latest.current = { draft, scope };
  const requestReveal = useCallback((target: RevealTarget) => {
    settingsSectionRequest.emit("sources");
    // Switch to the tab that renders the target first: other tabs' content isn't mounted.
    const { draft: cur, scope: tab } = latest.current;
    if (target.kind === "domain") setScope(target.id);
    else if (target.kind === "repos") setScope(target.workspace); // "all" shows no repositories
    else if (target.kind === "connection") {
      const ws = cur?.connections.find((c) => c.id === target.id)?.workspace;
      if (tab !== "all" && ws) setScope(ws);
    } else {
      const ws = tab !== "all" && target.routingKey ? cur?.routing.find((r) => r.key === target.routingKey)?.workspace : undefined;
      const inTab = ws !== undefined && Boolean(cur?.domains.some((d) => d.id === ws));
      setScope(inTab ? ws : "all");
      if (!inTab) { setWechatExpanded(true); if (target.tab) setWechatTab(target.tab); }
    }
    // Let the section and tab become visible before the page scrolls / opens a dialog.
    window.requestAnimationFrame(() => setReveal({ ...target, seq: ++revealSeq.current } as RevealRequest));
  }, []);

  // Edits are ignored from the moment a save request goes out until the reply has been applied: a successful save
  // replaces the draft with the server copy, which would silently drop anything typed in between. The page and edit
  // dialogs disable their fields while `saving`; this ref also covers the gap before that re-render.
  const saveInFlight = useRef(false);
  const edit = useCallback((fn: (next: ConfigDraft) => void) => {
    if (saveInFlight.current) return;
    setDraft((prev) => {
      if (!prev) return prev;
      // `fn` may reassign or mutate the (copied) arrays but never the objects in them; an untouched list keeps its
      // reference so memos keyed on it (`draftRegistry`, discovery services) don't recompute on every keystroke.
      const domains = [...prev.domains], connections = [...prev.connections], repos = [...prev.repos];
      const next: ConfigDraft = { domains, connections, wechat: prev.wechat, routing: prev.routing, policy: prev.policy, repos };
      fn(next);
      const same = <T,>(a: T[], b: T[]) => a.length === b.length && a.every((x, i) => x === b[i]);
      if (next.domains === domains && same(domains, prev.domains)) next.domains = prev.domains;
      if (next.connections === connections && same(connections, prev.connections)) next.connections = prev.connections;
      if (next.repos === repos && same(repos, prev.repos)) next.repos = prev.repos;
      return next;
    });
    setSaveError((e) => (e?.code === "conflict" ? e : null));
  }, []);

  function clientError(d: ConfigDraft): SaveError | null {
    for (const dom of d.domains) {
      if (!dom.label.trim()) return { code: "invalid", message: td.err.labelEmpty(dom.id), domainId: dom.id, field: "label" };
      if (!/^#[0-9a-fA-F]{6}$/.test(dom.color)) return { code: "invalid", message: td.err.colorInvalid(dom.label), domainId: dom.id, field: "color" };
    }
    if (d.domains.filter((x) => x.is_default).length !== 1) return { code: "invalid", message: td.err.oneDefault };
    const schema: Record<string, CollectorSchemaEntry> = cfg?.collector_schema ?? {};
    for (const c of d.connections) {
      const val = c.config;
      for (const f of schema[c.kind]?.fields ?? []) {
        // Feishu `streams` has its own editor, which only adds valid entries.
        if (f.type !== "object_list" || f.key === "streams" || !Array.isArray(val[f.key])) continue;
        const items = val[f.key] as Item[];
        const e = objectListError(f, items, val.enabled === true, c.kind === "mail" ? mailAdjustField : undefined);
        if (e) return { code: "invalid", message: td.collectorError(c.label || schema[c.kind]?.label || c.kind, e.message), connectionId: c.id, field: `config.${f.key}[${e.index}].${e.key}` };
        if (c.kind === "mail") {
          for (const [idx, acct] of items.entries()) {
            const rawUrl = typeof acct.ews_url === "string" ? acct.ews_url.trim() : "";
            if (!rawUrl) continue;
            let valid = false;
            try { const u = new URL(rawUrl); valid = u.protocol === "https:" && Boolean(u.hostname) && !u.username && !u.password; } catch { valid = false; }
            if (!valid) return { code: "invalid", message: td.err.ewsUrl(String(acct.id || idx + 1)), connectionId: c.id, field: `config.${f.key}[${idx}].ews_url` };
          }
        }
      }
    }
    // Only when changed: an entry that was already off in the file must not block unrelated saves.
    for (const r of dirty.repos ? d.repos : []) {
      const e = repoPathError(r, d.repos);
      if (e) return { code: "invalid", message: trepo.pathErrors[e], repoKey: r.key, field: "path" };
    }
    for (const r of d.routing) {
      for (const key of ["chat_keywords", "content_keywords"] as const) {
        for (const kw of r[key]) {
          const e = patternError(kw);
          if (e) return { code: "invalid", message: td.err.routingKeyword(kw, e), target: "routing", routingKey: r.key, field: key };
        }
      }
      for (const rule of r.scoped_rules) {
        for (const kw of [...rule.chat_keywords, ...rule.content_keywords]) {
          const e = patternError(kw);
          if (e) return { code: "invalid", message: td.err.routingKeyword(kw, e), target: "routing", routingKey: r.key, field: "scoped_rules" };
        }
      }
    }
    for (const kw of d.policy.deny_chats) {
      const e = patternError(kw);
      if (e) return { code: "invalid", message: td.err.denyEntry(kw, e), target: "wechat", field: "policy.deny_chats" };
    }
    // Only when changed: it is not sent otherwise, and a hand-edited file must not block unrelated saves.
    const wx = dirty.wechat ? wechatClientError(wechatFields, d.wechat) : null;
    return wx ? { code: "invalid", message: wx.message, target: "wechat", field: `wechat.${wx.key}` } : null;
  }

  function fail(err: SaveError) {
    setSaveError(err);
    if (err.domainId) requestReveal({ kind: "domain", id: err.domainId });
    else if (err.connectionId) requestReveal({ kind: "connection", id: err.connectionId });
    else if (err.repoKey) requestReveal({ kind: "repos", workspace: draft?.repos.find((r) => r.key === err.repoKey)?.workspace ?? "", repoKey: err.repoKey });
    else if (err.target === "routing") requestReveal({ kind: "wechat", tab: "routing", routingKey: err.routingKey });
    else if (err.target === "wechat") requestReveal({ kind: "wechat", tab: wechatErrorTab(err.field) });
  }

  async function save(confirmDefault = false, routingConfirmed = false): Promise<boolean> {
    if (!cfg || !draft || !savedDraft || saving) return false;
    const local = clientError(draft);
    if (local) { fail(local); return false; }
    if (!routingConfirmed && (dirty.routing || dirty.policy || dirty.domains)) {
      const changes = routingChanges(
        recent.state === "ok" ? recent.chats.map((c) => c.chat_name) : [],
        { buckets: bucketsFromRouting(sortRouting(savedDraft.routing, savedRegistry)), policy: normalizePolicy(cfg.policy), registry: savedRegistry },
        { buckets: bucketsFromRouting(sortRouting(draft.routing, draftRegistry)), policy: draft.policy, registry: draftRegistry },
      );
      if (changes.length > 0) {
        const shown = changes.slice(0, 12).map((c) => `· ${c.chat} → ${c.from} → ${c.to}`);
        if (changes.length > shown.length) shown.push(td.routing.more(changes.length));
        const ok = await confirm({ title: td.routing.title(changes.length), description: td.routing.description(shown, recent.state === "ok"), confirmText: td.routing.confirm });
        if (!ok) return false;
      }
    }
    // `wechat_routing` goes out sorted by workspace; error paths (`wechat_routing[i]`) index into what was sent.
    const sentRouting = sortRouting(draft.routing, draftRegistry);
    const sent = { domains: draft.domains, connections: draft.connections, routing: sentRouting, repos: draft.repos };
    const baselineDefault = cfg.domains.find((d) => d.is_default)?.id, draftDefault = draft.domains.find((d) => d.is_default)?.id;
    const payload: Parameters<typeof saveConfig>[0] = { expected_versions: { ...cfg.versions } };
    // A `builtin` registry (zero-config root) stays file-less until it actually changes.
    if (dirty.domains) payload.domains = draft.domains;
    if (dirty.connections) payload.connections = draft.connections.map((c) => connectionPayload(c, savedConnections.has(c.id)));
    if (dirty.wechat) payload.wechat = wechatPatch(wechatFields, cfg.wechat, draft.wechat);
    if (dirty.routing) payload.wechat_routing = routingPayload(sentRouting);
    if (dirty.policy) payload.policy = draft.policy;
    if (dirty.repos) payload.repos = draft.repos.map(repoPayload);
    if (baselineDefault !== draftDefault && (confirmDefault || defaultConfirmed)) payload.confirm_default_change = true;
    const broken = (payload.wechat_routing && cfg.buckets_error ? td.brokenBuckets(cfg.buckets_error) : "") || (payload.policy && cfg.policy_error ? td.brokenPolicy(cfg.policy_error) : "");
    if (broken) { fail({ code: "invalid", target: "wechat", message: td.brokenHint(broken) }); return false; }
    if (payload.repos && cfg.repos_error) { fail({ code: "invalid", message: td.brokenHint(td.brokenRepos(cfg.repos_error)) }); return false; }

    setSaving(true); setSaveError(null);
    saveInFlight.current = true;
    try {
      const res = await saveConfig(payload);
      if (res.ok) {
        setNotices(res.notices);
        clearDomainReposCache();
        if (!(await load())) {
          applyConfig({
            ...cfg, versions: { ...cfg.versions, ...res.versions }, domains: res.domains,
            connections: res.connections, wechat_routing: res.wechat_routing,
            policy: normalizePolicy(res.policy), wechat: draft.wechat, repos: res.repos,
          });
        }
        // A plugin that was just switched on or changed collects now, not at the next scheduled sync.
        if (dirty.wechat && pluginCollects(wechatFields, draft.wechat)) void loadRecent(true);
        else if (recent.state === "ok") void loadRecent();
        void reloadDomains(); onChanged?.(); onToast(td.saved);
        return true;
      }
      if (res.code === "confirm_required") {
        const from = cfg.domains.find((d) => d.id === baselineDefault)?.label ?? td.currentDefault;
        const to = draft.domains.find((d) => d.id === draftDefault)?.label ?? draftDefault ?? td.newDefault;
        if (await confirm({ title: td.defaultChange.title(to), description: td.defaultChange.description(from, to), confirmText: td.defaultChange.confirm })) {
          setDefaultConfirmed(true); setSaving(false); saveInFlight.current = false; return await save(true, true);
        }
        return false;
      }
      if (res.code === "conflict") { setSaveError({ code: "conflict", message: apiErrorText(res, td.conflict) }); return false; }
      fail({ code: res.code, message: apiErrorText(res, td.saveFailed), ...locateField(res.field, sent) });
      return false;
    } catch (err) {
      const msg = errMsg(err, td.saveError);
      setSaveError({ code: "error", message: msg }); onToast(msg, { tone: "error" });
      return false;
    } finally { setSaving(false); saveInFlight.current = false; }
  }

  const reloadFromServer = async () => { setSaveError(null); const ok = await load(); onToast(ok ? td.reloaded : td.reloadFailed, ok ? undefined : { tone: "error" }); };
  const handleReload = async () => {
    if (dirty.any && !(await confirm({ title: td.reloadTitle, description: td.reloadDesc, confirmText: td.reloadConfirm, tone: "danger" }))) return;
    await reloadFromServer();
  };
  const refreshAfterExternalChange = async (next: string[]) => {
    setSaveError(null); setNotices(next);
    await load();
    if (recent.state === "ok") void loadRecent();
    void reloadDomains(); onChanged?.();
  };
  const discard = () => { if (cfg) setDraft(draftFromConfig(cfg)); setDefaultConfirmed(false); setSaveError(null); };

  const value: ConfigDraftValue = {
    cfg, draft, loadState, loadError, load, edit, dirty, saving, saveError, setSaveError, save, discard, handleReload, reloadFromServer, refreshAfterExternalChange,
    notices, setNotices, confirm, savedRegistry, draftRegistry, multiKinds, savedConnections, savedRepos,
    wechatFields, vaultAvailable, recent, loadRecent, defaultConfirmed, setDefaultConfirmed, reveal, requestReveal,
    scope, setScope, dirtyScopes,
    wechatExpanded, setWechatExpanded, wechatTab, setWechatTab, focusPattern, setFocusPattern,
  };
  return <Ctx.Provider value={value}>{confirmDialog}{children}</Ctx.Provider>;
}

/** Field label for a save error (`config.<key>` of a connection, routing / wechat / domain fields). */
function fieldName(err: SaveError, schema: Record<string, CollectorSchemaEntry>, kind?: string): string {
  const m = tr().settings.domains;
  const field = err.field ?? "";
  if (!field) return "";
  if (field.startsWith("policy.")) return m.wechatFieldLabels[field.slice(7)] ?? field;
  if (field.startsWith("wechat.")) return m.field.wechatParam(field.slice(7));
  if (err.target === "routing") return m.wechatFieldLabels[field] ?? "";
  if (err.connectionId) {
    if (!field.startsWith("config.")) return m.fieldLabels[field] ?? field;
    const key = field.slice(7).replace(/\[\d+\].*$/, "");
    return (kind && schema[kind]?.fields.find((f) => f.key === key)?.label) || key;
  }
  if (err.repoKey) return tr().settings.workspaces.repo.fieldLabels[field] ?? field;
  return m.fieldLabels[field] ?? field;
}

/** Sticky "unsaved" bar of the page; lists every pending change, whichever tab is open. */
export function ConfigSaveBar() {
  const { cfg, draft, dirty, saving, saveError, save, discard, reloadFromServer, requestReveal, setScope, savedConnections, savedRepos, wechatFields } = useConfigDraft();
  const td = useT().settings.domains, tw = useT().settings.workspaces;
  if (!cfg || !draft || (!dirty.any && !saveError)) return null;
  const conn = saveError?.connectionId ? draft.connections.find((c) => c.id === saveError.connectionId) : undefined;
  const repo = saveError?.repoKey ? draft.repos.find((r) => r.key === saveError.repoKey) : undefined;
  const where = saveError?.domainId
    ? td.errorWhere(draft.domains.find((x) => x.id === saveError.domainId)?.label ?? saveError.domainId, fieldName(saveError, cfg.collector_schema))
    : conn ? td.errorWhere(conn.label || cfg.collector_schema[conn.kind]?.label || conn.kind, fieldName(saveError!, cfg.collector_schema, conn.kind))
      : repo ? td.errorWhere(repo.name || pathName(repo.path) || tw.repo.addTitle, fieldName(saveError!, cfg.collector_schema))
      : saveError?.target ? td.sharedWechat(fieldName(saveError, cfg.collector_schema)) : "";
  const firstDirtyDomain = () => draft.domains.find((x) => { const b = cfg.domains.find((y) => y.id === x.id); return !b || stableStringify(b) !== stableStringify(x); })?.id
    ?? cfg.domains.find((b) => !draft.domains.some((x) => x.id === b.id))?.id;
  const firstDirtyConn = () => draft.connections.find((c) => isConnectionDirty(c, savedConnections.get(c.id)))?.id;
  const revealDirtyRepo = () => {
    const changed = draft.repos.find((r) => isRepoDirty(r, savedRepos.get(r.key)));
    const removed = changed ? undefined : [...savedRepos.values()].find((r) => !draft.repos.some((x) => x.key === r.key));
    const workspace = (changed ?? removed)?.workspace;
    if (workspace) requestReveal({ kind: "repos", workspace, repoKey: changed?.key });
  };
  const dirtyWechatTab = (): WechatTab | undefined => {
    const changed = wechatFields.filter((f) => f.key !== "enabled" && isWechatDirty([f], cfg.wechat, draft.wechat));
    if (changed.length === 0) return undefined;
    return changed.some((f) => f.key.startsWith("plugin.")) ? "plugin" : "advanced";
  };
  const targets: Array<{ label: string; onClick: () => void }> = [
    ...(dirty.domains ? [{ label: td.dirty.domains, onClick: () => { const id = firstDirtyDomain(); if (id && draft.domains.some((d) => d.id === id)) requestReveal({ kind: "domain", id }); else setScope("all"); } }] : []),
    ...(dirty.connections ? [{ label: td.dirty.sources, onClick: () => { const id = firstDirtyConn(); if (id) requestReveal({ kind: "connection", id }); else setScope("all"); } }] : []),
    ...(dirty.repos ? [{ label: tw.tab.repos, onClick: revealDirtyRepo }] : []),
    ...(dirty.wechat ? [{ label: td.dirty.wechat, onClick: () => requestReveal({ kind: "wechat", tab: dirtyWechatTab() }) }] : []),
    ...(dirty.routing ? [{ label: td.dirty.routing, onClick: () => requestReveal({ kind: "wechat", tab: "routing" }) }] : []),
    ...(dirty.policy ? [{ label: td.dirty.policy, onClick: () => requestReveal({ kind: "wechat", tab: "privacy" }) }] : []),
  ];
  return (
    <div className="sticky -bottom-4 z-10 -mx-4 -mb-4 border-t border-stone-200/90 bg-white/95 px-4 py-2.5 backdrop-blur sm:-bottom-5 sm:-mx-5 sm:-mb-5 sm:px-5">
      {saveError && (
        <ErrorAlert className="mb-2 py-2" right={saveError.code === "conflict" && <Button variant="secondary" size="xs" onClick={() => void reloadFromServer()}><RefreshCw className="h-3 w-3" />{td.reload}</Button>}>
          {saveError.code === "in_use" && <span className="font-semibold">{td.inUse}</span>}{saveError.message}
          {where && <span className="ml-1 text-rose-500">{where}</span>}
        </ErrorAlert>
      )}
      {dirty.any && (
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span className="inline-flex flex-wrap items-center gap-1.5 text-xs font-medium text-amber-700">
            <StatusDot warn />
            <span>{td.unsaved}</span>
            {targets.map((item, idx) => (
              <span key={item.label} className="inline-flex items-center gap-1.5">
                {idx > 0 && <span className="text-amber-400">·</span>}
                <button type="button" onClick={item.onClick} className="cursor-pointer underline decoration-amber-400/70 underline-offset-2 transition hover:text-amber-900 hover:decoration-amber-700">{item.label}</button>
              </span>
            ))}
          </span>
          <div className="flex items-center gap-1.5">
            <Button variant="secondary" size="sm" disabled={saving} onClick={discard}>{td.discard}</Button>
            <Button variant="primary" size="sm" disabled={saving} loading={saving} onClick={() => void save()}>{saving ? td.saving : td.save}</Button>
          </div>
        </div>
      )}
    </div>
  );
}

