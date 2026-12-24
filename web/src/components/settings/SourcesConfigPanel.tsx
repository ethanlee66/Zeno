import { useCallback, useEffect, useMemo, useState } from "react";
import { BookMarked, Plus, RefreshCw, ShieldCheck, TriangleAlert } from "lucide-react";
import { discoverSources, type SourceDiscovery } from "../../api";
import { DOM_CLS, domStyle, isSingleSpace } from "../../domains";
import { useT } from "../../i18n";
import type { DomainConfig, DomainId, RulesPolicy } from "../../types";
import type { ToastFn } from "../../utils/useTodoActions";
import { cloneJson as clone, stableStringify } from "../../utils/common";
import { classifyLocal } from "../../utils/rules";
import { ObsidianConfigCard } from "../notes/ObsidianConfigCard";
import { newCollectorValue } from "../sources/CollectorBlock";
import { SourceIcon } from "../SourceIcon";
import { Button } from "../ui";
import { applySelection, type AutoClassifySelection } from "../wechat/autoClassify";
import { boolField, pluginCollects } from "../wechat/routing";
import { useChatDirectory } from "../wechat/useChatDirectory";
import { WechatRoutingEditor } from "../wechat/WechatRoutingEditor";
import { WechatSourceCard } from "../wechat/WechatSourceCard";
import { WechatTestTool } from "../wechat/WechatTestTool";
import { ConfigSaveBar, useConfigDraft } from "./ConfigDraftProvider";
import { ConfigLoadFallback, ConfigNotices } from "./ConfigNotices";
import { AddSourceMenu, AddSourceMenuItem, ConnectionCard, ConnectionEditDialog, WorkspaceSelect } from "./ConnectionParts";
import { revealInScroller } from "./formBits";
import {
  assignChat as assignChatTo, bucketsFromRouting, isConnectionDirty, isRepoDirty, isUntouchedConnection, newConnectionId, newRepo, pathName, sortRouting, workspaceAllowed,
  type ConfigScope, type ConnectionDraft, type RepoDraft,
} from "./model";
import { RepoEditDialog, WorkspaceRepos } from "./RepoParts";
import { AddWorkspaceDialog, EMPTY_USAGE, WorkspaceCard, WorkspaceEditDialog } from "./WorkspaceDialogs";
import { SettingsTabBar } from "./SettingsTabBar";
import { WorkspaceMergeDialog } from "./WorkspaceMergeDialog";
import { WorkspaceTabBar, WorkspaceTabBody } from "./WorkspaceTab";

/** Order of the "add source" menu; unknown collector kinds from the schema follow. */
const KIND_ORDER = ["feishu", "wecom", "github", "cnb", "gitlab", "dingtalk", "mail"];
const compilePattern = (p: string) => { if (!p) return null; try { return new RegExp(p); } catch { return null; } };
const connCard = (id: string) => `[data-connection-card="${CSS.escape(id)}"]`;
const domainCard = (id: DomainId) => `[data-domain-card="${CSS.escape(id)}"]`;
/** Scroll to an element once the state set alongside (tab, dialog, expanded card) has rendered. */
const revealSoon = (selector: string) => window.setTimeout(() => revealInScroller(document.querySelector<HTMLElement>(selector)), 50);

/** The one dialog that is open; a single value so two can never stack. */
type OpenDialog = { kind: "connection"; id: string; freshBaseline?: ConnectionDraft } | { kind: "workspace"; id: DomainId } | { kind: "repo"; key: string } | { kind: "merge"; id: DomainId } | { kind: "add" };

/** Settings → 数据源: every connection, WeChat and Obsidian, plus (with isolated workspaces) one tab per workspace that
 *  shows only what belongs to it, including its local repositories. A single space sees the same page (with its
 *  repositories) without tabs, workspace pickers or routing. */
export function SourcesConfigPanel({ onToast }: { onToast: ToastFn }) {
  const ctx = useConfigDraft();
  const {
    cfg, draft, edit, dirty, saving, saveError, save, confirm, multiKinds, savedConnections, savedRepos, draftRegistry, reveal, requestReveal,
    recent, loadRecent, vaultAvailable, wechatExpanded, setWechatExpanded, wechatTab, setWechatTab, focusPattern, setFocusPattern, handleReload,
    scope, setScope, dirtyScopes, setDefaultConfirmed, wechatFields,
  } = ctx;
  const t = useT().settings.sources, td = useT().settings.domains, tw = useT().settings.workspaces, twx = useT().wechat;
  const directory = useChatDirectory(draft !== null && !isSingleSpace(draft.domains)); // the routing rules show what they catch
  const [dialog, setDialog] = useState<OpenDialog | null>(null), [addOpen, setAddOpen] = useState(false);
  const [discovery, setDiscovery] = useState<SourceDiscovery | null>(null);
  const [highlightRule, setHighlightRule] = useState<string | null>(null);
  const [reviewedChats, setReviewedChats] = useState<string[]>([]); // by AI auto-classify; kept here because its dialog unmounts with the tab

  const idPattern = useMemo(() => compilePattern(cfg?.id_pattern ?? ""), [cfg?.id_pattern]);
  const editingId = dialog?.kind === "connection" ? dialog.id : null;

  const services = useMemo(() => (draft?.connections ?? []).map((c) => (typeof c.config.keychain_service === "string" ? c.config.keychain_service.trim() : "")).filter(Boolean), [draft?.connections]);
  const servicesKey = services.join(",");
  const refreshDiscovery = useCallback(async () => {
    try { const res = await discoverSources(servicesKey ? servicesKey.split(",") : []); if (res?.ok) setDiscovery(res); } catch { /* ignore */ }
  }, [servicesKey]);
  // Memoized so the WeChat tester doesn't reclassify every recent chat on unrelated keystrokes.
  const routing = useMemo(() => sortRouting(draft?.routing ?? [], draftRegistry), [draft?.routing, draftRegistry]);
  const routingBuckets = useMemo(() => bucketsFromRouting(routing), [routing]);
  useEffect(() => { if (cfg) void refreshDiscovery(); }, [cfg, editingId]); // refetch when a dialog opens / closes, not on every keystroke

  useEffect(() => {
    if (!reveal) return;
    setAddOpen(false);
    if (reveal.kind === "wechat") {
      setDialog(null);
      if (reveal.routingKey) setHighlightRule(reveal.routingKey); // the routing editor scrolls to its workspace itself
      else revealSoon("[data-wechat-source]");
    } else if (reveal.kind === "domain") { setDialog({ kind: "workspace", id: reveal.id }); revealSoon(domainCard(reveal.id)); }
    else if (reveal.kind === "repos") { setDialog(reveal.repoKey ? { kind: "repo", key: reveal.repoKey } : null); revealSoon("[data-workspace-repos]"); }
    else { setDialog({ kind: "connection", id: reveal.id }); revealSoon(connCard(reveal.id)); }
  }, [reveal]);

  if (!cfg || !draft) return <ConfigLoadFallback />;

  const schema = cfg.collector_schema;
  const multi = !isSingleSpace(draft.domains);
  const defaultId = draftRegistry.defaultId;
  const allIds = [...draft.connections.map((c) => c.id), ...savedConnections.keys()];
  const isSaved = (c: ConnectionDraft) => savedConnections.has(c.id);
  const canPlace = (c: ConnectionDraft, ws: DomainId) => workspaceAllowed(isSaved(c) ? c : { ...c, primary: false }, ws, draft.connections, multiKinds);
  const kinds = [...KIND_ORDER.filter((k) => schema[k]), ...Object.keys(schema).filter((k) => !KIND_ORDER.includes(k))];

  /** Where the add menu puts a new `kind`: the open tab's workspace, else the first with room (default first). */
  const targetWorkspace = (kind: string): DomainId | null => {
    const probe: ConnectionDraft = { id: "", kind, label: "", workspace: defaultId, primary: false, config: {} };
    if (scope !== "all") return canPlace(probe, scope) ? scope : null;
    if (canPlace(probe, defaultId)) return defaultId;
    return draft.domains.find((d) => canPlace(probe, d.id))?.id ?? null;
  };
  const patchConn = (id: string, fn: (c: ConnectionDraft) => ConnectionDraft) => edit((n) => { n.connections = n.connections.map((c) => (c.id === id ? fn(c) : c)); });

  function addConnection(kind: string) {
    const ws = targetWorkspace(kind);
    setAddOpen(false);
    if (!ws || !draft) return;
    const cliMissing = (kind === "feishu" && discovery != null && !discovery.lark_cli.installed) || (kind === "wecom" && discovery != null && !discovery.wecom_cli?.installed);
    const conn: ConnectionDraft = {
      id: newConnectionId(ws, kind, allIds), kind, label: schema[kind]?.label ?? kind, workspace: ws,
      primary: !draft.connections.some((c) => c.kind === kind && c.workspace === ws && c.primary), config: newCollectorValue(schema[kind], !cliMissing),
    };
    edit((n) => { n.connections = [...n.connections, conn]; });
    setDialog({ kind: "connection", id: conn.id, freshBaseline: clone(conn) });
  }

  /** A freshly added connection closed before anything was entered leaves nothing behind. */
  function closeConnection(c: ConnectionDraft) {
    if (untouchedFreshId === c.id) {
      edit((n) => { n.connections = n.connections.filter((x) => x.id !== c.id); });
    }
    setDialog(null);
  }

  /** Switch tabs by hand; "located" marks from an earlier jump would otherwise scroll again when their editor remounts. */
  function selectScope(next: ConfigScope) {
    setAddOpen(false); setHighlightRule(null); setFocusPattern(null);
    setScope(next);
  }

  async function changeWorkspace(c: ConnectionDraft, ws: DomainId) {
    if (ws === c.workspace || !canPlace(c, ws)) return;
    const base = savedConnections.get(c.id);
    if (base && base.workspace !== ws && !(await confirm({ title: t.moveTitle(c.label || schema[c.kind]?.label || c.kind, draftRegistry.labelOf(ws)), description: t.moveDesc, confirmText: t.moveConfirm }))) return;
    // Unsaved connections also take an id from their new workspace (`<workspace>-<kind>`), so a GitHub added to the
    // default pool and then moved to「工作」isn't stored as `personal-github`.
    const id = isSaved(c) ? c.id : newConnectionId(ws, c.kind, allIds.filter((x) => x !== c.id));
    patchConn(c.id, (x) => ({
      ...x, id, workspace: ws,
      // Unsaved connections pick their role in the new workspace; a saved connection keeps its stored `primary`.
      primary: isSaved(x) ? x.primary : !draft!.connections.some((o) => o.id !== x.id && o.kind === x.kind && o.workspace === ws && o.primary),
    }));
    if (id !== c.id) setDialog((d) => (d?.kind === "connection" && d.id === c.id ? { kind: "connection", id } : d));
    if (scope !== "all") selectScope(ws); // follow it, so the open dialog still belongs to the tab behind it
  }

  async function removeConnection(c: ConnectionDraft) {
    edit((n) => { n.connections = n.connections.filter((x) => x.id !== c.id); });
    setDialog(null);
    if (isSaved(c)) onToast(t.removed(c.label || schema[c.kind]?.label || c.kind));
  }

  const workspaceSelectFor = (c: ConnectionDraft) => multi ? (
    <WorkspaceSelect value={c.workspace} registry={draftRegistry} ariaLabel={t.workspaceAria(c.label || c.kind)} onChange={(ws) => void changeWorkspace(c, ws)}
      options={draft.domains.map((d) => ({ value: d.id, label: d.label || d.id, disabled: d.id !== c.workspace && !canPlace(c, d.id) }))} />
  ) : undefined;

  // Local repositories.
  const repoName = (r: RepoDraft) => r.name || pathName(r.path);
  const patchRepo = (key: string, fn: (r: RepoDraft) => RepoDraft) => edit((n) => { n.repos = n.repos.map((r) => (r.key === key ? fn(r) : r)); });
  function addRepo(workspace: DomainId, prefill?: Partial<RepoDraft>) {
    const repo = newRepo(workspace, prefill);
    edit((n) => { n.repos = [...n.repos, repo]; });
    setDialog({ kind: "repo", key: repo.key });
  }
  async function changeRepoWorkspace(r: RepoDraft, ws: DomainId) {
    if (ws === r.workspace) return;
    // Who sees it today: the saved workspace, or for one found by scanning (it comes with facts) the one it was found in.
    const from = savedRepos.get(r.key)?.workspace ?? (r.facts ? r.workspace : null);
    const strict = draft!.domains.some((d) => (d.id === from || d.id === ws) && d.isolation === "strict");
    if (from && from !== ws && strict && !(await confirm({ title: t.moveTitle(repoName(r), draftRegistry.labelOf(ws)), description: tw.repo.moveDesc(draftRegistry.labelOf(from), draftRegistry.labelOf(ws)), confirmText: t.moveConfirm }))) return;
    patchRepo(r.key, (x) => ({ ...x, workspace: ws }));
    selectScope(ws);
  }
  async function removeRepo(r: RepoDraft) {
    const isSavedRepo = savedRepos.has(r.key);
    if (isSavedRepo && !(await confirm({ title: tw.repo.removeTitle(repoName(r)), description: tw.repo.removeDesc(r.has_verify), confirmText: tw.repo.remove, tone: "danger" }))) return;
    edit((n) => { n.repos = n.repos.filter((x) => x.key !== r.key); });
    setDialog(null);
    if (isSavedRepo) onToast(t.removed(repoName(r)));
  }
  /** A new repository closed before anything was entered leaves nothing behind. */
  function closeRepo(r: RepoDraft) {
    if (!savedRepos.has(r.key) && !r.path.trim() && !r.name.trim()) edit((n) => { n.repos = n.repos.filter((x) => x.key !== r.key); });
    setDialog(null);
  }

  // WeChat: shared privacy / routing / tester.
  const setPolicy = (policy: RulesPolicy) => edit((n) => { n.policy = policy; });
  function assignChat(chat: string, domainId: DomainId) {
    if (!draft) return;
    const next = assignChatTo(draft.routing, domainId, chat);
    edit((n) => { n.routing = next; });
    const res = classifyLocal(bucketsFromRouting(sortRouting(next, draftRegistry)), chat, draftRegistry, "", draft.policy);
    if (res.denied && !res.mentionOnly) onToast(t.assignDenied, { tone: "error" });
    else if (res.domain !== domainId) onToast(t.assignShadowed(res.matched ?? "", draftRegistry.labelOf(res.domain)), { tone: "warning" });
    else onToast(t.assignDone(chat, draftRegistry.labelOf(domainId)));
  }
  function toggleDeny(chat: string) {
    if (!draft) return;
    const p = draft.policy;
    if (p.deny_chats.includes(chat)) setPolicy({ ...p, deny_chats: p.deny_chats.filter((x) => x !== chat), mention_only_chats: p.mention_only_chats.filter((x) => x !== chat) });
    else { setPolicy({ ...p, deny_chats: [...p.deny_chats, chat] }); onToast(td.denyDraft(chat)); }
  }
  const locateDenyPattern = (pattern: string) => {
    setWechatExpanded(true); setWechatTab("privacy");
    setFocusPattern({ pattern, seq: (focusPattern?.seq ?? 0) + 1 });
    revealSoon("[data-wechat-source]");
  };
  const openRule = multi ? (_domain: DomainId, key?: string | null) => requestReveal({ kind: "wechat", tab: "routing", routingKey: key ?? undefined }) : undefined;

  // Workspaces.
  const baselineIds = new Set(cfg.domains.map((d) => d.id));
  // Merge acts on the saved config: only saved workspaces that are not (and were not) the default space.
  const canMerge = (d: DomainConfig) => !d.is_default && baselineIds.has(d.id) && !cfg.domains.some((b) => b.id === d.id && b.is_default);
  const isDomainDirty = (d: DomainConfig) => { const b = cfg.domains.find((x) => x.id === d.id); return !b || stableStringify(b) !== stableStringify(d); };
  const patchDomain = (id: DomainId, patch: Partial<DomainConfig>) => edit((n) => { n.domains = n.domains.map((d) => (d.id === id ? { ...d, ...patch } : d)); });
  const move = (id: DomainId, dir: -1 | 1) => edit((n) => {
    const i = n.domains.findIndex((d) => d.id === id), j = i + dir;
    if (i >= 0 && j >= 0 && j < n.domains.length) [n.domains[i], n.domains[j]] = [n.domains[j], n.domains[i]];
  });

  async function changeDefault(id: DomainId) {
    if (!draft || !cfg) return;
    const current = draft.domains.find((d) => d.is_default), target = draft.domains.find((d) => d.id === id);
    if (!target || current?.id === id) return;
    const baselineDefault = cfg.domains.find((d) => d.is_default)?.id;
    if (id !== baselineDefault) {
      const from = cfg.domains.find((d) => d.id === baselineDefault)?.label ?? current?.label ?? td.currentDefault;
      const to = target.label || id;
      if (!(await confirm({ title: td.defaultChange.title(to), description: td.defaultChange.description(from, to), confirmText: td.defaultChange.confirm }))) return;
      setDefaultConfirmed(true);
    } else setDefaultConfirmed(false);
    edit((n) => {
      n.domains = n.domains.map((d) => ({ ...d, is_default: d.id === id }));
      // The fallback WeChat rule must live in the default workspace; with none there the server's default-rule logic applies.
      const first = n.routing.findIndex((r) => r.workspace === id);
      n.routing = n.routing.map((r, i) => ({ ...r, is_default: i === first }));
    });
  }

  async function removeDomain(id: DomainId) {
    if (!draft) return;
    const idx = draft.domains.findIndex((d) => d.id === id), removed = draft.domains[idx];
    if (!removed) return;
    const routes = draft.routing.map((r, i) => [i, r] as const).filter(([, r]) => r.workspace === id);
    if (baselineIds.has(id) || routes.length > 0) {
      const ok = await confirm({ title: td.removeTitle(removed.label || id), description: td.removeDesc(routes.length), confirmText: td.removeConfirm, tone: "danger" });
      if (!ok) return;
    }
    edit((n) => { n.domains = n.domains.filter((d) => d.id !== id); n.routing = n.routing.filter((r) => r.workspace !== id); });
    selectScope("all");
    onToast(td.removed(removed.label || id, routes.length), {
      action: {
        label: td.undo,
        run: () => edit((n) => {
          if (n.domains.some((d) => d.id === id)) return;
          n.domains.splice(Math.min(idx, n.domains.length), 0, removed);
          const next = [...n.routing];
          for (const [i, r] of routes) if (!next.some((x) => x.key === r.key)) next.splice(Math.min(i, next.length), 0, clone(r));
          n.routing = next;
        }),
      },
    });
  }

  function addDomain(d: DomainConfig) {
    edit((n) => { n.domains = [...n.domains, d]; });
    selectScope(d.id);
    setDialog({ kind: "workspace", id: d.id });
    revealSoon(domainCard(d.id));
  }

  const editingConn = editingId ? draft.connections.find((c) => c.id === editingId) ?? null : null;
  const untouchedFreshId = editingConn && !isSaved(editingConn) && dialog?.kind === "connection" && dialog.id === editingConn.id && dialog.freshBaseline && isUntouchedConnection(editingConn, dialog.freshBaseline) ? editingConn.id : null;
  const listedConnections = untouchedFreshId ? draft.connections.filter((c) => c.id !== untouchedFreshId) : draft.connections;
  const editingDomain = dialog?.kind === "workspace" ? draft.domains.find((d) => d.id === dialog.id) ?? null : null;
  const tabDomain = scope === "all" ? null : draft.domains.find((d) => d.id === scope) ?? null;
  const tabSaved = tabDomain !== null && baselineIds.has(tabDomain.id);
  const tabConnections = tabDomain ? listedConnections.filter((c) => c.workspace === tabDomain.id) : [];
  const editingRepo = dialog?.kind === "repo" ? draft.repos.find((r) => r.key === dialog.key) ?? null : null;
  const repoWorkspace = tabDomain ?? (multi ? null : draft.domains[0]);
  /** A save error that names no part of the draft; the open dialog shows it. */
  const generalError = saveError && !(saveError.connectionId || saveError.target || saveError.domainId || saveError.routingKey || saveError.repoKey) ? saveError : null;
  const routingError = saveError?.target === "routing" ? saveError : null;

  const visibleConnections = tabDomain ? tabConnections : listedConnections;
  const addMenu = (
    <AddSourceMenu
      open={addOpen} onOpenChange={setAddOpen} kinds={kinds} schema={schema}
      canAdd={(k) => targetWorkspace(k) !== null}
      addedCount={(k) => visibleConnections.filter((c) => c.kind === k).length}
      onAdd={addConnection} disabled={saving}
    >
      {!tabDomain && (
        <>
          <AddSourceMenuItem onClick={() => { setAddOpen(false); setWechatExpanded(true); revealSoon("[data-wechat-source]"); }}><SourceIcon source="wechat" size={14} />{t.wechat}</AddSourceMenuItem>
          <AddSourceMenuItem onClick={() => { setAddOpen(false); revealSoon("[data-obsidian-card]"); }}><BookMarked className="h-3.5 w-3.5 text-stone-500" />{t.obsidian}</AddSourceMenuItem>
        </>
      )}
    </AddSourceMenu>
  );

  const connectionList = (list: ConnectionDraft[]) => (
    <div className="space-y-2.5">
      {list.map((c) => (
        <ConnectionCard key={c.id} conn={c} entry={schema[c.kind]} isNew={!isSaved(c)} isDirty={isConnectionDirty(c, savedConnections.get(c.id))} hasError={saveError?.connectionId === c.id}
          onToggle={(on) => patchConn(c.id, (x) => ({ ...x, config: { ...x.config, enabled: on } }))} onEdit={() => setDialog({ kind: "connection", id: c.id })} />
      ))}
    </div>
  );
  // An unreadable sources file already shows its error above; "nothing connected" would be wrong then.
  const emptyConnections = (text: string) => (cfg.sources_error ? null : <div className="rounded-xl border border-dashed border-stone-300/90 px-4 py-5 text-center text-xs text-stone-500">{text}</div>);
  // Display order only: the draft keeps the saved order. Connections of an unknown workspace come last, still visible.
  const groups = [...new Set([...draft.domains.map((d) => d.id), ...listedConnections.map((c) => c.workspace)])]
    .map((id) => ({ id, domain: draft.domains.find((d) => d.id === id), list: listedConnections.filter((c) => c.workspace === id) })).filter((g) => g.list.length > 0);
  const groupedConnections = groups.map(({ id, domain, list }) => (
    <section key={id} className="space-y-2">
      {domain ? (
        <button type="button" style={domStyle(domain.color)} aria-label={tw.tabs.open(domain.label || id)}
          onClick={() => selectScope(id)}
          className="inline-flex max-w-full items-center gap-1.5 text-xs font-medium text-stone-500 transition hover:text-stone-900">
          <span className={`h-2 w-2 shrink-0 rounded-full ${DOM_CLS.dot}`} aria-hidden="true" /><span className="truncate">{domain.label || id}</span>
        </button>
      ) : <div className="text-xs font-medium text-stone-500">{id}</div>}
      {connectionList(list)}
    </section>
  ));

  function applyAutoClassify(selection: AutoClassifySelection) {
    edit((n) => { Object.assign(n, applySelection(n.routing, n.policy, selection)); });
    onToast(twx.autoClassify.appliedToast(selection.chats.length + selection.patterns.length + selection.cleanup.length));
  }

  const routingEditor = (only?: DomainId) => (
    <WechatRoutingEditor registry={draftRegistry} routing={routing} policy={draft.policy} directory={directory} only={only} onEdit={(fn) => edit((n) => { n.routing = fn(n.routing); })}
      autoClassify={only ? undefined : { domains: draft.domains, reviewed: reviewedChats, onReviewedChange: setReviewedChats, onApply: applyAutoClassify }}
      error={routingError} highlightKey={highlightRule} />
  );

  return (
    <div className="space-y-4">
      {multi && (
        <SettingsTabBar tab={scope}>
          <WorkspaceTabBar domains={draft.domains} scope={scope} dirty={dirtyScopes} onSelect={selectScope} onAdd={() => setDialog({ kind: "add" })} addDisabled={saving} />
        </SettingsTabBar>
      )}
      <ConfigNotices />
      {cfg.sources_error && (
        <div className="flex items-start gap-2 rounded-xl bg-amber-50 px-3 py-2 text-xs text-amber-800 ring-1 ring-amber-200"><TriangleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" /><span>{cfg.sources_error}</span></div>
      )}
      {!tabDomain && <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="text-xs text-stone-500">{t.total(listedConnections.length)}</span>
        <div className="flex items-center gap-1.5">
          <Button variant="secondary" size="sm" onClick={() => void handleReload()}><RefreshCw className="h-3.5 w-3.5" />{td.reload}</Button>
          {addMenu}
        </div>
      </div>}

      {/* Frozen while a save is in flight: the reply replaces the draft (see `edit` in ConfigDraftProvider). */}
      <fieldset disabled={saving} className="min-w-0 space-y-4 border-0 p-0">
      {tabDomain ? (
        <WorkspaceTabBody
          key={tabDomain.id} addMenu={addMenu} wechatOn={!cfg.wechat_schema || boolField(wechatFields, draft.wechat, "enabled")} routingEditor={routingEditor(tabDomain.id)}
          connections={tabConnections.length > 0 ? connectionList(tabConnections) : emptyConnections(tw.tab.sourcesEmpty)}
          header={(
            <WorkspaceCard
              domain={tabDomain} index={draft.domains.indexOf(tabDomain)} total={draft.domains.length} isNew={!tabSaved} isDirty={isDomainDirty(tabDomain)} usage={cfg.usage?.[tabDomain.id] ?? EMPTY_USAGE}
              connections={tabConnections.length} repos={draft.repos.filter((r) => r.workspace === tabDomain.id).length} routes={draft.routing.filter((r) => r.workspace === tabDomain.id).length} hasError={saveError?.domainId === tabDomain.id}
              onPatch={(patch) => patchDomain(tabDomain.id, patch)} onEdit={() => setDialog({ kind: "workspace", id: tabDomain.id })} onMove={(dir) => move(tabDomain.id, dir)}
              onDelete={() => void removeDomain(tabDomain.id)} onMerge={canMerge(tabDomain) ? () => setDialog({ kind: "merge", id: tabDomain.id }) : undefined}
            />
          )}
        />
      ) : (
      <>
      {listedConnections.length === 0 ? emptyConnections(t.empty) : multi ? groupedConnections : connectionList(listedConnections)}

      <WechatSourceCard
        schema={cfg.wechat_schema} vaultAvailable={vaultAvailable} draft={draft.wechat} onChange={(wechat) => edit((n) => { n.wechat = wechat; })}
        policy={draft.policy} onPolicyChange={setPolicy} recentChats={recent.chats} directory={directory}
        routingEditor={multi ? routingEditor() : undefined}
        routingDirty={dirty.routing} routingError={Boolean(routingError)}
        expanded={wechatExpanded} onExpandedChange={(open) => { setWechatExpanded(open); if (!open) setFocusPattern(null); }}
        tab={wechatTab} onTabChange={(tb) => { setWechatTab(tb); if (tb !== "privacy") setFocusPattern(null); if (tb !== "routing") setHighlightRule(null); }}
        focusPattern={focusPattern} policyDirty={dirty.policy} saved={cfg.wechat}
        error={saveError?.target === "wechat" ? saveError : null} confirm={confirm}
        testTool={(
          <WechatTestTool
            registry={draftRegistry} buckets={routingBuckets} policy={draft.policy} draftDirty={dirty.any} singleSpace={!multi}
            recent={recent} onLoadRecent={() => void loadRecent(recent.state !== "idle" && pluginCollects(wechatFields, cfg.wechat))} onAssign={assignChat} onToggleDeny={toggleDeny}
            onLocateDeny={locateDenyPattern} onOpenBucket={openRule} confirm={confirm}
          />
        )}
      />
      </>
      )}
      </fieldset>
      {/* Its own draft and save: this one instance stays mounted here for every tab (hidden, not removed, for a workspace
          the server doesn't know yet), or switching tabs would drop unsaved edits. */}
      <div data-obsidian-card className={tabDomain && !tabSaved ? "hidden" : undefined}><ObsidianConfigCard onToast={onToast} only={tabDomain?.id} /></div>
      {tabDomain && !tabSaved && <div className="rounded-xl border border-dashed border-stone-300/90 px-4 py-4 text-center text-xs text-stone-500">{tw.tab.afterSave}</div>}
      {repoWorkspace && (
        <WorkspaceRepos
          key={repoWorkspace.id} workspace={repoWorkspace.id} saved={baselineIds.has(repoWorkspace.id)} version={cfg} repos={draft.repos.filter((r) => r.workspace === repoWorkspace.id)}
          savedRepos={savedRepos} reposError={cfg.repos_error} errorKey={saveError?.repoKey} disabled={saving} onAdd={(prefill) => addRepo(repoWorkspace.id, prefill)} onEdit={(key) => setDialog({ kind: "repo", key })}
        />
      )}
      {!multi && (
        <div className="rounded-xl border border-stone-200/90 bg-white px-5 py-6 text-center">
          <ShieldCheck className="mx-auto h-6 w-6 text-stone-400" />
          <p className="mx-auto mt-2 max-w-md text-sm leading-relaxed text-stone-600">{tw.singleIntro}</p>
          <div className="mt-4 flex flex-wrap items-center justify-center gap-1.5">
            <Button variant="primary" size="sm" disabled={saving} onClick={() => setDialog({ kind: "add" })}><Plus className="h-3.5 w-3.5" />{tw.create}</Button>
            {/* A single space has no tab with a settings button of its own. */}
            <Button variant="secondary" size="sm" disabled={saving} onClick={() => setDialog({ kind: "workspace", id: draft.domains[0].id })}>{td.dialog.replyStyle}</Button>
          </div>
        </div>
      )}

      {editingConn && (
        <ConnectionEditDialog
          conn={editingConn} saved={savedConnections.get(editingConn.id)} entry={schema[editingConn.kind]} isNew={!isSaved(editingConn)}
          isUntouchedNew={untouchedFreshId === editingConn.id}
          isDirty={isConnectionDirty(editingConn, savedConnections.get(editingConn.id))} anyDirty={dirty.any} saving={saving}
          discovery={discovery} onRefreshDiscovery={() => void refreshDiscovery()}
          error={saveError?.connectionId === editingConn.id ? saveError : generalError}
          workspaceSelect={workspaceSelectFor(editingConn)}
          onChange={(next) => patchConn(editingConn.id, () => next)} onRemove={() => void removeConnection(editingConn)}
          onSave={async () => { if (await save()) setDialog(null); }} onClose={() => closeConnection(editingConn)}
        />
      )}
      {editingDomain && (
        <WorkspaceEditDialog
          domain={editingDomain} isNew={!baselineIds.has(editingDomain.id)} isDirty={isDomainDirty(editingDomain)} anyDirty={dirty.any} saving={saving}
          baseline={cfg.domains.find((b) => b.id === editingDomain.id)} others={draft.domains.filter((o) => o.id !== editingDomain.id)} usage={cfg.usage?.[editingDomain.id] ?? EMPTY_USAGE}
          error={saveError?.domainId === editingDomain.id ? saveError : generalError}
          onPatch={(patch) => patchDomain(editingDomain.id, patch)} onMakeDefault={() => void changeDefault(editingDomain.id)}
          onSave={async () => { if (await save()) setDialog(null); }} onClose={() => setDialog(null)}
        />
      )}
      {editingRepo && (
        <RepoEditDialog
          key={editingRepo.key} repo={editingRepo} all={draft.repos} isDirty={isRepoDirty(editingRepo, savedRepos.get(editingRepo.key))} anyDirty={dirty.any} saving={saving}
          error={saveError?.repoKey === editingRepo.key ? saveError : generalError}
          workspaceSelect={multi ? (
            <WorkspaceSelect value={editingRepo.workspace} registry={draftRegistry} ariaLabel={t.workspaceAria(repoName(editingRepo) || tw.repo.addTitle)} onChange={(ws) => void changeRepoWorkspace(editingRepo, ws)}
              options={draft.domains.map((d) => ({ value: d.id, label: d.label || d.id }))} />
          ) : undefined}
          onEdit={(fn) => patchRepo(editingRepo.key, fn)} onRemove={() => void removeRepo(editingRepo)}
          onSave={async () => { if (await save()) setDialog(null); }} onClose={() => closeRepo(editingRepo)}
        />
      )}
      {dialog?.kind === "add" && (
        <AddWorkspaceDialog domains={draft.domains} reserved={cfg.reserved_ids} idPattern={idPattern} idPatternText={cfg.id_pattern} usedColors={draft.domains.map((d) => d.color.toLowerCase())}
          onCancel={() => setDialog(null)} onAdd={addDomain} />
      )}
      {dialog?.kind === "merge" && <WorkspaceMergeDialog fromId={dialog.id} onClose={() => setDialog(null)} />}
      <ConfigSaveBar />
    </div>
  );
}
