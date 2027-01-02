import type { ReactNode } from "react";
import {
  AlarmClock, CalendarClock, CheckCircle2, Home, Layers, PanelLeftOpen, Search, Settings, WandSparkles,
} from "lucide-react";
import { isSingleSpace, useDomains } from "../domains";
import { useT } from "../i18n";
import type { DomainId, DomainScope, ZenoHealth, ZenoUpdateState } from "../types";
import type { Segment } from "../utils/cockpit";
import { isMacPlatform, shortcutHint } from "../utils/shortcuts";
import { getSidebarUpdateMeta } from "../utils/updatePrompt";
import type { SettingsSection } from "./SettingsModal";
import { brandSign, SpaceIconBadge, type NavView } from "./SidebarParts";
import { ZenoLogo } from "./ZenoLogo";
import { Tooltip, UnseenDot } from "./ui";

export interface SidebarRailProps {
  /** False while the full sidebar covers it. */
  shown: boolean;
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
  askRunning?: number;
  askNeedsApproval?: boolean;
  askUnread?: number;
  /** An agent finished a to-do and its reply is neither opened nor on the list in view. */
  todoUnread?: boolean;
  /** When an agent last finished something, in ms. */
  finishedAt?: number;
  syncing?: boolean;
  health?: ZenoHealth | null;
  updateState?: ZenoUpdateState | null;
  rulesDirty: boolean;
  reminders?: ReactNode;
  onSearch?: () => void;
  onOpenSettings: (section?: SettingsSection) => void;
  onExpand: () => void;
  desktopPlatform?: string | null;
  desktopFullScreen?: boolean;
}

const RAIL_BTN = "relative flex size-9 shrink-0 items-center justify-center rounded-xl transition-colors duration-150 active:scale-[0.96]";

export function SidebarRail({
  shown, activeView, onViewChange, activeSegment, onSegmentChange, domainScope, onDomainScopeChange,
  domainCounts, openCount, snoozedCount, doneCount,
  askRunning = 0, askNeedsApproval = false, askUnread = 0, todoUnread = false, finishedAt,
  syncing, health, updateState, rulesDirty, reminders, onSearch, onOpenSettings, onExpand,
  desktopPlatform, desktopFullScreen,
}: SidebarRailProps) {
  const domains = useDomains();
  const t = useT();
  const ts = t.shell.sidebar;
  const isMac = isMacPlatform(desktopPlatform);
  const hasAlerts = Array.isArray(health?.alerts) && health.alerts.length > 0;
  const updateMeta = getSidebarUpdateMeta(updateState, t.shell.update);
  // Room for one dot only: health alerts, then unsaved settings, then the update.
  let settingsDot: string | null = null;
  if (hasAlerts) settingsDot = "bg-brand";
  else if (rulesDirty) settingsDot = "bg-amber-400";
  else if (updateMeta) settingsDot = updateMeta.pulsing ? "bg-brand animate-pulse" : "bg-brand";
  const showMacStrip = desktopPlatform === "darwin" && !desktopFullScreen;
  const noDragCls = desktopPlatform ? "zeno-no-drag" : "";

  const selectSegment = (seg: Segment) => {
    onViewChange("today");
    onDomainScopeChange("all");
    onSegmentChange(seg);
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
  };

  const segItems: Array<{ key: Segment; label: string; Icon: typeof Layers; count: number }> = [
    { key: "queue", label: ts.nav.queue, Icon: Layers, count: openCount },
    { key: "snoozed", label: ts.nav.snoozed, Icon: AlarmClock, count: snoozedCount },
    { key: "done", label: ts.nav.done, Icon: CheckCircle2, count: doneCount },
  ];

  return (
    <div className="flex h-full w-full flex-col items-center bg-sidebar text-stone-900 select-none">
      {showMacStrip && <div className="zeno-drag h-8 w-full shrink-0" />}

      {/* Brand + Expand + Search */}
      <div className={`flex shrink-0 flex-col items-center gap-1.5 pb-2 ${showMacStrip ? "pt-0.5" : "pt-3"} ${noDragCls}`}>
        <Tooltip content={ts.expand} side="right">
          <button
            type="button"
            onClick={onExpand}
            aria-label={ts.expand}
            className="flex size-9 items-center justify-center rounded-xl transition hover:bg-pill active:scale-[0.95]"
          >
            <ZenoLogo size={32} busy={Boolean(syncing)} sign={brandSign(askNeedsApproval, hasAlerts)} brief signFirst finishedAt={finishedAt} sleepy expressive paused={!shown} />
          </button>
        </Tooltip>
        <Tooltip content={ts.expand} side="right">
          <button
            type="button"
            onClick={onExpand}
            aria-label={ts.expand}
            className={`${RAIL_BTN} text-stone-500 hover:bg-pill hover:text-stone-900`}
          >
            <PanelLeftOpen className="h-4 w-4" aria-hidden="true" />
          </button>
        </Tooltip>
        {onSearch && (
          <Tooltip content={ts.search} shortcut={shortcutHint("search", isMac)} side="right">
            <button
              type="button"
              onClick={onSearch}
              aria-label={ts.search}
              className={`${RAIL_BTN} text-stone-500 hover:bg-pill hover:text-stone-900`}
            >
              <Search className="h-4 w-4" aria-hidden="true" />
            </button>
          </Tooltip>
        )}
      </div>

      <div className="my-1 h-px w-6 shrink-0 bg-border-subtle" />

      {/* Views + Segments + Spaces */}
      <div className={`flex min-h-0 flex-1 flex-col items-center gap-1 overflow-y-auto px-1.5 py-1.5 ${noDragCls}`}>
        <Tooltip content={t.shell.views.today} side="right">
          <button
            type="button"
            aria-label={t.shell.views.today}
            aria-current={activeView === "today" ? "page" : undefined}
            onClick={() => {
              // Coming back from Ask Zeno keeps the workspace and tab; only a click while already here resets them.
              if (activeView === "today") { onDomainScopeChange("all"); onSegmentChange("queue"); }
              onViewChange("today");
            }}
            className={`${RAIL_BTN} ${activeView === "today" ? "bg-pill text-stone-900" : "text-stone-500 hover:bg-pill/70 hover:text-stone-900"}`}
          >
            <Home className="h-4 w-4" aria-hidden="true" />
            {todoUnread && <UnseenDot className="absolute top-1.5 right-1.5" />}
          </button>
        </Tooltip>
        <Tooltip content={t.shell.views.ask} shortcut={isMac ? "⌘J" : "Ctrl+J"} side="right">
          <button
            type="button"
            aria-label={t.shell.views.ask}
            aria-current={activeView === "ask" ? "page" : undefined}
            onClick={() => onViewChange("ask")}
            className={`${RAIL_BTN} ${activeView === "ask" ? "bg-pill text-stone-900" : "text-stone-500 hover:bg-pill/70 hover:text-stone-900"}`}
          >
            <WandSparkles className="h-4 w-4" aria-hidden="true" />
            {(askNeedsApproval || askRunning > 0 || askUnread > 0) && (
              <span
                aria-hidden="true"
                className={`absolute top-1.5 right-1.5 size-1.5 rounded-full ${
                  askNeedsApproval ? "bg-brand" : askRunning > 0 ? "animate-pulse bg-brand" : "bg-emerald-500"
                }`}
              />
            )}
          </button>
        </Tooltip>

        <div className="my-1 h-px w-6 shrink-0 bg-border-subtle" />

        {segItems.map(({ key, label, Icon, count }) => {
          const active = activeView === "today" && activeSegment === key && domainScope === "all";
          return (
            <Tooltip key={key} content={count > 0 ? `${label} · ${count}` : label} side="right">
              <button
                type="button"
                aria-label={label}
                aria-current={active ? "page" : undefined}
                onClick={() => selectSegment(key)}
                className={`${RAIL_BTN} ${active ? "bg-brand-tint text-brand" : "text-stone-500 hover:bg-pill/70 hover:text-stone-900"}`}
              >
                <Icon className="h-4 w-4" aria-hidden="true" />
              </button>
            </Tooltip>
          );
        })}
        <Tooltip content={t.shell.views.schedules} side="right">
          <button
            type="button"
            aria-label={t.shell.views.schedules}
            aria-current={activeView === "schedules" ? "page" : undefined}
            onClick={() => onViewChange("schedules")}
            className={`${RAIL_BTN} ${activeView === "schedules" ? "bg-brand-tint text-brand" : "text-stone-500 hover:bg-pill/70 hover:text-stone-900"}`}
          >
            <CalendarClock className="h-4 w-4" aria-hidden="true" />
          </button>
        </Tooltip>

        {!isSingleSpace(domains.list) && <div className="my-1 h-px w-6 shrink-0 bg-border-subtle" />}

        {!isSingleSpace(domains.list) && domains.list.map((d, idx) => {
          const active = activeView === "today" && domainScope === d.id;
          const cnt = domainCounts[d.id] ?? 0;
          return (
            <Tooltip key={d.id} content={cnt > 0 ? `${d.label} · ${cnt}` : d.label} side="right">
              <button
                type="button"
                aria-label={d.label}
                aria-pressed={active}
                onClick={() => selectSpace(d.id)}
                className={`${RAIL_BTN} ${active ? "bg-pill ring-1 ring-border-default" : "hover:bg-pill/70"}`}
              >
                <SpaceIconBadge domain={d} index={idx} />
              </button>
            </Tooltip>
          );
        })}
      </div>

      {/* Bottom utilities */}
      <div className={`flex shrink-0 flex-col items-center gap-1 border-t border-border-subtle px-1.5 py-2.5 ${noDragCls}`}>
        {reminders && <div className="flex size-9 items-center justify-center">{reminders}</div>}
        <Tooltip
          content={updateMeta ? `${t.shell.settings} · ${updateMeta.tooltip}` : t.shell.settings}
          shortcut={isMac ? "⌘," : "Ctrl+,"}
          side="right"
        >
          <button
            type="button"
            onClick={() => onOpenSettings()}
            aria-label={updateMeta ? `${t.shell.settings} · ${updateMeta.tooltip}` : t.shell.settings}
            className={`${RAIL_BTN} text-stone-500 hover:bg-pill hover:text-stone-900`}
          >
            <Settings className="h-4 w-4" aria-hidden="true" />
            {settingsDot && (
              <span aria-hidden="true" className={`absolute top-1.5 right-1.5 size-2 rounded-full ring-2 ring-sidebar ${settingsDot}`} />
            )}
          </button>
        </Tooltip>
      </div>
    </div>
  );
}
