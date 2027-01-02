import { useCallback, useEffect, useMemo, useState } from "react";
import { MotionConfig } from "motion/react";
import { Toaster, toast } from "sonner";
import { dismissHealthAlert, fetchConfig, fetchOverview, fetchOverviewStatus, triggerSync } from "./api";
import { TOPICS_WIDTH } from "./components/ask/askLocalState";
import { isWorking } from "./components/ask/childTopics";
import { useAskZeno } from "./components/ask/useAskZeno";
import { DemoBanner, readWelcomeDismissed, writeWelcomeDismissed } from "./components/DemoBanner";
import { type AskZenoLaunch } from "./components/DetailPane";
import { LazyPart, lazyPart, preloadParts } from "./components/LazyPart";
import { type MessageContextTarget } from "./components/MessageContextDrawer";
import { ReminderBell } from "./components/ReminderBell";
import { type SettingsSection } from "./components/SettingsModal";
import { DomainScopeBar, MobileTopBar, Sidebar, type NavView, type ScopeOption } from "./components/Sidebar";
import { TodayCockpit, type GroupBy } from "./components/TodayCockpit";
import { TooltipProvider } from "./components/ui";
import { conversationalSetupRequest, domainsConfigChanged, generalSettingsTabRequest, settingsSectionRequest } from "./configBus";
import { isSingleSpace, useDomains } from "./domains";
import { tr, useT } from "./i18n";
import type {
  DesktopAction,
  DomainId, DomainScope, ZenoDesktopInfo, ZenoDesktopSettingsPatch,
  ZenoUpdateState, OverviewResponse, OverviewStatus, TodoItem,
} from "./types";
import { todoEntityKey, type Segment } from "./utils/cockpit";
import { useAppearance } from "./utils/appearance";
import { filePreviewBus } from "./utils/filePreviewBus";
import { hasOpenOverlay, hasTextSelection, isAltOnly, isEditableTarget, isPlainSingleKey, isPrimaryMod, useSingleKeyShortcuts } from "./utils/shortcuts";
import { errMsg, readJsonStorage, writeJsonStorage } from "./utils/common";
import { logoImageUrl } from "./utils/logoImage";
import { useReplySeen } from "./utils/replySeen";
import { hasUnseenTodoReply, isSessionRunning, isSnoozedNow, lastFinishedAt, type AttentionKind } from "./utils/todoMeta";
import type { ToastOptions } from "./utils/toast";

const AskZenoDrawer = lazyPart(() => import("./components/AskZenoDrawer"), "AskZenoDrawer");
const AskZenoWorkspace = lazyPart(() => import("./components/ask/AskZenoWorkspace"), "AskZenoWorkspace");
const BotConfigPanel = lazyPart(() => import("./components/BotConfigPanel"), "BotConfigPanel");
const BrainConfigPanel = lazyPart(() => import("./components/BrainConfigPanel"), "BrainConfigPanel");
const CodingLoopPanel = lazyPart(() => import("./components/CodingLoopPanel"), "CodingLoopPanel");
const ConfigDraftProvider = lazyPart(() => import("./components/settings/ConfigDraftProvider"), "ConfigDraftProvider");
const EvolutionPanel = lazyPart(() => import("./components/EvolutionPanel"), "EvolutionPanel");
const FilePreviewDialog = lazyPart(() => import("./components/file-preview/FilePreviewDialog"), "FilePreviewDialog");
const GeneralSettingsPanel = lazyPart(() => import("./components/GeneralSettingsPanel"), "GeneralSettingsPanel");
const GlobalSearchDialog = lazyPart(() => import("./components/GlobalSearchDialog"), "GlobalSearchDialog");
const MessageContextDrawer = lazyPart(() => import("./components/MessageContextDrawer"), "MessageContextDrawer");
const QuickAddDialog = lazyPart(() => import("./components/QuickAddDialog"), "QuickAddDialog");
const RemoteAccessPanel = lazyPart(() => import("./components/settings/RemoteAccessPanel"), "RemoteAccessPanel");
const SchedulesPage = lazyPart(() => import("./components/schedules/SchedulesPage"), "SchedulesPage");
const SettingsModal = lazyPart(() => import("./components/SettingsModal"), "SettingsModal");
const SourcesConfigPanel = lazyPart(() => import("./components/settings/SourcesConfigPanel"), "SourcesConfigPanel");
const StatusPanel = lazyPart(() => import("./components/StatusPanel"), "StatusPanel");
const WelcomePanel = lazyPart(() => import("./components/Onboarding"), "WelcomePanel");

export default function App() {
  const domains = useDomains();
  // Single-space mode: only one domain, so every domain picker / badge / scope switch is hidden.
  const single = isSingleSpace(domains.list);
  const t = useT();
  const { theme } = useAppearance();
  const [data, setData] = useState<OverviewResponse | null>(null);
  const [status, setStatus] = useState<OverviewStatus | null>(null);
  // Moves on with the polls, minute by minute: due days and snoozes also change while the data does not.
  const [now, setNow] = useState(() => new Date());
  const [loading, setLoading] = useState(true);
  const [syncing, setSyncing] = useState(false);
  const [defaultView, setDefaultViewState] = useState<NavView>(() => {
    const stored = readJsonStorage<string>("zeno.pref.defaultView", "today");
    return stored === "ask" ? "ask" : "today";
  });
  const setDefaultView = useCallback((next: NavView) => {
    setDefaultViewState(next);
    writeJsonStorage("zeno.pref.defaultView", next);
  }, []);
  const [storedGroupBy, setGroupByState] = useState<GroupBy>(() => {
    try {
      const v = localStorage.getItem("zeno.cockpit.groupBy");
      return v === "domain" || v === "priority" || v === "urgency" ? v : "urgency";
    } catch { return "urgency"; }
  });
  const setGroupBy = useCallback((g: GroupBy) => {
    setGroupByState(g);
    try { localStorage.setItem("zeno.cockpit.groupBy", g); } catch { /* ignore */ }
  }, []);
  // "By domain" is meaningless with one domain; the stored choice is kept for when more domains are added.
  const groupBy: GroupBy = single && storedGroupBy === "domain" ? "urgency" : storedGroupBy;
  const [layoutResetNonce, setLayoutResetNonce] = useState(0);
  const [view, setView] = useState<NavView>(defaultView);
  const [todaySegment, setTodaySegment] = useState<Segment>("queue");
  const [searchOpen, setSearchOpen] = useState(false);
  const [focusTodoRequest, setFocusTodoRequest] = useState<{ key: string; nonce: number } | null>(null);
  const clearFocusTodoRequest = useCallback(() => setFocusTodoRequest(null), []);
  // Lives here because TodayCockpit unmounts while Ask Zeno is open.
  const [selectedTodoKey, setSelectedTodoKey] = useState<string | null>(null);
  const [domainScope, setDomainScope] = useState<DomainScope>("all");
  const [sidebarCollapsed, setSidebarCollapsedState] = useState<boolean>(() => readJsonStorage<boolean>("zeno.layout.sidebarCollapsed", false));
  const setSidebarCollapsed = useCallback((next: boolean) => { setSidebarCollapsedState(next); writeJsonStorage("zeno.layout.sidebarCollapsed", next); }, []);
  const resetLayout = useCallback(() => {
    setSidebarCollapsed(false);
    writeJsonStorage(TOPICS_WIDTH.storageKey, TOPICS_WIDTH.defaultWidth);
    setLayoutResetNonce((n) => n + 1);
  }, [setSidebarCollapsed]);
  const [mobileNavOpen, setMobileNavOpen] = useState(false);

  useEffect(() => { if (domainScope !== "all" && (single || !domains.byId[domainScope])) setDomainScope("all"); }, [domainScope, domains, single]);

  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsSection, setSettingsSection] = useState<SettingsSection>("general");
  const [settingsMounted, setSettingsMounted] = useState(false);
  const [generalDirty, setGeneralDirty] = useState(false);
  const [configDirty, setConfigDirty] = useState(false);
  const [brainDirty, setBrainDirty] = useState(false);
  const [botDirty, setBotDirty] = useState(false);
  const [codingDirty, setCodingDirty] = useState(false);
  const [statusDirty, setStatusDirty] = useState(false);
  const [statusBusy, setStatusBusy] = useState(false);

  const [askOpen, setAskOpen] = useState(false);
  const [quickAddOpen, setQuickAddOpen] = useState(false);
  const [filePreviewOpen, setFilePreviewOpen] = useState(false);
  const [filePreviewMounted, setFilePreviewMounted] = useState(false);
  const [queueAttention, setQueueAttention] = useState<AttentionKind | null>(null);
  const [attentionNonce, setAttentionNonce] = useState(0);
  const [queueTag, setQueueTag] = useState<string | null>(null);
  const [msgTarget, setMsgTarget] = useState<MessageContextTarget | null>(null);
  const [singleKeyShortcuts] = useSingleKeyShortcuts();
  const desktopPlatform = window.zenoDesktop?.platform ?? null;
  const [desktopInfo, setDesktopInfo] = useState<ZenoDesktopInfo | null>(null);
  const [updateState, setUpdateState] = useState<ZenoUpdateState | null>(null);
  const [desktopFullScreen, setDesktopFullScreen] = useState(false);
  /** Asked for in the tray; done once fresh to-dos are there. */
  const [desktopJump, setDesktopJump] = useState<Exclude<DesktopAction, "open-settings" | "open-updates"> | null>(null);
  // First-run / demo flags from GET /api/config.
  const [setupFlags, setSetupFlags] = useState<{ firstRun: boolean; demo: boolean }>({ firstRun: false, demo: false });
  const [welcomeDismissed, setWelcomeDismissed] = useState(readWelcomeDismissed);
  const [welcomeHidden, setWelcomeHidden] = useState(false);
  const [welcomeManualOpen, setWelcomeManualOpen] = useState(false);
  const isDemo = setupFlags.demo || status?.demo === true;
  const welcomeOpen = welcomeManualOpen || (setupFlags.firstRun && !isDemo && !welcomeDismissed && !welcomeHidden);
  const shortcutsBlocked = Boolean(msgTarget) || filePreviewOpen || settingsOpen || mobileNavOpen || askOpen || quickAddOpen || searchOpen || welcomeOpen;

  const showToast = useCallback((msg: string, opts?: ToastOptions) => {
    const sonnerOpts = {
      duration: opts?.action ? 6000 : 3200,
      ...(opts?.action ? { action: { label: opts.action.label, onClick: () => opts.action!.run() } } : {}),
    };
    switch (opts?.tone) {
      case "error": toast.error(msg, sonnerOpts); break;
      case "warning": toast.warning(msg, sonnerOpts); break;
      case "success": toast.success(msg, sonnerOpts); break;
      default: toast(msg, sonnerOpts); break;
    }
  }, []);

  const replaceDomainTodos = useCallback((domain: DomainId, todos: TodoItem[], version?: string) => {
    setData((prev) => prev ? { ...prev, todos: { ...prev.todos, [domain]: todos }, todo_versions: version ? { ...prev.todo_versions, [domain]: version } : prev.todo_versions } : prev);
  }, []);

  const patchDomainTodo = useCallback((todo: TodoItem, version?: string) => {
    setData((prev) => {
      if (!prev) return prev;
      const list = prev.todos[todo.domain] ?? [];
      const next = list.some((t) => t.id === todo.id) ? list.map((t) => (t.id === todo.id ? todo : t)) : [...list, todo];
      return {
        ...prev,
        todos: { ...prev.todos, [todo.domain]: next },
        todo_versions: version ? { ...prev.todo_versions, [todo.domain]: version } : prev.todo_versions,
      };
    });
  }, []);

  /** `fresh`: something was just changed, so an answer already on its way is too old. */
  const loadData = useCallback(async (fresh = false) => {
    try { await Promise.all([fetchOverview(fresh).then(setData), fetchOverviewStatus(fresh).then(setStatus)]); }
    catch (err) { showToast(errMsg(err, tr().shell.loadFailed), { tone: "error" }); }
    finally {
      setLoading(false);
      setNow((prev) => (Math.floor(Date.now() / 60_000) === Math.floor(prev.getTime() / 60_000) ? prev : new Date()));
    }
  }, [showToast]);

  const reloadData = useCallback(() => void loadData(true), [loadData]);
  const reloadAndWait = useCallback(() => loadData(true), [loadData]);
  const loadSetupFlags = useCallback(async () => {
    try {
      const cfg = await fetchConfig();
      const flags = { firstRun: cfg.first_run, demo: cfg.demo };
      setSetupFlags(flags);
      // Once onboarding is done (domains.json or brain.json exists), forget the dismissal so a fresh install greets again.
      if (!flags.firstRun && readWelcomeDismissed()) { writeWelcomeDismissed(false); setWelcomeDismissed(false); }
    } catch { /* offline: keep defaults */ }
  }, []);
  const onDomainsSaved = useCallback(() => {
    domainsConfigChanged.emit("settings");
    reloadData();
    void loadSetupFlags();
  }, [reloadData, loadSetupFlags]);
  const askController = useAskZeno({ onToast: showToast });

  useEffect(() => {
    void loadSetupFlags();
    return domainsConfigChanged.on((src) => {
      if (src !== "settings") { reloadData(); void loadSetupFlags(); }
    });
  }, [reloadData, loadSetupFlags]);

  // Poll faster while an agent works on a to-do, so its card shows the end soon after it happens.
  const agentRunning = useMemo(() => Object.values(data?.todo_workbenches ?? {}).some((byId) => Object.values(byId).some(isSessionRunning)), [data?.todo_workbenches]);
  useEffect(() => {
    void loadData().then(preloadParts);
    const tick = () => { if (!document.hidden) void loadData(); };
    const onVisible = () => { if (!document.hidden) void loadData(); };
    const timer = window.setInterval(tick, agentRunning ? 8000 : 30000);
    document.addEventListener("visibilitychange", onVisible);
    return () => { window.clearInterval(timer); document.removeEventListener("visibilitychange", onVisible); };
  }, [loadData, agentRunning]);

  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (e.defaultPrevented || e.repeat) return;
      if (isPrimaryMod(e) && e.code === "KeyK") {
        if (!searchOpen && (Boolean(msgTarget) || settingsOpen || mobileNavOpen || quickAddOpen || welcomeOpen)) return;
        e.preventDefault();
        setSearchOpen((v) => !v);
      } else if (isPrimaryMod(e) && e.code === "KeyJ") {
        e.preventDefault();
        setAskOpen((v) => (view === "ask" && !v ? false : !v));
      } else if (isPrimaryMod(e) && (e.code === "Comma" || e.key === ",")) {
        e.preventDefault();
        setSettingsMounted(true);
        setSettingsOpen((v) => !v);
      } else if (
        !shortcutsBlocked && !isEditableTarget(e.target) && !hasOpenOverlay()
        && ((isAltOnly(e) && e.code === "KeyN")
          || (singleKeyShortcuts && view === "today" && isPlainSingleKey(e) && e.code === "KeyN" && !hasTextSelection()))
      ) {
        e.preventDefault();
        if (domains.list.length === 0) { setSettingsSection("sources"); setSettingsMounted(true); setSettingsOpen(true); }
        else setQuickAddOpen(true);
      } else if (
        singleKeyShortcuts && !shortcutsBlocked && !isEditableTarget(e.target) && !hasOpenOverlay()
        && isPlainSingleKey(e) && e.key === "/" && !hasTextSelection()
      ) {
        e.preventDefault();
        setSearchOpen(true);
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [view, domains.list.length, shortcutsBlocked, singleKeyShortcuts, searchOpen, msgTarget, settingsOpen, mobileNavOpen, quickAddOpen, welcomeOpen]);

  useEffect(() => {
    const bridge = window.zenoDesktop;
    if (!bridge) return;
    void bridge.getInfo().then((info) => { setDesktopInfo(info); if (typeof info.isFullScreen === "boolean") setDesktopFullScreen(info.isFullScreen); }).catch(() => {});
    void bridge.getUpdateState?.().then((st) => { if (st) setUpdateState(st); }).catch(() => {});
    const offAction = bridge.onAction((action) => {
      if (action === "open-settings") {
        setSettingsSection("general"); setSettingsMounted(true); setSettingsOpen(true);
      } else if (action === "open-updates") {
        generalSettingsTabRequest.emit("data");
        setSettingsSection("general"); setSettingsMounted(true); setSettingsOpen(true);
      } else void loadData(true).then(() => setDesktopJump(action));
    });
    const offFs = bridge.onFullscreenChange?.(setDesktopFullScreen);
    const offUp = bridge.onUpdateState?.(setUpdateState);
    return () => { offAction(); offFs?.(); offUp?.(); };
  }, [loadData]);

  async function handleSync(only = "all") {
    setSyncing(true);
    try {
      const res = await triggerSync(only);
      if (res.ok) { showToast(t.shell.syncDone(res.duration_seconds ?? 0)); await loadData(true); } else showToast(res.error || t.shell.syncFailed, { tone: "error" });
    } catch (err) { showToast(errMsg(err, t.shell.syncError), { tone: "error" }); }
    finally { setSyncing(false); }
  }

  const todoCounts = useMemo(() => {
    const byDomain: Record<DomainId, number> = {};
    let open = 0, snoozed = 0, done = 0;
    for (const d of domains.list) {
      let domOpen = 0;
      for (const item of data?.todos[d.id] ?? []) {
        if (item.done) {
          done++;
        } else {
          const isSnz = isSnoozedNow(item, now);
          if (isSnz) snoozed++;
          if (!item.rejected && !isSnz) {
            domOpen++;
            open++;
          }
        }
      }
      byDomain[d.id] = domOpen;
    }
    return { byDomain, open, snoozed, done };
  }, [data, now, domains.list]);
  const domainCounts = todoCounts.byDomain;
  useReplySeen(); // re-render: `todoUnread` depends on what was opened
  const fullQueueInView = view === "today" && todaySegment === "queue" && domainScope === "all";
  const todoUnread = data !== null && !fullQueueInView && hasUnseenTodoReply(data);
  const totalOpenCount = todoCounts.open;
  const totalSnoozedCount = todoCounts.snoozed;
  const totalDoneCount = todoCounts.done;
  const scopeOptions = useMemo<ScopeOption[]>(() => [
    { id: "all", label: t.shell.scopeAll, count: totalOpenCount },
    ...domains.list.map((d) => ({ id: d.id, label: d.short_label, count: domainCounts[d.id] ?? 0 })),
  ], [totalOpenCount, domains, domainCounts, t]);
  const monthDay = useMemo(() => t.todos.monthDay(now.getMonth() + 1, now.getDate()), [now, t]);

  const toggleAttention = useCallback((kind: AttentionKind) => { setView("today"); setTodaySegment("queue"); setQueueAttention((p) => (p === kind ? null : kind)); setAttentionNonce((n) => n + 1); }, []);
  const clearAttention = useCallback(() => setQueueAttention(null), []);
  const toggleTag = useCallback((tag: string) => setQueueTag((p) => (p && p.toLowerCase() === tag.toLowerCase() ? null : tag)), []);
  const clearTag = useCallback(() => setQueueTag(null), []);
  const feishuDaemon = status?.daemons.find((d) => d.key === "feishu_events");
  const openGlobalSearch = useCallback(() => {
    setSearchOpen(true);
  }, []);
  const handleSelectTodoFromSearch = useCallback((todo: TodoItem, segment: Segment) => {
    setView("today");
    setTodaySegment(segment);
    setDomainScope((prev) => (prev !== "all" && prev !== todo.domain ? "all" : prev));
    setQueueAttention(null);
    setQueueTag(null);
    setFocusTodoRequest({ key: todoEntityKey(todo), nonce: Date.now() });
  }, []);
  const openTodoFromAsk = useCallback((domain: DomainId, id: string) => {
    const todo = data?.todos[domain]?.find((t) => t.id === id);
    if (!todo) { showToast(t.shell.todoNotFound, { tone: "warning" }); return; }
    setAskOpen(false);
    handleSelectTodoFromSearch(todo, todo.done ? "done" : isSnoozedNow(todo, now) ? "snoozed" : "queue");
  }, [data, handleSelectTodoFromSearch, now, showToast, t]);
  const handleSelectDomainFromSearch = useCallback((scope: DomainScope) => {
    setView("today");
    setDomainScope(scope);
  }, []);
  const handleSelectSessionFromSearch = useCallback((sessionId: string) => {
    setAskOpen(false);
    setView("ask");
    void askController.selectSession(sessionId);
  }, [askController.selectSession]);

  const openMessage = useCallback((domain: DomainId, id: string) => setMsgTarget({ domain, id }), []);
  const closeMessage = useCallback(() => setMsgTarget(null), []);
  const launchAsk = askController.launch;
  const openAskZeno = useCallback((launch?: AskZenoLaunch) => { if (launch) launchAsk({ ...launch, nonce: Date.now() }); if (view !== "ask") setAskOpen(true); }, [launchAsk, view]);
  const openSettings = useCallback((section?: SettingsSection) => {
    if (section) setSettingsSection(section);
    setSettingsMounted(true); setSettingsOpen(true);
  }, []);
  const openUpdateWindow = useCallback(() => {
    const openNative = window.zenoDesktop?.openUpdateWindow;
    if (openNative) {
      void openNative();
      return;
    }
    generalSettingsTabRequest.emit("data");
    openSettings("general");
  }, [openSettings]);
  const noDomains = domains.list.length === 0;
  const openQuickAdd = useCallback(() => { if (noDomains) openSettings("sources"); else setQuickAddOpen(true); }, [noDomains, openSettings]);
  const closeSettings = useCallback(() => setSettingsOpen(false), []);
  const handleDismissAlert = useCallback(async (key: string) => {
    try {
      const res = await dismissHealthAlert(key);
      if (res.ok) await reloadAndWait();
      else showToast(res.error || t.shell.health.dismissFailed, { tone: "error" });
    } catch (err) {
      showToast(errMsg(err, t.shell.health.dismissFailed), { tone: "error" });
    }
  }, [reloadAndWait, showToast, t.shell.health.dismissFailed]);
  const openChildTopic = askController.topics.openChild;
  useEffect(() => {
    if (!desktopJump || !data) return;
    setDesktopJump(null);
    setSearchOpen(false); setMsgTarget(null); setMobileNavOpen(false); setAskOpen(false); setSettingsOpen(false);
    if (desktopJump === "quick-add") openQuickAdd();
    else if (desktopJump === "open-queue") { setView("today"); setTodaySegment("queue"); setDomainScope("all"); setQueueAttention(null); setQueueTag(null); }
    else if (desktopJump.open === "todo") openTodoFromAsk(desktopJump.domain, desktopJump.id);
    else if (desktopJump.open === "chat") handleSelectSessionFromSearch(desktopJump.id);
    else if (desktopJump.open === "topic") { setView("ask"); openChildTopic(desktopJump.id); }
    else openSettings(desktopJump.section);
  }, [desktopJump, data, openQuickAdd, openTodoFromAsk, handleSelectSessionFromSearch, openChildTopic, openSettings]);
  const reopenWelcome = useCallback(() => {
    writeWelcomeDismissed(false);
    setWelcomeDismissed(false);
    setWelcomeHidden(false);
    setWelcomeManualOpen(true);
    setSettingsOpen(false);
  }, []);
  const patchDesktop = useCallback(async (patch: ZenoDesktopSettingsPatch): Promise<boolean> => {
    if (!window.zenoDesktop) return false;
    try {
      const info = await window.zenoDesktop.updateSettings(patch);
      setDesktopInfo(info);
      return true;
    } catch {
      if (!patch.shortcut) showToast(t.shell.desktopSettingsFailed, { tone: "error" });
      return false;
    }
  }, [showToast, t.shell.desktopSettingsFailed]);
  useEffect(() => {
    const offSettings = settingsSectionRequest.on((s) => openSettings(s));
    const offSetup = conversationalSetupRequest.on((prompt) => {
      setSettingsOpen(false);
      setAskOpen(false);
      setView("ask");
      if (prompt) launchAsk({ domain: "all", initialPrompt: prompt, nonce: Date.now() });
    });
    const offPreview = filePreviewBus.subscribe(() => setFilePreviewMounted(true));
    return () => { offSettings(); offSetup(); offPreview(); };
  }, [openSettings, launchAsk]);

  if (loading && !data) {
    // Same markup as the boot splash in index.html, so the hand-off from HTML to React is seamless.
    return <div className="zeno-splash" role="status" aria-label={t.shell.splashAria}><img src={logoImageUrl()} alt="" /><span>{t.shell.splashText}</span></div>;
  }

  const sidebarReminderBell = data ? (
    <ReminderBell variant="dot" todos={data.todos} onChanged={reloadData} onToast={showToast} onTodosReplaced={replaceDomainTodos} onTodoPatched={patchDomainTodo} />
  ) : undefined;
  const hasHealthAlerts = (status?.health?.alerts?.length ?? 0) > 0;
  const hasUpdate = updateState?.pending === true;
  const needDesktopTopBar = hasHealthAlerts || desktopPlatform === "win32" || desktopPlatform === "linux";
  const showTopBarOnDesktop = needDesktopTopBar ? "" : "lg:hidden";
  // Without alerts / window controls the bar only holds the scope pills, which single-space mode hides.
  const showScopeBar = (view === "today" && !single) || needDesktopTopBar;
  const mobileReminderBell = data ? (
    <ReminderBell variant="dot" todos={data.todos} onChanged={reloadData} onToast={showToast} onTodosReplaced={replaceDomainTodos} onTodoPatched={patchDomainTodo} />
  ) : undefined;

  return (
    <MotionConfig reducedMotion="user">
    <TooltipProvider>
      <div className="relative flex h-dvh flex-col overflow-clip bg-shell text-stone-900 lg:flex-row lg:p-2">
        <Toaster theme={theme} position="top-center" richColors closeButton toastOptions={{ className: "text-xs font-medium" }} />
        <Sidebar
          activeView={view} onViewChange={setView}
          activeSegment={todaySegment} onSegmentChange={setTodaySegment}
          domainScope={domainScope} onDomainScopeChange={setDomainScope}
          domainCounts={domainCounts}
          openCount={totalOpenCount} snoozedCount={totalSnoozedCount} doneCount={totalDoneCount} monthDay={monthDay}
          askRunning={askController.sessions.filter((s) => (s.id === askController.sessionId && !askController.isNewDraft ? askController.streaming || s.running : s.running)).length + (askController.isNewDraft && askController.streaming ? 1 : 0) + askController.topics.children.filter((c) => isWorking(c.state)).length}
          askNeedsApproval={askController.sessions.some((s) => s.pending_permission) || askController.topics.children.some((c) => c.state === "needs_owner")}
          askUnread={askController.unreadIds.size + askController.topics.children.filter((c) => c.unseen).length} todoUnread={todoUnread}
          finishedAt={lastFinishedAt(data, askController.topics.children, askController.sessions.filter((s) => !s.running && askController.unreadIds.has(s.id)))}
          syncTime={status?.sync_status.last_sync_at ?? undefined}
          syncing={syncing || statusBusy || askController.streaming || askController.sessions.some((s) => s.running)}
          feishuRunning={feishuDaemon?.running} health={status?.health} updateState={updateState}
          rulesDirty={generalDirty || configDirty || brainDirty || botDirty || codingDirty || statusDirty}
          reminders={sidebarReminderBell} onSearch={openGlobalSearch} onSync={() => void handleSync("all")}
          onOpenSettings={openSettings} onOpenUpdateWindow={openUpdateWindow}
          collapsed={sidebarCollapsed} onCollapsedChange={setSidebarCollapsed} layoutResetNonce={layoutResetNonce}
          mobileOpen={mobileNavOpen} onMobileOpenChange={setMobileNavOpen}
          desktopPlatform={desktopPlatform} desktopFullScreen={desktopFullScreen}
        />
        <MobileTopBar activeView={view} hasAlerts={hasHealthAlerts} hasUpdate={hasUpdate} onOpenNav={() => setMobileNavOpen(true)} onSearch={openGlobalSearch} onOpenAskZeno={() => openAskZeno()} desktopPlatform={desktopPlatform} desktopFullScreen={desktopFullScreen} reminders={mobileReminderBell} />

        <main className="relative flex h-full min-h-0 min-w-0 flex-1 flex-col overflow-clip bg-white lg:rounded-2xl lg:border lg:border-border-subtle lg:shadow-sidebar">
          {showScopeBar && (
            <DomainScopeBar
              domainScope={domainScope} onScopeChange={setDomainScope} scopeOptions={scopeOptions}
              showScopes={view === "today" && !single} hideScopesOnDesktop
              desktopPlatform={desktopPlatform} desktopFullScreen={desktopFullScreen}
              health={status?.health} onOpenSettings={openSettings} onDismissAlert={handleDismissAlert}
              className={showTopBarOnDesktop}
            />
          )}
          {/* Below the scope bar so desktop window controls / drag region keep the top strip. */}
          {isDemo && <DemoBanner />}
          <div className="flex min-h-0 flex-1 overflow-hidden">
            {data && view === "today" && (
              <TodayCockpit
                data={data} now={now} domainScope={domainScope} segment={todaySegment} onSegmentChange={setTodaySegment}
                showSegmentTabs={domainScope !== "all"}
                groupBy={groupBy} onGroupByChange={setGroupBy} layoutResetNonce={layoutResetNonce}
                selectedKey={selectedTodoKey} onSelectedKeyChange={setSelectedTodoKey}
                focusRequest={focusTodoRequest} onFocusApplied={clearFocusTodoRequest}
                attention={queueAttention} attentionNonce={attentionNonce}
                onToggleAttention={toggleAttention} onClearAttention={clearAttention}
                tag={queueTag} onToggleTag={toggleTag} onClearTag={clearTag}
                keyboardEnabled={!shortcutsBlocked} onChanged={reloadData} onToast={showToast}
                onTodosReplaced={replaceDomainTodos} onTodoPatched={patchDomainTodo}
                onOpenMessage={openMessage} onOpenQuickAdd={openQuickAdd}
              />
            )}
            {data && view === "ask" && (
              <LazyPart>
                <AskZenoWorkspace controller={askController} mode="page" domainScope={domainScope} onOpenMessage={openMessage} onToast={showToast} onTodoChanged={reloadData} onOpenTodo={openTodoFromAsk} layoutResetNonce={layoutResetNonce} />
              </LazyPart>
            )}
            {view === "schedules" && (
              <LazyPart>
                <SchedulesPage
                  engines={askController.engines} onOpenEngines={askController.refreshEngines}
                  onOpenTopic={handleSelectSessionFromSearch} onRunsChanged={askController.refreshSessions} onToast={showToast}
                />
              </LazyPart>
            )}
          </div>
        </main>

        {msgTarget && (
          <LazyPart>
            <MessageContextDrawer target={msgTarget} onClose={closeMessage} />
          </LazyPart>
        )}
        {searchOpen && (
          <LazyPart>
            <GlobalSearchDialog
              open={searchOpen}
              onClose={() => setSearchOpen(false)}
              data={data}
              sessions={askController.sessions}
              domainCounts={domainCounts}
              activeView={view}
              onSelectTodo={handleSelectTodoFromSearch}
              onSelectSession={handleSelectSessionFromSearch}
              onSelectDomain={handleSelectDomainFromSearch}
              onSelectView={setView}
              onQuickAdd={openQuickAdd}
              onSync={() => void handleSync("all")}
              onOpenSettings={openSettings}
              onAskPrompt={(prompt) => openAskZeno({ domain: domainScope, initialPrompt: prompt })}
            />
          </LazyPart>
        )}
        {quickAddOpen && (
          <LazyPart>
            <QuickAddDialog open={quickAddOpen} domainScope={domainScope} onClose={() => setQuickAddOpen(false)} onChanged={reloadData} onToast={showToast} />
          </LazyPart>
        )}
        {askOpen && (
          <LazyPart>
            <AskZenoDrawer open={askOpen} onClose={() => setAskOpen(false)} onExpandToPage={() => { setAskOpen(false); setView("ask"); }} domainScope={domainScope} controller={askController} onToast={showToast} onOpenMessage={openMessage} onTodoChanged={reloadData} onOpenTodo={openTodoFromAsk} />
          </LazyPart>
        )}

        {welcomeOpen && (
          <LazyPart>
            <WelcomePanel
              open={welcomeOpen}
              isDesktop={Boolean(desktopInfo)}
              firstRun={setupFlags.firstRun}
              onStartChatSetup={() => {
                writeWelcomeDismissed(true);
                setWelcomeDismissed(true);
                setWelcomeHidden(true);
                setWelcomeManualOpen(false);
                reloadData();
                void loadSetupFlags();
                void askController.refreshEngines();
                // The built-in default domain is usable right away: land on Today instead of a domain-setup chat.
                if (setupFlags.firstRun) {
                  setAskOpen(false);
                  setView("today");
                }
              }}
              onOpenManualSettings={() => { setWelcomeHidden(true); setWelcomeManualOpen(false); openSettings("sources"); }}
              onHide={() => { setWelcomeHidden(true); setWelcomeManualOpen(false); }}
              onDismiss={() => { writeWelcomeDismissed(true); setWelcomeDismissed(true); setWelcomeManualOpen(false); }}
              onToast={showToast}
            />
          </LazyPart>
        )}
        {settingsMounted && (
          <LazyPart>
          <ConfigDraftProvider onToast={showToast} onChanged={onDomainsSaved} onDirtyChange={setConfigDirty}>
          <SettingsModal
            open={settingsOpen} section={settingsSection} onSectionChange={setSettingsSection} onClose={closeSettings}
            generalDirty={generalDirty} sourcesDirty={configDirty} brainDirty={brainDirty} botDirty={botDirty} codingDirty={codingDirty} statusDirty={statusDirty}
            attention={{
              general: hasUpdate,
              status: hasHealthAlerts,
            }}
            general={(
              <GeneralSettingsPanel
                data={status}
                defaultView={defaultView} onDefaultViewChange={setDefaultView}
                groupBy={groupBy} onGroupByChange={setGroupBy}
                onResetLayout={resetLayout}
                desktopInfo={desktopInfo} updateState={updateState}
                onPatchDesktop={patchDesktop}
                onReload={reloadData} onReopenWelcome={reopenWelcome}
                onToast={showToast} onDirtyChange={setGeneralDirty}
              />
            )}
            sources={<SourcesConfigPanel onToast={showToast} />}
            brain={<BrainConfigPanel onToast={showToast} onChanged={() => { reloadData(); void askController.refreshEngines(); }} onDirtyChange={setBrainDirty} />}
            bot={<BotConfigPanel onToast={showToast} onChanged={reloadData} onDirtyChange={setBotDirty} />}
            coding={<CodingLoopPanel onToast={showToast} onDirtyChange={setCodingDirty} />}
            evolution={<EvolutionPanel onToast={showToast} onChanged={reloadData} />}
            remote={<RemoteAccessPanel active={settingsOpen && settingsSection === "remote"} onToast={showToast} />}
            status={(
              <StatusPanel
                data={status} desktopInfo={desktopInfo} syncing={syncing} onSync={() => handleSync("all")} onReload={reloadAndWait}
                onOpenSection={setSettingsSection} onDismissAlert={handleDismissAlert} onToast={showToast}
                onDirtyChange={setStatusDirty} onBusyChange={setStatusBusy}
              />
            )}
          />
          </ConfigDraftProvider>
          </LazyPart>
        )}
        {filePreviewMounted && (
          <LazyPart>
            <FilePreviewDialog onOpenChange={setFilePreviewOpen} />
          </LazyPart>
        )}
      </div>
    </TooltipProvider>
    </MotionConfig>
  );
}
