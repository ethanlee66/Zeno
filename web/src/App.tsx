import { useCallback, useEffect, useMemo, useState } from "react";
import { MotionConfig } from "motion/react";
import { Toaster, toast } from "sonner";
import { fetchConfig, fetchOverview, triggerSync } from "./api";
import { AskZenoDrawer } from "./components/AskZenoDrawer";
import { AskZenoWorkspace } from "./components/ask/AskZenoWorkspace";
import { useAskZeno } from "./components/ask/useAskZeno";
import { BotConfigPanel } from "./components/BotConfigPanel";
import { CodingLoopPanel } from "./components/CodingLoopPanel";
import { BrainConfigPanel } from "./components/BrainConfigPanel";
import { BriefModal, type BriefTarget } from "./components/BriefModal";
import { type AskZenoLaunch } from "./components/DetailPane";
import { DomainsConfigPanel } from "./components/DomainsConfigPanel";
import { EvolutionPanel } from "./components/EvolutionPanel";
import { DemoBanner, readWelcomeDismissed, WelcomePanel, writeWelcomeDismissed } from "./components/Onboarding";
import { MessageContextDrawer, type MessageContextTarget } from "./components/MessageContextDrawer";
import { QuickAddDialog } from "./components/QuickAddDialog";
import { ReminderBell } from "./components/ReminderBell";
import { SettingsModal, normalizeSettingsSection, type SettingsSection, type SettingsSectionRequest } from "./components/SettingsModal";
import { DomainScopeBar, MobileTopBar, Sidebar, type NavView, type ScopeOption } from "./components/Sidebar";
import { StatusPanel } from "./components/StatusPanel";
import { hasOpenOverlay, isEditable, TodayCockpit } from "./components/TodayCockpit";
import { TooltipProvider } from "./components/ui";
import { settingsSectionRequest } from "./configBus";
import { useDomains } from "./domains";
import { tr, useT } from "./i18n";
import type { DomainId, DomainScope, ZenoDesktopInfo, OverviewResponse, TodoItem } from "./types";
import { buildQueue, countQueueOpen } from "./utils/cockpit";
import { errMsg } from "./utils/common";
import type { AttentionKind } from "./utils/todoMeta";
import type { ToastAction } from "./utils/useTodoActions";

export default function App() {
  const domains = useDomains();
  const t = useT();
  const [data, setData] = useState<OverviewResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [syncing, setSyncing] = useState(false);
  const [view, setView] = useState<NavView>("today");
  const [domainScope, setDomainScope] = useState<DomainScope>("all");
  const [mobileNavOpen, setMobileNavOpen] = useState(false);

  useEffect(() => { if (domainScope !== "all" && !domains.byId[domainScope]) setDomainScope("all"); }, [domainScope, domains]);

  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsSection, setSettingsSection] = useState<SettingsSection>("domains");
  const [settingsMounted, setSettingsMounted] = useState(false);
  const [domainsDirty, setDomainsDirty] = useState(false);
  const [brainDirty, setBrainDirty] = useState(false);
  const [botDirty, setBotDirty] = useState(false);
  const [codingDirty, setCodingDirty] = useState(false);
  const [statusDirty, setStatusDirty] = useState(false);
  const [statusBusy, setStatusBusy] = useState(false);

  const [askOpen, setAskOpen] = useState(false);
  const [quickAddOpen, setQuickAddOpen] = useState(false);
  const [queueAttention, setQueueAttention] = useState<AttentionKind | null>(null);
  const [attentionNonce, setAttentionNonce] = useState(0);
  const [msgTarget, setMsgTarget] = useState<MessageContextTarget | null>(null);
  const [briefTarget, setBriefTarget] = useState<BriefTarget | null>(null);
  const briefOpen = briefTarget !== null;
  const shortcutsBlocked = Boolean(msgTarget) || settingsOpen || mobileNavOpen || askOpen || quickAddOpen || briefOpen;
  const desktopPlatform = window.zenoDesktop?.platform ?? null;
  const [desktopInfo, setDesktopInfo] = useState<ZenoDesktopInfo | null>(null);
  const [desktopFullScreen, setDesktopFullScreen] = useState(false);
  // First-run / demo flags from GET /api/config (older backends omit them → false).
  const [setupFlags, setSetupFlags] = useState<{ firstRun: boolean; demo: boolean }>({ firstRun: false, demo: false });
  const [welcomeDismissed, setWelcomeDismissed] = useState(readWelcomeDismissed);
  const [welcomeHidden, setWelcomeHidden] = useState(false);

  const showToast = useCallback((msg: string, action?: ToastAction) => {
    const opts = { duration: action ? 6000 : 3200, ...(action ? { action: { label: action.label, onClick: () => action.run() } } : {}) };
    // Error-tone heuristic covers both locales' wording.
    if (/失败|异常|无效|不能|未生成|未返回|未能|中断|冲突|错误|超时/.test(msg) || /\b(fail(ed|ure)?|error|invalid|can['’]t|cannot|couldn['’]t|unable|conflict|timed? ?out|interrupted)\b/i.test(msg)) toast.error(msg, opts); // i18n-ignore
    else toast(msg, opts);
  }, []);

  const replaceDomainTodos = useCallback((domain: DomainId, todos: TodoItem[], version?: string) => {
    setData((prev) => prev ? { ...prev, todos: { ...prev.todos, [domain]: todos }, todo_versions: version ? { ...prev.todo_versions, [domain]: version } : prev.todo_versions } : prev);
  }, []);

  const loadData = useCallback(async () => {
    try { setData(await fetchOverview()); }
    catch (err) { showToast(errMsg(err, tr().shell.loadFailed)); }
    finally { setLoading(false); }
  }, [showToast]);

  const reloadData = useCallback(() => void loadData(), [loadData]);
  const loadSetupFlags = useCallback(async () => {
    try {
      const cfg = await fetchConfig();
      const flags = { firstRun: cfg.first_run === true, demo: cfg.demo === true };
      setSetupFlags(flags);
      // Once domains.json exists, forget the dismissal so a fresh install greets again.
      if (!flags.firstRun && readWelcomeDismissed()) { writeWelcomeDismissed(false); setWelcomeDismissed(false); }
    } catch { /* older backend / offline: keep defaults */ }
  }, []);
  const onDomainsSaved = useCallback(() => { reloadData(); void loadSetupFlags(); }, [reloadData, loadSetupFlags]);
  const askController = useAskZeno({ onToast: showToast });

  useEffect(() => { void loadSetupFlags(); }, [loadSetupFlags]);

  useEffect(() => {
    void loadData();
    const timer = window.setInterval(() => void loadData(), 30000);
    return () => window.clearInterval(timer);
  }, [loadData]);

  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "j") { e.preventDefault(); setBriefTarget(null); setAskOpen((v) => (view === "ask" && !v ? false : !v)); }
      else if ((e.metaKey || e.ctrlKey) && e.key === ",") { e.preventDefault(); setBriefTarget(null); setSettingsMounted(true); setSettingsOpen((v) => !v); }
      else if ((e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "b" && !e.repeat && !e.isComposing && !isEditable(e.target)) {
        // Toggle: close when the brief is the open overlay; open only when nothing else is in the way.
        if (briefOpen) { e.preventDefault(); setBriefTarget(null); }
        else if (!shortcutsBlocked && !hasOpenOverlay()) { e.preventDefault(); setBriefTarget({}); }
      }
      else if (e.key.toLowerCase() === "n" && !e.metaKey && !e.ctrlKey && !e.altKey && !e.repeat && !e.isComposing && !shortcutsBlocked && !isEditable(e.target) && !hasOpenOverlay()) {
        e.preventDefault(); setQuickAddOpen(true);
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [view, shortcutsBlocked, briefOpen]);

  useEffect(() => {
    const bridge = window.zenoDesktop;
    if (!bridge) return;
    void bridge.getInfo().then((info) => { setDesktopInfo(info); if (typeof info.isFullScreen === "boolean") setDesktopFullScreen(info.isFullScreen); }).catch(() => {});
    const offAction = bridge.onAction((action) => { if (action === "open-settings") { setSettingsSection("status"); setSettingsMounted(true); setSettingsOpen(true); } });
    const offFs = bridge.onFullscreenChange?.(setDesktopFullScreen);
    return () => { offAction(); offFs?.(); };
  }, []);

  async function handleSync(only = "all") {
    setSyncing(true);
    try {
      const res = await triggerSync(only);
      if (res.ok) { showToast(t.shell.syncDone(res.duration_seconds ?? 0)); await loadData(); } else showToast(res.error || t.shell.syncFailed);
    } catch (err) { showToast(errMsg(err, t.shell.syncError)); }
    finally { setSyncing(false); }
  }

  const now = useMemo(() => new Date(), [data]);
  const scopeOptions = useMemo<ScopeOption[]>(() => {
    const countFor = (s: DomainScope) => (data ? countQueueOpen(buildQueue(data.brief, data.todos, s, domains.ids, {}, null, now)) : 0);
    return [{ id: "all", label: t.shell.scopeAll, count: countFor("all") }, ...domains.list.map((d) => ({ id: d.id, label: d.short_label, count: countFor(d.id) }))];
  }, [data, now, domains, t]);
  const todayCount = scopeOptions.find((o) => o.id === domainScope)?.count ?? 0;

  const toggleAttention = useCallback((kind: AttentionKind) => { setView("today"); setQueueAttention((p) => (p === kind ? null : kind)); setAttentionNonce((n) => n + 1); }, []);
  const clearAttention = useCallback(() => setQueueAttention(null), []);
  const feishuDaemon = data?.daemons.find((d) => d.key === "feishu_events");

  const openMessage = useCallback((domain: DomainId, id: string) => setMsgTarget({ domain, id }), []);
  const closeMessage = useCallback(() => setMsgTarget(null), []);
  const openBrief = useCallback((target?: BriefTarget) => setBriefTarget(target ?? {}), []);
  const closeBrief = useCallback(() => setBriefTarget(null), []);
  const launchAsk = askController.launch;
  const openAskZeno = useCallback((launch?: AskZenoLaunch) => { if (launch) launchAsk({ ...launch, nonce: Date.now() }); if (view !== "ask") setAskOpen(true); }, [launchAsk, view]);
  const openSettings = useCallback((section?: SettingsSectionRequest) => {
    if (section) setSettingsSection(normalizeSettingsSection(section));
    setSettingsMounted(true); setSettingsOpen(true);
  }, []);
  const closeSettings = useCallback(() => setSettingsOpen(false), []);
  const isDemo = setupFlags.demo || data?.demo === true;
  const welcomeOpen = setupFlags.firstRun && !isDemo && !welcomeDismissed && !welcomeHidden;
  useEffect(() => settingsSectionRequest.on((s) => openSettings(s)), [openSettings]);

  if (loading && !data) {
    // Same markup as the boot splash in index.html, so the hand-off from HTML to React is seamless.
    return <div className="zeno-splash" role="status" aria-label={t.shell.splashAria}><img src="/favicon.svg" alt="" /><span>{t.shell.splashText}</span></div>;
  }

  const patchDesktop = (patch: { launchAtLogin?: boolean; releaseWindowOnHide?: boolean }) => {
    void window.zenoDesktop?.updateSettings(patch).then(setDesktopInfo).catch(() => showToast(t.shell.desktopSettingsFailed));
  };

  return (
    <MotionConfig reducedMotion="user">
    <TooltipProvider>
      <div className="flex h-screen flex-col overflow-hidden bg-[#ebeae5] text-stone-900 lg:flex-row">
        <Toaster position="bottom-right" richColors closeButton toastOptions={{ className: "text-xs font-medium" }} />
        <Sidebar activeView={view} onViewChange={setView} todayCount={todayCount} syncTime={data?.sync_status.last_sync_at} syncing={syncing || statusBusy || askController.streaming} feishuRunning={feishuDaemon?.running} health={data?.health} rulesDirty={domainsDirty || brainDirty || botDirty || codingDirty || statusDirty} onOpenSettings={openSettings} mobileOpen={mobileNavOpen} onMobileOpenChange={setMobileNavOpen} desktopPlatform={desktopPlatform} desktopFullScreen={desktopFullScreen} />
        <MobileTopBar activeView={view} hasAlerts={(data?.health?.alerts?.length ?? 0) > 0} onOpenNav={() => setMobileNavOpen(true)} onOpenAskZeno={() => openAskZeno()} desktopPlatform={desktopPlatform} desktopFullScreen={desktopFullScreen} />

        <main className="flex h-full min-h-0 min-w-0 flex-1 flex-col overflow-hidden bg-white">
          <DomainScopeBar
            domainScope={domainScope} onScopeChange={setDomainScope} scopeOptions={scopeOptions} showScopes={view !== "ask"}
            desktopPlatform={desktopPlatform}
            health={data?.health} onOpenSettings={openSettings}
            reminders={data ? <ReminderBell brief={data.brief} todos={data.todos} onChanged={reloadData} onToast={showToast} onTodosReplaced={replaceDomainTodos} /> : undefined}
          />
          {/* Below the scope bar so desktop window controls / drag region keep the top strip. */}
          {isDemo && <DemoBanner />}
          <div className="flex min-h-0 flex-1 overflow-hidden">
            {data && view === "today" && <TodayCockpit data={data} domainScope={domainScope} attention={queueAttention} attentionNonce={attentionNonce} onToggleAttention={toggleAttention} onClearAttention={clearAttention} keyboardEnabled={!shortcutsBlocked} onChanged={reloadData} onToast={showToast} onTodosReplaced={replaceDomainTodos} onOpenMessage={openMessage} onAskZeno={openAskZeno} onOpenQuickAdd={() => setQuickAddOpen(true)} onOpenBrief={() => openBrief()} />}
            {data && view === "ask" && <AskZenoWorkspace controller={askController} mode="page" domainScope={domainScope} onOpenMessage={openMessage} onToast={showToast} onTodoChanged={reloadData} onOpenBrief={openBrief} />}
          </div>
        </main>

        <MessageContextDrawer target={msgTarget} onClose={closeMessage} raised={briefOpen} />
        <QuickAddDialog open={quickAddOpen} domainScope={domainScope} onClose={() => setQuickAddOpen(false)} onChanged={reloadData} onToast={showToast} />
        <AskZenoDrawer open={askOpen} onClose={() => setAskOpen(false)} onExpandToPage={() => { setAskOpen(false); setView("ask"); }} domainScope={domainScope} controller={askController} onToast={showToast} onOpenMessage={openMessage} onTodoChanged={reloadData} onOpenBrief={openBrief} />
        {data && <BriefModal target={briefTarget} onClose={closeBrief} brief={data.brief} todos={data.todos} domainScope={domainScope} onOpenMessage={openMessage} onGoToToday={() => setView("today")} onAskZeno={openAskZeno} />}

        <WelcomePanel
          open={welcomeOpen}
          onSetup={() => { setWelcomeHidden(true); openSettings("domains"); }}
          onHide={() => setWelcomeHidden(true)}
          onDismiss={() => { writeWelcomeDismissed(true); setWelcomeDismissed(true); }}
        />
        {settingsMounted && (
          <SettingsModal
            open={settingsOpen} section={settingsSection} onSectionChange={setSettingsSection} onClose={closeSettings}
            domainsDirty={domainsDirty} brainDirty={brainDirty} botDirty={botDirty} codingDirty={codingDirty} statusDirty={statusDirty}
            domains={<DomainsConfigPanel onToast={showToast} onChanged={onDomainsSaved} onDirtyChange={setDomainsDirty} />}
            brain={<BrainConfigPanel onToast={showToast} onChanged={() => { reloadData(); void askController.refreshEngines(); }} onDirtyChange={setBrainDirty} />}
            bot={<BotConfigPanel onToast={showToast} onChanged={reloadData} onDirtyChange={setBotDirty} />}
            coding={<CodingLoopPanel onToast={showToast} onDirtyChange={setCodingDirty} />}
            evolution={<EvolutionPanel onToast={showToast} onChanged={reloadData} />}
            status={(
              <StatusPanel
                data={data} desktopInfo={desktopInfo} syncing={syncing} onSync={() => handleSync("all")} onReload={loadData}
                onPatchDesktop={patchDesktop} onOpenSection={setSettingsSection} onToast={showToast}
                onDirtyChange={setStatusDirty} onBusyChange={setStatusBusy}
              />
            )}
          />
        )}
      </div>
    </TooltipProvider>
    </MotionConfig>
  );
}
