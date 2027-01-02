import { useEffect, useId, useState, type ReactNode } from "react";
import { motion } from "motion/react";
import {
  Activity, AlarmClock, CalendarClock, CheckCircle2, ChevronsUpDown, Home, Keyboard, Layers, LayoutGrid,
  PanelLeftClose, PieChart, Plus, RefreshCw, Search, Settings, SlidersHorizontal, WandSparkles, X,
} from "lucide-react";
import type { DomainId, DomainScope, ZenoHealth, ZenoUpdateState } from "../types";
import { generalSettingsTabRequest } from "../configBus";
import { isSingleSpace, useDomains } from "../domains";
import { useT } from "../i18n";
import type { Segment } from "../utils/cockpit";
import { formatClock } from "../utils/common";
import { SPRING_SNAPPY } from "../utils/motion";
import { getShortcutItems, isMacPlatform, shortcutHint, useSingleKeyShortcuts } from "../utils/shortcuts";
import { getSidebarUpdateMeta } from "../utils/updatePrompt";
import type { SettingsSection } from "./SettingsModal";
import { DomainIconPicker } from "./DomainIconPicker";
import { LazyPart, lazyPart } from "./LazyPart";
import { brandSign, FocusProgressCard, type NavView } from "./SidebarParts";
import { SidebarRail } from "./SidebarRail";
import { ZenoLogo } from "./ZenoLogo";
import { useDictationOffered } from "./voice/voiceStore";
import { Button, Dialog, DialogDescription, DialogTitle, Kbd, Popover, PopoverContent, PopoverTrigger, ResizeHandle, SheetContent, Tooltip, UnseenDot, useResizableWidth } from "./ui";

const UsageDialog = lazyPart(() => import("./UsageDialog"), "UsageDialog");

export { DomainScopeBar, MobileTopBar, type NavView, type ScopeOption } from "./SidebarParts";

export interface SidebarProps {
  activeView: NavView;
  onViewChange: (v: NavView) => void;
  activeSegment: Segment;
  onSegmentChange: (seg: Segment) => void;
  domainScope: DomainScope;
  onDomainScopeChange: (scope: DomainScope) => void;
  domainCounts: Record<DomainId, number>;
  openCount: number;
  snoozedCount: number;
  doneCount: number;
  monthDay: string;
  askRunning?: number;
  askNeedsApproval?: boolean;
  askUnread?: number;
  /** An agent finished a to-do and its reply is neither opened nor on the list in view. */
  todoUnread?: boolean;
  /** When an agent last finished something, in ms. */
  finishedAt?: number;
  syncTime?: string | null;
  syncing?: boolean;
  feishuRunning?: boolean;
  health?: ZenoHealth | null;
  updateState?: ZenoUpdateState | null;
  rulesDirty: boolean;
  reminders?: ReactNode;
  onSearch?: () => void;
  onSync?: () => void;
  onOpenSettings: (section?: SettingsSection) => void;
  onOpenUpdateWindow?: () => void;
  collapsed?: boolean;
  onCollapsedChange?: (collapsed: boolean) => void;
  layoutResetNonce?: number;
  mobileOpen?: boolean;
  onMobileOpenChange?: (open: boolean) => void;
  desktopPlatform?: string | null;
  desktopFullScreen?: boolean;
}

const HEADER_ICON_BTN = "inline-flex size-7 items-center justify-center rounded-lg text-stone-500 transition hover:bg-pill hover:text-stone-900 active:scale-95";
const NAV_ROW_BASE = "group relative flex w-full items-center gap-2.5 rounded-xl px-2.5 py-[7px] text-sm transition-colors duration-150";
const UTILITY_ROW = "flex w-full items-center gap-2.5 rounded-xl px-2.5 py-[7px] text-sm text-stone-600 transition-colors hover:bg-pill/80 hover:text-stone-900";

function SidebarBody({
  activeView, onViewChange, activeSegment, onSegmentChange, domainScope, onDomainScopeChange,
  domainCounts, openCount, snoozedCount, doneCount, monthDay,
  askRunning = 0, askNeedsApproval = false, askUnread = 0, todoUnread = false, finishedAt,
  syncTime, syncing, feishuRunning, health, updateState, rulesDirty,
  reminders, onSearch, onSync, onOpenSettings, onOpenUpdateWindow, onCollapse, onCloseMobile, onOpenUsage,
  desktopPlatform, desktopFullScreen, shown = true,
}: Omit<SidebarProps, "mobileOpen" | "onMobileOpenChange" | "collapsed" | "onCollapsedChange"> & {
  onCollapse?: () => void;
  onCloseMobile?: () => void;
  onOpenUsage: () => void;
  shown?: boolean;
}) {
  const domains = useDomains();
  const t = useT();
  const ts = t.shell.sidebar;
  const [singleKeyShortcuts] = useSingleKeyShortcuts();
  const isMac = isMacPlatform(desktopPlatform);
  const hasDictation = useDictationOffered();
  const shortcutItems = getShortcutItems(isMac, singleKeyShortcuts, hasDictation);
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const [brandMenuOpen, setBrandMenuOpen] = useState(false);
  const [brandHovered, setBrandHovered] = useState(false);
  const [pokeCount, setPokeCount] = useState(0);
  const quickPillId = useId();
  const hasAlerts = Array.isArray(health?.alerts) && health.alerts.length > 0;
  const updateMeta = getSidebarUpdateMeta(updateState, t.shell.update);
  const showMacStrip = !onCloseMobile && desktopPlatform === "darwin" && !desktopFullScreen;
  const dragCls = !onCloseMobile && desktopPlatform ? "zeno-drag" : "";
  const noDragCls = !onCloseMobile && desktopPlatform ? "zeno-no-drag" : "";

  const allActive = activeView === "today" && domainScope === "all";

  const selectTodaySegment = (seg: Segment) => {
    onViewChange("today");
    onDomainScopeChange("all");
    onSegmentChange(seg);
    onCloseMobile?.();
  };

  const selectSpace = (id: DomainId) => {
    if (activeView === "today" && domainScope === id) {
      onDomainScopeChange("all");
      onSegmentChange("queue");
    } else {
      onDomainScopeChange(id);
      onSegmentChange("queue");
      if (activeView !== "today") onViewChange("today");
    }
    onCloseMobile?.();
  };

  const navItems: Array<{
    key: string;
    label: string;
    Icon: typeof Layers;
    active: boolean;
    count: number | null;
    onClick: () => void;
  }> = [
    {
      key: "queue",
      label: ts.nav.queue,
      Icon: Layers,
      active: allActive && activeSegment === "queue",
      count: openCount > 0 ? openCount : null,
      onClick: () => selectTodaySegment("queue"),
    },
    {
      key: "snoozed",
      label: ts.nav.snoozed,
      Icon: AlarmClock,
      active: allActive && activeSegment === "snoozed",
      count: snoozedCount > 0 ? snoozedCount : null,
      onClick: () => selectTodaySegment("snoozed"),
    },
    {
      key: "done",
      label: ts.nav.done,
      Icon: CheckCircle2,
      active: allActive && activeSegment === "done",
      count: doneCount > 0 ? doneCount : null,
      onClick: () => selectTodaySegment("done"),
    },
    {
      key: "schedules",
      label: t.shell.views.schedules,
      Icon: CalendarClock,
      active: activeView === "schedules",
      count: null,
      onClick: () => { onViewChange("schedules"); onCloseMobile?.(); },
    },
  ];

  return (
    <div className="flex h-full flex-col bg-sidebar text-stone-900 select-none">
      {showMacStrip && <div className="zeno-drag h-8 shrink-0" />}

      {/* Top Brand Header + Utility Icon Trio */}
      <div className={`flex shrink-0 items-center justify-between gap-1 px-3 pb-2 ${showMacStrip ? "pt-0.5" : "pt-3"} ${dragCls}`}>
        <div className={`flex shrink-0 items-center gap-1 ${noDragCls}`}>
          <button
            type="button"
            onClick={() => setPokeCount((n) => n + 1)}
            onMouseEnter={() => setBrandHovered(true)}
            onMouseLeave={() => setBrandHovered(false)}
            aria-label="Zeno"
            className="flex shrink-0 items-center justify-center rounded-lg p-0.5 transition active:scale-[0.95]"
          >
            <ZenoLogo size={36} busy={Boolean(syncing)} sign={brandSign(askNeedsApproval, hasAlerts)} brief signFirst finishedAt={finishedAt} sleepy expressive hovered={brandHovered} pokeSignal={pokeCount} listenReactions={shown && !onCloseMobile} paused={!shown} />
          </button>
          <Popover open={brandMenuOpen} onOpenChange={setBrandMenuOpen}>
            <PopoverTrigger asChild>
              <button
                type="button"
                aria-label={ts.workspaceMenu}
                className="inline-flex shrink-0 items-center gap-1 rounded-lg px-1.5 py-1 text-left transition hover:bg-pill"
              >
                <span className="whitespace-nowrap text-base font-semibold leading-none tracking-[-0.025em] text-stone-900">Zeno</span>
                <ChevronsUpDown className="h-3.5 w-3.5 shrink-0 text-stone-400" aria-hidden="true" />
              </button>
            </PopoverTrigger>
            <PopoverContent align="start" sideOffset={6} className="w-56 space-y-1 p-1.5">
              {onSync && (
                <button
                  type="button"
                  disabled={syncing}
                  onClick={() => { setBrandMenuOpen(false); onSync(); }}
                  className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left text-sub font-medium text-stone-700 transition hover:bg-pill hover:text-stone-900 disabled:opacity-50"
                >
                  <RefreshCw className={`h-3.5 w-3.5 text-stone-400 ${syncing ? "animate-spin" : ""}`} />
                  <span className="min-w-0 flex-1 truncate">{syncing ? ts.syncing : ts.syncNow}</span>
                  {syncTime && <span className="shrink-0 text-xs tabular-nums text-stone-400">{formatClock(syncTime)}</span>}
                </button>
              )}
              <button
                type="button"
                onClick={() => { setBrandMenuOpen(false); onOpenSettings("status"); onCloseMobile?.(); }}
                className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left text-sub font-medium text-stone-700 transition hover:bg-pill hover:text-stone-900"
              >
                <Activity className="h-3.5 w-3.5 text-stone-400" />
                <span className="min-w-0 flex-1 truncate">{ts.runtimeStatus}</span>
                <span className={`size-1.5 shrink-0 rounded-full ${hasAlerts ? "bg-brand" : feishuRunning ? "bg-emerald-500" : "bg-amber-500"}`} />
              </button>
              <button
                type="button"
                onClick={() => { setBrandMenuOpen(false); onOpenSettings("general"); onCloseMobile?.(); }}
                className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left text-sub font-medium text-stone-700 transition hover:bg-pill hover:text-stone-900"
              >
                <SlidersHorizontal className="h-3.5 w-3.5 text-stone-400" />
                <span>{ts.generalSettings}</span>
              </button>
              <button
                type="button"
                onClick={() => { setBrandMenuOpen(false); onOpenSettings("sources"); onCloseMobile?.(); }}
                className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left text-sub font-medium text-stone-700 transition hover:bg-pill hover:text-stone-900"
              >
                <Settings className="h-3.5 w-3.5 text-stone-400" />
                <span>{ts.manageSpaces}</span>
              </button>
            </PopoverContent>
          </Popover>
        </div>

        <div className={`flex shrink-0 items-center gap-0.5 ${noDragCls}`}>
          {reminders}
          {onSearch && (
            <Tooltip content={ts.search} shortcut={shortcutHint("search", isMac)} side="bottom">
              <button type="button" onClick={() => { onSearch(); onCloseMobile?.(); }} aria-label={ts.search} className={HEADER_ICON_BTN}>
                <Search className="h-4 w-4" />
              </button>
            </Tooltip>
          )}
          {onCloseMobile ? (
            <Button variant="ghost" size="icon-xs" onClick={onCloseMobile} aria-label={t.shell.closeNav}>
              <X className="h-4 w-4" />
            </Button>
          ) : onCollapse ? (
            <Tooltip content={ts.collapse} side="bottom">
              <button type="button" onClick={onCollapse} aria-label={ts.collapse} className={HEADER_ICON_BTN}>
                <PanelLeftClose className="h-4 w-4" />
              </button>
            </Tooltip>
          ) : null}
        </div>
      </div>

      {/* Primary Two-Pill Quick Switcher (Home / Ask Zeno) */}
      <div className="flex shrink-0 items-center gap-1 px-3 pt-1 pb-2.5" role="tablist" aria-label={t.shell.mainViews}>
        {(
          [
            { id: "today" as const, Icon: Home, label: t.shell.views.today },
            { id: "ask" as const, Icon: WandSparkles, label: t.shell.views.ask },
          ]
        ).map(({ id, Icon, label }) => {
          const active = activeView === id;
          return (
            <button
              key={id}
              type="button"
              role="tab"
              aria-selected={active}
              onClick={() => {
                onViewChange(id);
                // Coming back from Ask Zeno keeps the workspace and tab; only a click while already here resets them.
                if (id === "today" && activeView === "today") { onDomainScopeChange("all"); onSegmentChange("queue"); }
                onCloseMobile?.();
              }}
              className={`relative inline-flex items-center gap-1.5 rounded-full px-3 py-1.5 text-sm transition-colors duration-150 ${
                active ? "font-semibold text-stone-900" : "font-medium text-stone-500 hover:bg-pill/70 hover:text-stone-900"
              }`}
            >
              {active && (
                <motion.span
                  layoutId={`quick-${quickPillId}`}
                  transition={SPRING_SNAPPY}
                  aria-hidden="true"
                  className="pointer-events-none absolute inset-0 z-[1] rounded-full bg-pill"
                />
              )}
              <Icon className={`relative z-10 h-3.5 w-3.5 shrink-0 ${active ? "text-stone-900" : "text-stone-400"}`} aria-hidden="true" />
              <span className="relative z-10 whitespace-nowrap">{label}</span>
              {id === "today" && todoUnread && <UnseenDot className="z-10" />}
              {id === "ask" && (askNeedsApproval || askRunning > 0 || askUnread > 0) && (
                <span className="relative z-10 inline-flex items-center gap-1">
                  {askNeedsApproval ? (
                    <span className="size-1.5 rounded-full bg-brand" />
                  ) : askRunning > 0 ? (
                    <span className="size-1.5 animate-pulse rounded-full bg-brand" />
                  ) : (
                    <span className="size-1.5 rounded-full bg-emerald-500" />
                  )}
                </span>
              )}
            </button>
          );
        })}
      </div>

      {/* Scrollable Navigation + Spaces */}
      <div className="relative min-h-0 flex-1 overflow-y-auto px-2.5 pb-3">
        <nav className="space-y-0.5" aria-label={t.shell.mainViews}>
          {navItems.map(({ key, label, Icon, active, count, onClick }) => (
            <button
              key={key}
              type="button"
              aria-current={active ? "page" : undefined}
              onClick={onClick}
              className={`${NAV_ROW_BASE} ${
                active
                  ? "bg-brand-tint/80 font-medium text-brand-ink"
                  : "text-stone-700 hover:bg-pill/75 hover:text-stone-900"
              }`}
            >
              <Icon className={`h-4 w-4 shrink-0 transition-colors ${active ? "text-brand" : "text-stone-400 group-hover:text-stone-600"}`} aria-hidden="true" />
              <span className="min-w-0 flex-1 truncate text-left">{label}</span>
              {count !== null && (
                <span className={`shrink-0 text-xs tabular-nums ${active ? "font-semibold text-brand-ink" : "text-stone-400"}`}>
                  {count}
                </span>
              )}
            </button>
          ))}
        </nav>

        {/* Spaces (Domains) Section — hidden in single-space mode */}
        {!isSingleSpace(domains.list) && (
          <div className="mt-5">
            <div className="group/sp mb-1.5 flex items-center justify-between px-2.5">
              <span className="text-xs font-medium text-stone-400">{ts.spaces}</span>
              <Tooltip content={ts.manageSpaces} side="right">
                <button
                  type="button"
                  onClick={() => { onOpenSettings("sources"); onCloseMobile?.(); }}
                  aria-label={ts.manageSpaces}
                  className="flex size-5 items-center justify-center rounded-md text-stone-400 opacity-0 transition group-hover/sp:opacity-100 hover:bg-pill hover:text-stone-700 focus-visible:opacity-100"
                >
                  <Plus className="h-3.5 w-3.5" />
                </button>
              </Tooltip>
            </div>
            <div className="space-y-0.5" role="group" aria-label={t.shell.scopeSwitch}>
              <button
                type="button"
                aria-pressed={allActive}
                onClick={() => selectTodaySegment("queue")}
                className={`flex w-full items-center gap-2 rounded-xl py-1 pr-2.5 pl-2 text-left text-sm transition-colors duration-150 ${
                  allActive
                    ? "bg-pill font-medium text-stone-900"
                    : "text-stone-700 hover:bg-pill/75 hover:text-stone-900"
                }`}
              >
                <span aria-hidden="true" className="shrink-0 p-0.5">
                  <span className="zeno-space-badge-mono flex size-[22px] items-center justify-center rounded-[6px]">
                    <LayoutGrid className="h-[13.5px] w-[13.5px] stroke-[1.9]" />
                  </span>
                </span>
                <span className="min-w-0 flex-1 truncate">{ts.allSpaces}</span>
                {openCount > 0 && (
                  <span className={`shrink-0 text-xs tabular-nums ${allActive ? "font-medium text-stone-600" : "text-stone-400"}`}>
                    {openCount}
                  </span>
                )}
              </button>
              {domains.list.map((d, idx) => {
                const active = activeView === "today" && domainScope === d.id;
                const count = domainCounts[d.id] ?? 0;
                return (
                  <div
                    key={d.id}
                    className={`group relative flex w-full items-center rounded-xl transition-colors duration-150 ${
                      active
                        ? "bg-pill font-medium text-stone-900"
                        : "text-stone-700 hover:bg-pill/75 hover:text-stone-900"
                    }`}
                  >
                    <div className="pl-2">
                      <DomainIconPicker domain={d} index={idx} />
                    </div>
                    <button
                      type="button"
                      aria-pressed={active}
                      onClick={() => selectSpace(d.id)}
                      className="flex min-w-0 flex-1 items-center gap-2 py-[7px] pr-2.5 pl-2 text-left text-sm"
                    >
                      <span className="min-w-0 flex-1 truncate">{d.label}</span>
                      {count > 0 && (
                        <span className={`shrink-0 text-xs tabular-nums ${active ? "font-medium text-stone-600" : "text-stone-400"}`}>
                          {count}
                        </span>
                      )}
                    </button>
                  </div>
                );
              })}
            </div>
          </div>
        )}
      </div>

      {/* Bottom Floating Focus Progress Card + Utility Links + Recessed Status Footer */}
      <div className="shrink-0 space-y-2.5 px-2.5 pt-2 pb-2.5">
        <FocusProgressCard
          doneCount={doneCount}
          openCount={openCount}
          monthDay={monthDay}
          onClick={() => selectTodaySegment(activeSegment === "done" ? "queue" : "done")}
        />

        <div className="space-y-0.5 pt-0.5">
          <button type="button" onClick={() => { onOpenUsage(); onCloseMobile?.(); }} className={UTILITY_ROW}>
            <PieChart className="h-4 w-4 shrink-0 text-stone-400" aria-hidden="true" />
            <span className="truncate">{t.shell.usage}</span>
          </button>

          <Popover open={shortcutsOpen} onOpenChange={setShortcutsOpen}>
            <PopoverTrigger asChild>
              <button type="button" className={UTILITY_ROW}>
                <Keyboard className="h-4 w-4 shrink-0 text-stone-400" aria-hidden="true" />
                <span className="min-w-0 flex-1 truncate text-left">{t.shell.shortcuts.title}</span>
              </button>
            </PopoverTrigger>
            <PopoverContent align="start" side="right" sideOffset={10} className="w-80 space-y-2.5">
              <div className="text-xs font-semibold text-stone-900">{t.shell.shortcuts.title}</div>
              <ul className="space-y-1.5">
                {shortcutItems.map((item) => (
                  <li key={item.desc} className="flex items-center justify-between gap-2 text-xs">
                    <span className="text-stone-600">{t.shell.shortcuts[item.desc]}</span>
                    <span className="flex shrink-0 items-center gap-1">
                      {item.keys.map((k, idx) => <Kbd key={`${item.desc}-${idx}`}>{k}</Kbd>)}
                      {item.singleKeys && (
                        <>
                          <span className="px-0.5 text-2xs text-stone-400">/</span>
                          {item.singleKeys.map((k, idx) => <Kbd key={`${item.desc}-s-${idx}`}>{k}</Kbd>)}
                        </>
                      )}
                    </span>
                  </li>
                ))}
              </ul>
              <div className="flex justify-end border-t border-border-subtle pt-2">
                <Button
                  variant="ghost"
                  size="xs"
                  onClick={() => {
                    setShortcutsOpen(false);
                    generalSettingsTabRequest.emit("network");
                    onOpenSettings("general");
                    onCloseMobile?.();
                  }}
                >
                  {t.shell.shortcuts.customize}
                </Button>
              </div>
            </PopoverContent>
          </Popover>

          <div className="flex w-full items-center gap-1 rounded-xl text-sm text-stone-600 transition-colors hover:bg-pill/80 hover:text-stone-900">
            <button
              type="button"
              onClick={() => { onOpenSettings(); onCloseMobile?.(); }}
              className="flex min-w-0 flex-1 items-center gap-2.5 rounded-xl py-[7px] pr-1.5 pl-2.5 text-left"
            >
              <Settings className="h-4 w-4 shrink-0 text-stone-400" aria-hidden="true" />
              <span className="min-w-0 flex-1 truncate">{t.shell.settings}</span>
              {(hasAlerts || rulesDirty) && (
                <span className={`size-1.5 shrink-0 rounded-full ${hasAlerts ? "bg-brand" : "bg-amber-400"}`} />
              )}
            </button>
            {updateMeta && (
              <Tooltip content={updateMeta.tooltip} side="right">
                <button
                  type="button"
                  data-update-badge={updateState?.status}
                  aria-label={updateMeta.tooltip}
                  onClick={() => {
                    if (onOpenUpdateWindow) onOpenUpdateWindow();
                    else onOpenSettings("general");
                    onCloseMobile?.();
                  }}
                  className="mr-1.5 inline-flex shrink-0 items-center gap-1 rounded-full border border-brand-border/80 bg-brand-tint px-1.5 py-0.5 text-2xs font-medium tabular-nums text-brand-ink transition hover:bg-brand-tint-hover"
                >
                  <span
                    aria-hidden="true"
                    className={`size-1.5 shrink-0 rounded-full bg-brand ${updateMeta.pulsing ? "animate-pulse" : ""}`}
                  />
                  {updateMeta.badge}
                </button>
              </Tooltip>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}

export function Sidebar({
  collapsed = false, onCollapsedChange, layoutResetNonce = 0, mobileOpen = false, onMobileOpenChange, ...bodyProps
}: SidebarProps) {
  const t = useT();
  const [usageOpen, setUsageOpen] = useState(false);
  const openUsage = () => setUsageOpen(true);
  const sidebarResize = useResizableWidth({ storageKey: "zeno.layout.sidebarWidth.v2", defaultWidth: 260, min: 244, max: 320 });
  const resetSidebarWidth = sidebarResize.reset;
  useEffect(() => { if (layoutResetNonce > 0) resetSidebarWidth(); }, [layoutResetNonce, resetSidebarWidth]);

  const showMacStrip = bodyProps.desktopPlatform === "darwin" && !bodyProps.desktopFullScreen;
  const railWidth = showMacStrip ? 72 : 56;
  const currentWidth = collapsed ? railWidth : sidebarResize.width;

  return (
    <>
      <aside
        style={{ width: currentWidth }}
        className={`relative hidden h-full shrink-0 overflow-hidden rounded-2xl border border-border-subtle bg-sidebar shadow-sidebar lg:flex ${
          sidebarResize.dragging
            ? "transition-none"
            : "transition-[width] duration-220 ease-[cubic-bezier(0.16,1,0.3,1)] motion-reduce:transition-none"
        }`}
      >
        {/* Full sidebar content stays at its true width so text never wraps or squishes during transition */}
        <div
          inert={collapsed}
          aria-hidden={collapsed || undefined}
          style={{ width: sidebarResize.width }}
          className={`h-full shrink-0 transition-[opacity,transform] duration-180 ease-[cubic-bezier(0.16,1,0.3,1)] motion-reduce:transition-none ${
            collapsed ? "pointer-events-none -translate-x-2 opacity-0" : "translate-x-0 opacity-100"
          }`}
        >
          <SidebarBody
            {...bodyProps}
            reminders={collapsed ? undefined : bodyProps.reminders}
            shown={!collapsed}
            onOpenUsage={openUsage}
            onCollapse={onCollapsedChange ? () => onCollapsedChange(true) : undefined}
          />
        </div>

        {/* Slim collapsed icon rail crossfades in-place with zero vertical layout shift on the main pane */}
        <div
          inert={!collapsed}
          aria-hidden={!collapsed || undefined}
          className={`absolute inset-0 transition-[opacity,transform] duration-180 ease-[cubic-bezier(0.16,1,0.3,1)] motion-reduce:transition-none ${
            collapsed ? "translate-x-0 opacity-100" : "pointer-events-none translate-x-1 opacity-0"
          }`}
        >
          <SidebarRail
            shown={collapsed}
            activeView={bodyProps.activeView}
            onViewChange={bodyProps.onViewChange}
            activeSegment={bodyProps.activeSegment}
            onSegmentChange={bodyProps.onSegmentChange}
            domainScope={bodyProps.domainScope}
            onDomainScopeChange={bodyProps.onDomainScopeChange}
            domainCounts={bodyProps.domainCounts}
            openCount={bodyProps.openCount}
            snoozedCount={bodyProps.snoozedCount}
            doneCount={bodyProps.doneCount}
            askRunning={bodyProps.askRunning}
            askNeedsApproval={bodyProps.askNeedsApproval}
            askUnread={bodyProps.askUnread}
            todoUnread={bodyProps.todoUnread}
            finishedAt={bodyProps.finishedAt}
            syncing={bodyProps.syncing}
            health={bodyProps.health}
            updateState={bodyProps.updateState}
            rulesDirty={bodyProps.rulesDirty}
            reminders={collapsed ? bodyProps.reminders : undefined}
            onSearch={bodyProps.onSearch}
            onOpenSettings={bodyProps.onOpenSettings}
            onExpand={() => onCollapsedChange?.(false)}
            desktopPlatform={bodyProps.desktopPlatform}
            desktopFullScreen={bodyProps.desktopFullScreen}
          />
        </div>
      </aside>
      <div
        inert={collapsed}
        aria-hidden={collapsed || undefined}
        className={`hidden h-full shrink-0 transition-opacity duration-150 lg:flex ${
          collapsed ? "pointer-events-none opacity-0" : "opacity-100"
        }`}
      >
        <ResizeHandle
          {...sidebarResize.handleProps}
          label={t.shell.resizeSidebar}
          className="mx-0.5 bg-transparent"
        />
      </div>
      {onMobileOpenChange && (
        <Dialog open={mobileOpen} onOpenChange={onMobileOpenChange}>
          <SheetContent side="left" aria-label={t.shell.navAria}>
            <DialogTitle className="sr-only">{t.shell.navTitle}</DialogTitle>
            <DialogDescription className="sr-only">{t.shell.navDescription}</DialogDescription>
            <SidebarBody {...bodyProps} onOpenUsage={openUsage} onCloseMobile={() => onMobileOpenChange(false)} />
          </SheetContent>
        </Dialog>
      )}
      {usageOpen && (
        <LazyPart>
          <UsageDialog open={usageOpen} onOpenChange={setUsageOpen} />
        </LazyPart>
      )}
    </>
  );
}
