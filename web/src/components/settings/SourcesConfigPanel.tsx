import { useCallback, useEffect, useMemo, useState } from "react";
import { BookMarked, Plus, RefreshCw, TriangleAlert } from "lucide-react";
import { discoverSources, type SourceDiscovery } from "../../api";
import { isSingleSpace } from "../../domains";
import { useT } from "../../i18n";
import type { DomainId, RulesPolicy } from "../../types";
import type { ToastFn } from "../../utils/useTodoActions";
import { classifyLocal } from "../../utils/rules";
import { ObsidianConfigCard } from "../notes/ObsidianConfigCard";
import { newCollectorValue } from "../sources/CollectorBlock";
import { SourceIcon, isKnownSourceIcon } from "../SourceIcon";
import { Badge, Button, Popover, PopoverContent, PopoverTrigger } from "../ui";
import { WechatRoutingEditor } from "../wechat/WechatRoutingEditor";
import { WechatSourceCard } from "../wechat/WechatSourceCard";
import { WechatTestTool } from "../wechat/WechatTestTool";
import { ConfigSaveBar, useConfigDraft } from "./ConfigDraftProvider";
import { ConfigLoadFallback, ConfigNotices } from "./ConfigNotices";
import { ConnectionCard, ConnectionEditDialog, WorkspaceSelect } from "./ConnectionParts";
import { revealInScroller } from "./formBits";
import { bucketsFromRouting, isConnectionDirty, newConnectionId, newRoutingRule, sortRouting, workspaceAllowed, type ConnectionDraft } from "./model";

/** Order of the "add source" menu; unknown collector kinds from the schema follow. */
const KIND_ORDER = ["feishu", "wecom", "github", "cnb", "gitlab", "dingtalk", "mail"];
const norm = (s: string) => s.trim().toLowerCase();
const connEl = (id: string) => document.querySelector<HTMLElement>(`[data-connection-card="${CSS.escape(id)}"]`);

/** Settings → 数据源: every connection, WeChat and Obsidian. Workspace pickers / WeChat routing only with isolated workspaces. */
export function SourcesConfigPanel({ onToast }: { onToast: ToastFn }) {
  const ctx = useConfigDraft();
  const {
    cfg, draft, edit, dirty, saving, saveError, save, confirm, multiKinds, savedConnections, draftRegistry, reveal, requestReveal,
    recent, loadRecent, vaultAvailable, wechatExpanded, setWechatExpanded, wechatTab, setWechatTab, focusPattern, setFocusPattern, handleReload,
  } = ctx;
  const t = useT().settings.sources, td = useT().settings.domains;
  const [editing, setEditing] = useState<string | null>(null), [addOpen, setAddOpen] = useState(false);
  const [discovery, setDiscovery] = useState<SourceDiscovery | null>(null);
  const [highlightRule, setHighlightRule] = useState<string | null>(null);

  const services = useMemo(() => (draft?.connections ?? []).map((c) => (typeof c.config.keychain_service === "string" ? c.config.keychain_service.trim() : "")).filter(Boolean), [draft?.connections]);
  const servicesKey = services.join(",");
  const refreshDiscovery = useCallback(async () => {
    try { const res = await discoverSources(servicesKey ? servicesKey.split(",") : []); if (res?.ok) setDiscovery(res); } catch { /* ignore */ }
  }, [servicesKey]);
  // Memoized so the WeChat tester doesn't reclassify every recent chat on unrelated keystrokes.
  const routing = useMemo(() => sortRouting(draft?.routing ?? [], draftRegistry), [draft?.routing, draftRegistry]);
  const routingBuckets = useMemo(() => bucketsFromRouting(routing), [routing]);
  useEffect(() => { if (cfg) void refreshDiscovery(); }, [cfg, editing]); // refetch when a dialog opens / closes, not on every keystroke

  useEffect(() => {
    if (!reveal) return;
    setAddOpen(false);
    if (reveal.kind === "domain") setEditing(null); // the other section takes over; never leave this dialog stacked
    else if (reveal.kind === "connection") { setEditing(reveal.id); window.setTimeout(() => revealInScroller(connEl(reveal.id)), 50); }
    else if (reveal.kind === "wechat") {
      setEditing(null);
      if (reveal.routingKey) setHighlightRule(reveal.routingKey);
      window.setTimeout(() => revealInScroller(document.querySelector<HTMLElement>("[data-wechat-source]")), 50);
    }
  }, [reveal]);

  if (!cfg || !draft) return <ConfigLoadFallback />;

  const schema = cfg.collector_schema;
  const multi = !isSingleSpace(draft.domains);
  const defaultId = draftRegistry.defaultId;
  const allIds = [...draft.connections.map((c) => c.id), ...savedConnections.keys()];
  const isSaved = (c: ConnectionDraft) => savedConnections.has(c.id);
  const canPlace = (c: ConnectionDraft, ws: DomainId) => workspaceAllowed(isSaved(c) ? c : { ...c, primary: false }, ws, draft.connections, multiKinds);
  const kinds = [...KIND_ORDER.filter((k) => schema[k]), ...Object.keys(schema).filter((k) => !KIND_ORDER.includes(k))];

  const targetWorkspace = (kind: string): DomainId | null => {
    const probe: ConnectionDraft = { id: "", kind, label: "", workspace: defaultId, primary: false, config: {} };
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
    setEditing(conn.id);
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
    if (id !== c.id) setEditing((e) => (e === c.id ? id : e));
  }

  async function removeConnection(c: ConnectionDraft) {
    edit((n) => { n.connections = n.connections.filter((x) => x.id !== c.id); });
    setEditing(null);
    if (isSaved(c)) onToast(t.removed(c.label || schema[c.kind]?.label || c.kind));
  }

  const workspaceSelectFor = (c: ConnectionDraft) => multi ? (
    <WorkspaceSelect value={c.workspace} registry={draftRegistry} ariaLabel={t.workspaceAria(c.label || c.kind)} onChange={(ws) => void changeWorkspace(c, ws)}
      options={draft.domains.map((d) => ({ value: d.id, label: d.label || d.id, disabled: d.id !== c.workspace && !canPlace(c, d.id) }))} />
  ) : undefined;

  // WeChat: shared privacy / routing / tester.
  const setPolicy = (policy: RulesPolicy) => edit((n) => { n.policy = policy; });
  function assignChat(chat: string, domainId: DomainId) {
    if (!draft) return;
    const lc = norm(chat);
    let next = routing.map((r) => (r.workspace !== domainId ? { ...r, chat_keywords: r.chat_keywords.filter((k) => norm(k) !== lc) } : r));
    let idx = next.findIndex((r) => r.workspace === domainId && !r.is_default);
    if (idx < 0) idx = next.findIndex((r) => r.workspace === domainId);
    if (idx < 0) { next = [...next, newRoutingRule(domainId)]; idx = next.length - 1; }
    if (!next[idx].chat_keywords.some((k) => norm(k) === lc)) next[idx] = { ...next[idx], chat_keywords: [...next[idx].chat_keywords, chat] };
    edit((n) => { n.routing = next; });
    const res = classifyLocal(bucketsFromRouting(sortRouting(next, draftRegistry)), chat, draftRegistry, "", draft.policy);
    if (res.denied && !res.mentionOnly) onToast(t.assignDenied);
    else if (res.domain !== domainId) onToast(t.assignShadowed(res.matched ?? "", draftRegistry.labelOf(res.domain)));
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
    window.requestAnimationFrame(() => revealInScroller(document.querySelector<HTMLElement>("[data-wechat-source]")));
  };
  const openRule = multi ? (_domain: DomainId, key?: string | null) => requestReveal({ kind: "wechat", tab: "routing", routingKey: key ?? undefined }) : undefined;
  const scrollTo = (sel: string) => window.requestAnimationFrame(() => revealInScroller(document.querySelector<HTMLElement>(sel)));

  const editingConn = editing ? draft.connections.find((c) => c.id === editing) ?? null : null;
  const routingError = saveError?.target === "routing" ? saveError : null;

  const addMenu = (
    <Popover open={addOpen} onOpenChange={setAddOpen}>
      <PopoverTrigger asChild>
        <Button variant="primary" size="sm" disabled={saving}><Plus className="h-3.5 w-3.5" />{t.add}</Button>
      </PopoverTrigger>
      <PopoverContent align="end" className="w-56 p-1.5">
        <div className="px-2.5 py-1 text-xs font-medium text-stone-400">{t.addPick}</div>
        <div className="space-y-0.5">
          {kinds.map((kind) => {
            const ws = targetWorkspace(kind);
            return (
              <button key={kind} type="button" disabled={!ws} onClick={() => addConnection(kind)}
                className="flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-sm font-medium text-stone-700 transition hover:bg-stone-100 hover:text-stone-950 disabled:cursor-not-allowed disabled:opacity-50 disabled:hover:bg-transparent">
                <span className="flex items-center gap-1.5">
                  {isKnownSourceIcon(kind) ? <SourceIcon source={kind} size={14} /> : <Plus className="h-3.5 w-3.5 text-stone-400" />}
                  {schema[kind]?.label || kind}
                </span>
                {!ws ? <span className="text-xs font-normal text-stone-400">{t.added}</span>
                  : kind === "mail" ? <span className="text-2xs font-normal text-stone-400">IMAP / EWS</span>
                    : kind === "dingtalk" ? <Badge tone="warn">Beta</Badge> : null}
              </button>
            );
          })}
          <button type="button" onClick={() => { setAddOpen(false); setWechatExpanded(true); scrollTo("[data-wechat-source]"); }}
            className="flex w-full items-center gap-1.5 rounded-lg px-2.5 py-1.5 text-left text-sm font-medium text-stone-700 transition hover:bg-stone-100 hover:text-stone-950">
            <SourceIcon source="wechat" size={14} />{t.wechat}
          </button>
          <button type="button" onClick={() => { setAddOpen(false); scrollTo("[data-obsidian-card]"); }}
            className="flex w-full items-center gap-1.5 rounded-lg px-2.5 py-1.5 text-left text-sm font-medium text-stone-700 transition hover:bg-stone-100 hover:text-stone-950">
            <BookMarked className="h-3.5 w-3.5 text-stone-500" />{t.obsidian}
          </button>
        </div>
      </PopoverContent>
    </Popover>
  );

  return (
    <div className="space-y-4">
      <ConfigNotices />
      {cfg.sources_error && (
        <div className="flex items-start gap-2 rounded-xl bg-amber-50 px-3 py-2 text-xs text-amber-800 ring-1 ring-amber-200"><TriangleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" /><span>{cfg.sources_error}</span></div>
      )}
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="text-xs text-stone-500">{t.total(draft.connections.length)}</span>
        <div className="flex items-center gap-1.5">
          <Button variant="secondary" size="sm" onClick={() => void handleReload()}><RefreshCw className="h-3.5 w-3.5" />{td.reload}</Button>
          {addMenu}
        </div>
      </div>

      {/* Frozen while a save is in flight: the reply replaces the draft (see `edit` in ConfigDraftProvider). */}
      <fieldset disabled={saving} className="m-0 min-w-0 space-y-4 border-0 p-0">
      {draft.connections.length === 0 && cfg.sources_error ? null : draft.connections.length === 0 ? (
        <div className="rounded-xl border border-dashed border-stone-300/90 px-4 py-5 text-center text-xs text-stone-500">{t.empty}</div>
      ) : (
        <div className="space-y-2.5">
          {draft.connections.map((c) => (
            <ConnectionCard key={c.id} conn={c} entry={schema[c.kind]} isNew={!isSaved(c)} isDirty={isConnectionDirty(c, savedConnections.get(c.id))}
              hasError={saveError?.connectionId === c.id} workspaceSelect={workspaceSelectFor(c)}
              onToggle={(on) => patchConn(c.id, (x) => ({ ...x, config: { ...x.config, enabled: on } }))} onEdit={() => setEditing(c.id)} />
          ))}
        </div>
      )}

      <WechatSourceCard
        schema={cfg.wechat_schema} vaultAvailable={vaultAvailable} draft={draft.wechat} onChange={(wechat) => edit((n) => { n.wechat = wechat; })}
        policy={draft.policy} onPolicyChange={setPolicy} recentChats={recent.chats}
        routingEditor={multi ? (
          <WechatRoutingEditor registry={draftRegistry} routing={routing} onChange={(routing) => edit((n) => { n.routing = routing; })}
            error={routingError} highlightKey={highlightRule} confirm={confirm} />
        ) : undefined}
        routingDirty={dirty.routing} routingError={Boolean(routingError)}
        expanded={wechatExpanded} onExpandedChange={(open) => { setWechatExpanded(open); if (!open) setFocusPattern(null); }}
        tab={wechatTab} onTabChange={(tb) => { setWechatTab(tb); if (tb !== "privacy") setFocusPattern(null); if (tb !== "routing") setHighlightRule(null); }}
        focusPattern={focusPattern} policyDirty={dirty.policy} wechatDirty={dirty.wechat}
        error={saveError?.target === "wechat" ? saveError : null} confirm={confirm}
        testTool={(
          <WechatTestTool
            registry={draftRegistry} buckets={routingBuckets} policy={draft.policy} draftDirty={dirty.any} singleSpace={!multi}
            recent={recent} onLoadRecent={() => void loadRecent()} onAssign={assignChat} onToggleDeny={toggleDeny}
            onLocateDeny={locateDenyPattern} onOpenBucket={openRule} confirm={confirm}
          />
        )}
      />
      </fieldset>
      <div data-obsidian-card><ObsidianConfigCard onToast={onToast} /></div>

      {editingConn && (
        <ConnectionEditDialog
          conn={editingConn} saved={savedConnections.get(editingConn.id)} entry={schema[editingConn.kind]} isNew={!isSaved(editingConn)}
          isDirty={isConnectionDirty(editingConn, savedConnections.get(editingConn.id))} anyDirty={dirty.any} saving={saving}
          discovery={discovery} onRefreshDiscovery={() => void refreshDiscovery()}
          error={saveError && (saveError.connectionId === editingConn.id || !(saveError.connectionId || saveError.target || saveError.domainId || saveError.routingKey)) ? saveError : null}
          workspaceSelect={workspaceSelectFor(editingConn)}
          onChange={(next) => patchConn(editingConn.id, () => next)} onRemove={() => void removeConnection(editingConn)}
          onSave={() => save()} onClose={() => setEditing(null)}
        />
      )}
      <ConfigSaveBar />
    </div>
  );
}
