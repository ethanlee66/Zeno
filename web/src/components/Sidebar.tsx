import { useId, useState, type ReactNode } from "react";
import { motion } from "motion/react";
import { ChartNoAxesColumn, CircleAlert, Keyboard, ListTodo, Menu, Minus, Settings, Square, TriangleAlert, X } from "lucide-react";
import type { DomainScope, ZenoHealth } from "../types";
import { DOM_CLS, domStyle, useDomains } from "../domains";
import { useT, type Messages } from "../i18n";
import { formatClock } from "../utils/common";
import { SPRING_SNAPPY } from "../utils/motion";
import { ZenoLogo, ZenoGlyph } from "./ZenoLogo";
import { UsageDialog } from "./UsageDialog";
import { Button, Dialog, DialogDescription, DialogTitle, Kbd, Popover, PopoverContent, PopoverTrigger, ResizeHandle, SheetContent, Tooltip, useResizableWidth } from "./ui";

export type NavView = "today" | "ask";
export interface ScopeOption { id: DomainScope; label: string; count: number; }
export interface SidebarProps {
  activeView: NavView; onViewChange: (v: NavView) => void; todayCount: number;
  askRunning?: number; askNeedsApproval?: boolean; askUnread?: number;
  syncTime?: string | null;
  syncing?: boolean; feishuRunning?: boolean; health?: ZenoHealth | null; rulesDirty: boolean;
  onOpenSettings: (section?: "domains" | "status") => void; mobileOpen?: boolean; onMobileOpenChange?: (open: boolean) => void;
  desktopPlatform?: string | null; desktopFullScreen?: boolean;
}

type ShortcutKey = keyof Messages["shell"]["shortcuts"];
export const SHORTCUT_ITEMS: { keys: string[]; desc: Exclude<ShortcutKey, "title"> }[] = [
  { keys: ["J", "K"], desc: "moveSelection" }, { keys: ["L"], desc: "later" }, { keys: ["X"], desc: "toggleDone" },
  { keys: ["N"], desc: "quickAdd" }, { keys: ["/"], desc: "search" },
  { keys: ["1–3"], desc: "switchTabs" }, { keys: ["Enter"], desc: "focusDetail" },
  { keys: ["Esc"], desc: "back" }, { keys: ["⌘", "J"], desc: "askZeno" },
];

const NAV_VIEWS: Array<[NavView, typeof ListTodo | typeof ZenoGlyph]> = [["today", ListTodo], ["ask", ZenoGlyph]];
const WIN_CONTROLS: Array<["minimize" | "maximize" | "close", typeof Minus, string]> = [
  ["minimize", Minus, "hover:bg-stone-200/70 hover:text-stone-900"],
  ["maximize", Square, "hover:bg-stone-200/70 hover:text-stone-900"],
  ["close", X, "hover:bg-rose-100 hover:text-rose-700"],
];
const DOCK_BTN = "flex h-8 w-8 items-center justify-center rounded-md text-stone-600 transition hover:bg-stone-300/45 hover:text-stone-950";

function SidebarBody({
  activeView, onViewChange, todayCount, askRunning = 0, askNeedsApproval = false, askUnread = 0, syncTime, syncing, feishuRunning, health, rulesDirty,
  onOpenSettings, onCloseMobile, onOpenUsage, desktopPlatform, desktopFullScreen,
}: Omit<SidebarProps, "mobileOpen" | "onMobileOpenChange"> & { onCloseMobile?: () => void; onOpenUsage: () => void }) {
  const t = useT();
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const [brandHovered, setBrandHovered] = useState(false);
  const [pokeCount, setPokeCount] = useState(0);
  const navPillId = useId();
  const hasAlerts = Array.isArray(health?.alerts) && health.alerts.length > 0;
  const showMacStrip = !onCloseMobile && desktopPlatform === "darwin" && !desktopFullScreen;
  const dragCls = !onCloseMobile && desktopPlatform ? "zeno-drag" : "";
  const noDragCls = !onCloseMobile && desktopPlatform ? "zeno-no-drag" : "";

  const syncBtn = (
    <Tooltip content={t.shell.lastSync(syncTime || "—")}>
      <button type="button" onClick={() => { onOpenSettings("status"); onCloseMobile?.(); }} className={`${noDragCls} inline-flex items-center gap-1.5 rounded-md px-2 py-1 text-xs font-medium text-stone-500 transition hover:bg-stone-300/45 hover:text-stone-900`}>
        <span className={`h-1.5 w-1.5 rounded-full ${feishuRunning ? "bg-emerald-500" : "bg-amber-500"}`} />
        <span className="font-mono tabular-nums">{formatClock(syncTime)}</span>
      </button>
    </Tooltip>
  );

  return (
    <div className="flex h-full flex-col bg-[#ebeae5] text-stone-800 select-none">
      {showMacStrip && <div className="zeno-drag flex h-11 shrink-0 items-center justify-end px-3">{syncBtn}</div>}
      <div className={`flex items-center justify-between gap-2 px-3.5 pb-2.5 ${showMacStrip ? "pt-0.5" : "pt-3"} ${dragCls}`}>
        <button type="button" onClick={() => setPokeCount((n) => n + 1)} onMouseEnter={() => setBrandHovered(true)} onMouseLeave={() => setBrandHovered(false)} aria-label="Zeno" className={`${noDragCls} group -mx-1.5 flex min-w-0 items-center gap-2.5 rounded-xl px-1.5 py-1 text-left transition-colors hover:bg-stone-900/[0.045] active:scale-[0.985]`}>
          <ZenoLogo size={34} busy={Boolean(syncing)} hovered={brandHovered} pokeSignal={pokeCount} listenReactions={!onCloseMobile} />
          <span className="truncate text-xl font-semibold leading-none tracking-[-0.035em] text-stone-900">Zeno</span>
        </button>
        <div className="flex items-center gap-1.5">
          {!showMacStrip && syncBtn}
          {onCloseMobile && <Button variant="ghost" size="icon-xs" onClick={onCloseMobile} aria-label={t.shell.closeNav}><X className="h-4 w-4" /></Button>}
        </div>
      </div>
      <div className="mx-3.5 mb-2 border-b border-stone-900/[0.06]" />
      <div className="min-h-0 flex-1 space-y-5 overflow-y-auto px-2.5 py-1">
        <nav className="space-y-1" aria-label={t.shell.mainViews}>
          {NAV_VIEWS.map(([id, Icon]) => {
            const active = activeView === id, count = id === "today" && todayCount > 0 ? todayCount : null;
            return (
              <button key={id} type="button" onClick={() => { onViewChange(id); onCloseMobile?.(); }} className={`relative flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-sm transition-colors duration-150 ${active ? "font-semibold text-stone-950" : "text-stone-700 hover:bg-stone-300/45 hover:text-stone-950"}`}>
                {active && (
                  <motion.span
                    layoutId={`nav-${navPillId}`}
                    transition={SPRING_SNAPPY}
                    aria-hidden="true"
                    className="pointer-events-none absolute inset-0 z-[1] rounded-lg bg-white shadow-xs ring-1 ring-stone-900/[0.08]"
                  />
                )}
                <Icon className={`relative z-10 h-4 w-4 shrink-0 transition-colors duration-150 ${active ? "text-stone-950" : "text-stone-500"}`} />
                <span className="relative z-10 min-w-0 flex-1 truncate text-left">{t.shell.views[id]}</span>
                {count !== null && <span className={`relative z-10 text-xs tabular-nums transition-colors duration-150 ${active ? "font-medium text-stone-600" : "text-stone-500"}`}>{count}</span>}
                {id === "ask" && (askNeedsApproval || askRunning > 0 || askUnread > 0) && (
                  <span className="relative z-10 inline-flex items-center gap-1">
                    {askNeedsApproval ? (
                      <span className="size-2 rounded-full bg-rose-500" />
                    ) : askRunning > 0 ? (
                      <>
                        <span className="size-1.5 animate-pulse rounded-full bg-amber-500" />
                        <span className="text-xs tabular-nums text-amber-700">{askRunning}</span>
                      </>
                    ) : (
                      <span className="size-2 rounded-full bg-emerald-500" />
                    )}
                  </span>
                )}
              </button>
            );
          })}
        </nav>
      </div>
      <div className="shrink-0 border-t border-stone-300/70 px-2.5 py-2">
        <div className="flex items-center justify-start gap-0.5 px-0.5 text-stone-600">
          <Tooltip content={t.shell.usage}><button type="button" aria-label={t.shell.usage} onClick={() => { onOpenUsage(); onCloseMobile?.(); }} className={DOCK_BTN}><ChartNoAxesColumn className="h-4 w-4" /></button></Tooltip>
          <Popover open={shortcutsOpen} onOpenChange={setShortcutsOpen}>
            <Tooltip content={t.shell.shortcuts.title} shortcut="?"><PopoverTrigger asChild><button type="button" aria-label={t.shell.shortcuts.title} className={DOCK_BTN}><Keyboard className="h-4 w-4" /></button></PopoverTrigger></Tooltip>
            <PopoverContent align="start" side="top" className="w-72 space-y-2">
              <div className="text-xs font-semibold text-stone-900">{t.shell.shortcuts.title}</div>
              <ul className="space-y-1.5">
                {SHORTCUT_ITEMS.map((item) => (
                  <li key={item.desc} className="flex items-center justify-between gap-2 text-xs">
                    <span className="text-stone-600">{t.shell.shortcuts[item.desc]}</span>
                    <span className="flex shrink-0 items-center gap-1">{item.keys.map((k) => <Kbd key={k}>{k}</Kbd>)}</span>
                  </li>
                ))}
              </ul>
            </PopoverContent>
          </Popover>
          <Tooltip content={t.shell.settingsTooltip} shortcut="⌘,">
            <button type="button" aria-label={t.shell.settings} onClick={() => { onOpenSettings(); onCloseMobile?.(); }} className={`relative ${DOCK_BTN}`}>
              <Settings className="h-4 w-4" />
              {(hasAlerts || rulesDirty) && <span className={`absolute top-1 right-1 h-1.5 w-1.5 rounded-full ${hasAlerts ? "bg-rose-500" : "bg-amber-400"}`} />}
            </button>
          </Tooltip>
        </div>
      </div>
    </div>
  );
}

export function Sidebar({ mobileOpen = false, onMobileOpenChange, ...bodyProps }: SidebarProps) {
  const t = useT();
  const [usageOpen, setUsageOpen] = useState(false);
  const openUsage = () => setUsageOpen(true);
  const sidebarResize = useResizableWidth({ storageKey: "zeno.layout.sidebarWidth", defaultWidth: 224, min: 180, max: 320 });
  return (
    <>
      <aside style={{ width: sidebarResize.width }} className="hidden h-full shrink-0 flex-col overflow-hidden bg-[#ebeae5] lg:flex"><SidebarBody {...bodyProps} onOpenUsage={openUsage} /></aside>
      <ResizeHandle {...sidebarResize.handleProps} label={t.shell.resizeSidebar} className="hidden lg:block" />
      {onMobileOpenChange && (
        <Dialog open={mobileOpen} onOpenChange={onMobileOpenChange}>
          <SheetContent side="left" aria-label={t.shell.navAria}>
            <DialogTitle className="sr-only">{t.shell.navTitle}</DialogTitle>
            <DialogDescription className="sr-only">{t.shell.navDescription}</DialogDescription>
            <SidebarBody {...bodyProps} onOpenUsage={openUsage} onCloseMobile={() => onMobileOpenChange(false)} />
          </SheetContent>
        </Dialog>
      )}
      <UsageDialog open={usageOpen} onOpenChange={setUsageOpen} />
    </>
  );
}

export function DomainScopeBar({
  domainScope, onScopeChange, scopeOptions, showScopes = true, desktopPlatform, health, onOpenSettings, reminders,
}: {
  domainScope: DomainScope; onScopeChange: (s: DomainScope) => void; scopeOptions: ScopeOption[];
  /** Hide the domain tabs on views they don't filter (the bar stays for reminders, alerts and window dragging). */
  showScopes?: boolean;
  desktopPlatform?: string | null; health?: ZenoHealth | null;
  onOpenSettings?: (section?: "domains" | "status") => void; reminders?: ReactNode;
}) {
  const domains = useDomains();
  const t = useT();
  const [alertsOpen, setAlertsOpen] = useState(false);
  const scopePillId = useId();
  const alerts = Array.isArray(health?.alerts) ? health.alerts : [];
  const hasErrorAlert = alerts.some((a) => a.level === "error");
  const noDrag = desktopPlatform ? "zeno-no-drag" : "";

  return (
    <div className={`flex h-11 shrink-0 items-center justify-between gap-3 border-b border-stone-200/90 bg-[#f8f7f4] px-4 select-none ${desktopPlatform ? "zeno-drag" : ""} ${desktopPlatform === "win32" ? "pr-[140px]" : ""}`}>
      <div className="min-w-0 overflow-x-auto py-1">
        {showScopes && <div className={`inline-flex items-center gap-0.5 rounded-[9px] bg-[#eae8e2] p-[3px] ${noDrag}`} role="radiogroup" aria-label={t.shell.scopeSwitch}>
          {scopeOptions.map((opt) => {
            const active = domainScope === opt.id, isDomain = opt.id !== "all";
            return (
              <button key={opt.id} type="button" role="radio" aria-checked={active} onClick={() => onScopeChange(opt.id)} style={isDomain ? domStyle(domains.colorOf(opt.id)) : undefined} className={`relative inline-flex shrink-0 items-center gap-1.5 rounded-[7px] px-3 py-1 text-sm font-medium transition-colors duration-150 ${active ? "text-stone-900" : "text-stone-600 hover:text-stone-900"}`}>
                {active && (
                  <motion.span
                    layoutId={`scope-${scopePillId}`}
                    transition={SPRING_SNAPPY}
                    aria-hidden="true"
                    className="pointer-events-none absolute inset-0 z-[1] rounded-[7px] bg-white shadow-[0_1px_2px_rgba(28,25,23,0.08),0_0_0_0.5px_rgba(28,25,23,0.06)]"
                  />
                )}
                {isDomain && <span className={`relative z-10 h-1.5 w-1.5 shrink-0 rounded-full ${DOM_CLS.dot}`} />}
                <span className="relative z-10">{isDomain ? domains.labelOf(opt.id) : opt.label}</span>
                <span className={`relative z-10 text-xs tabular-nums transition-colors duration-150 ${active ? (isDomain ? DOM_CLS.text : "text-stone-500") : "text-stone-400"}`}>{opt.count}</span>
              </button>
            );
          })}
        </div>}
      </div>

      <div className="flex shrink-0 items-center gap-3">
        {reminders && <div className={noDrag}>{reminders}</div>}
        {alerts.length > 0 && (
          <Popover open={alertsOpen} onOpenChange={setAlertsOpen}>
            <PopoverTrigger asChild>
              <button type="button" aria-label={t.shell.alerts} className={`inline-flex items-center gap-1.5 rounded-lg px-2.5 py-1 text-xs font-medium ring-1 ring-inset transition hover:brightness-95 ${hasErrorAlert ? "bg-rose-50 text-rose-700 ring-rose-200/80" : "bg-amber-50 text-amber-800 ring-amber-200/80"} ${noDrag}`}>
                {hasErrorAlert ? <CircleAlert className="h-3.5 w-3.5 shrink-0" /> : <TriangleAlert className="h-3.5 w-3.5 shrink-0" />}
                <span>{t.shell.alertCount(alerts.length)}</span>
              </button>
            </PopoverTrigger>
            <PopoverContent align="end" className="w-[360px] max-w-[calc(100vw-2rem)] space-y-2">
              <div className="text-xs font-semibold text-stone-900">{t.shell.alerts}</div>
              <ul className="max-h-72 space-y-1.5 overflow-y-auto">
                {alerts.map((a, i) => (
                  <li key={i} className="flex items-start gap-2 text-xs leading-5 text-stone-700">
                    {a.level === "error" ? <CircleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0 text-rose-600" /> : <TriangleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-600" />}
                    <span className="min-w-0 flex-1 break-words whitespace-pre-wrap">{a.message}</span>
                  </li>
                ))}
              </ul>
              {onOpenSettings && <div className="flex justify-end border-t border-stone-200/80 pt-2"><Button variant="ghost" size="sm" onClick={() => { setAlertsOpen(false); onOpenSettings("status"); }}>{t.shell.viewStatus}</Button></div>}
            </PopoverContent>
          </Popover>
        )}
        {desktopPlatform === "linux" && (
          <div className="zeno-no-drag flex items-center gap-1">
            {WIN_CONTROLS.map(([act, Icon, hoverCls]) => (
              <button key={act} type="button" aria-label={t.shell.window[act]} onClick={() => void window.zenoDesktop?.windowControl?.(act)} className={`flex h-6 w-6 items-center justify-center rounded-md text-stone-500 transition ${hoverCls}`}><Icon className="h-3.5 w-3.5" /></button>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

export function MobileTopBar({ activeView, hasAlerts, onOpenNav, onOpenAskZeno, desktopPlatform, desktopFullScreen }: {
  activeView: NavView; hasAlerts: boolean; onOpenNav: () => void; onOpenAskZeno?: () => void; desktopPlatform?: string | null; desktopFullScreen?: boolean;
}) {
  const t = useT();
  const noDrag = desktopPlatform ? "zeno-no-drag" : "";
  return (
    <header className={`flex h-12 shrink-0 items-center justify-between gap-2 border-b border-stone-300/75 bg-[#ebeae5] px-3 lg:hidden ${desktopPlatform ? "zeno-drag" : ""} ${desktopPlatform === "darwin" && !desktopFullScreen ? "pl-[78px]" : ""} ${desktopPlatform === "win32" ? "pr-[140px]" : ""}`}>
      <div className="flex min-w-0 items-center gap-2">
        <Button variant="ghost" size="icon-sm" onClick={onOpenNav} aria-label={t.shell.openNav} className={`relative ${noDrag}`}>
          <Menu className="h-4 w-4" />{hasAlerts && <span className="absolute top-1 right-1 h-1.5 w-1.5 rounded-full bg-rose-500" />}
        </Button>
        <span className="truncate text-sm font-semibold text-stone-900">{t.shell.views[activeView]}</span>
      </div>
      <div className={`flex shrink-0 items-center gap-1.5 ${noDrag}`}>
        {onOpenAskZeno && (
          <Button variant="secondary" size="sm" onClick={onOpenAskZeno} className="border-stone-300/85 bg-white text-stone-800 hover:border-amber-400/75 hover:bg-[#fdfaf2]">
            <ZenoGlyph className="h-3.5 w-3.5 text-amber-700" />{t.shell.askZeno}
          </Button>
        )}
      </div>
    </header>
  );
}
