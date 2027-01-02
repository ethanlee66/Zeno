import { useId, useState, type ReactNode } from "react";
import { motion } from "motion/react";
import {
  CircleAlert, Menu, Minus, Search, Square, TriangleAlert, X,
} from "lucide-react";
import type { DomainInfo, DomainScope, ZenoHealth } from "../types";
import { DOM_CLS, domStyle, useDomains } from "../domains";
import { useT } from "../i18n";
import type { LogoSign } from "../logo/logoLine";
import { resolveDomainIcon, useDomainIconPrefs } from "../utils/domainIcons";
import { SPRING_SNAPPY } from "../utils/motion";
import type { SettingsSection } from "./SettingsModal";
import { ZenoGlyph } from "./ZenoLogo";
import { Button, Popover, PopoverContent, PopoverTrigger, Tooltip } from "./ui";

export type NavView = "today" | "ask" | "schedules";
export interface ScopeOption { id: DomainScope; label: string; count: number; }

/** What the logo at the top of the sidebar shows for a moment when it begins. */
export function brandSign(needsApproval: boolean, hasAlerts: boolean): LogoSign | null {
  if (needsApproval) return "waiting";
  return hasAlerts ? "failed" : null;
}

export function SpaceIconBadge({ domain, index }: { domain: DomainInfo; index: number }) {
  const { icons, tone } = useDomainIconPrefs();
  const { Icon } = resolveDomainIcon(domain, index, icons);

  return (
    <span
      aria-hidden="true"
      style={tone === "tinted" ? domStyle(domain.color) : undefined}
      className={`flex size-[22px] shrink-0 items-center justify-center rounded-[6px] transition-colors ${
        tone === "mono" ? "zeno-space-badge-mono" : "zeno-space-badge"
      }`}
    >
      <Icon className="h-[13.5px] w-[13.5px] stroke-[1.9]" />
    </span>
  );
}

export function FocusProgressCard({
  doneCount, openCount, monthDay, onClick,
}: {
  doneCount: number; openCount: number; monthDay: string; onClick: () => void;
}) {
  const t = useT().shell.sidebar;
  const total = doneCount + openCount;
  const pct = total > 0 ? Math.round((doneCount / total) * 100) : 0;
  const radius = 8;
  const circumference = 2 * Math.PI * radius;
  // Show a crisp tiny starter arc at 0% only when tasks exist? Keep true 0% when 0 done, or min 4% when >0 done.
  const visualPct = pct > 0 ? Math.max(pct, 6) : 0;
  const dashOffset = circumference * (1 - visualPct / 100);

  return (
    <Tooltip content={t.focusProgressTip(doneCount, openCount)} side="top">
      <button
        type="button"
        onClick={onClick}
        className="group flex w-full items-center gap-2.5 rounded-2xl bg-white px-3 py-2.5 text-left shadow-float-card transition duration-150 hover:-translate-y-px hover:shadow-md active:translate-y-0"
      >
        <svg viewBox="0 0 22 22" className="size-[22px] shrink-0 -rotate-90" aria-hidden="true">
          <circle cx="11" cy="11" r={radius} fill="none" stroke="var(--border-default)" strokeWidth="2.8" />
          {visualPct > 0 && (
            <circle
              cx="11" cy="11" r={radius} fill="none"
              stroke="var(--brand)" strokeWidth="2.8" strokeLinecap="round"
              strokeDasharray={circumference}
              strokeDashoffset={dashOffset}
              className="transition-[stroke-dashoffset] duration-300 ease-out"
            />
          )}
        </svg>
        <span className="min-w-0 flex-1 truncate text-sub font-medium text-stone-900">
          {t.focusProgress(monthDay)}
        </span>
        <span className="shrink-0 text-sub font-semibold tabular-nums text-stone-700">{pct}%</span>
      </button>
    </Tooltip>
  );
}

const WIN_CONTROLS: Array<["minimize" | "maximize" | "close", typeof Minus, string]> = [
  ["minimize", Minus, "hover:bg-pill hover:text-stone-900"],
  ["maximize", Square, "hover:bg-pill hover:text-stone-900"],
  ["close", X, "hover:bg-rose-50 hover:text-rose-700"],
];

export function DomainScopeBar({
  domainScope, onScopeChange, scopeOptions, showScopes = true, hideScopesOnDesktop = false, desktopPlatform,
  health, onOpenSettings, onDismissAlert, className = "",
}: {
  domainScope: DomainScope; onScopeChange: (s: DomainScope) => void; scopeOptions: ScopeOption[];
  showScopes?: boolean; hideScopesOnDesktop?: boolean; desktopPlatform?: string | null; desktopFullScreen?: boolean;
  health?: ZenoHealth | null; onOpenSettings?: (section?: SettingsSection) => void; onDismissAlert?: (key: string) => void | Promise<void>; className?: string;
}) {
  const domains = useDomains();
  const t = useT();
  const [alertsOpen, setAlertsOpen] = useState(false);
  const [dismissingKey, setDismissingKey] = useState<string | null>(null);
  const scopePillId = useId();
  const alerts = Array.isArray(health?.alerts) ? health.alerts : [];
  const hasErrorAlert = alerts.some((a) => a.level === "error");
  const noDrag = desktopPlatform ? "zeno-no-drag" : "";

  async function handleDismiss(key: string) {
    if (!onDismissAlert || dismissingKey) return;
    setDismissingKey(key);
    try { await onDismissAlert(key); } finally { setDismissingKey(null); }
  }

  return (
    <div className={`flex h-11 shrink-0 items-center justify-between gap-3 border-b border-border-subtle bg-white px-4 select-none ${desktopPlatform ? "zeno-drag" : ""} ${desktopPlatform === "win32" ? "pr-[140px]" : ""} ${className}`}>
      <div className="flex min-w-0 items-center gap-2.5 overflow-x-auto py-1">
        {showScopes && (
          <div className={`inline-flex items-center gap-0.5 rounded-xl bg-pill p-[3px] ${noDrag} ${hideScopesOnDesktop ? "lg:hidden" : ""}`} role="radiogroup" aria-label={t.shell.scopeSwitch}>
            {scopeOptions.map((opt) => {
              const active = domainScope === opt.id, isDomain = opt.id !== "all";
              return (
                <button
                  key={opt.id}
                  type="button"
                  role="radio"
                  aria-checked={active}
                  onClick={() => onScopeChange(opt.id)}
                  style={isDomain ? domStyle(domains.colorOf(opt.id)) : undefined}
                  className={`relative inline-flex shrink-0 items-center gap-1.5 rounded-[9px] px-2.5 py-1 text-sub font-medium transition-colors duration-150 ${active ? "text-stone-900" : "text-stone-500 hover:text-stone-900"}`}
                >
                  {active && (
                    <motion.span
                      layoutId={`scope-${scopePillId}`}
                      transition={SPRING_SNAPPY}
                      aria-hidden="true"
                      className="pointer-events-none absolute inset-0 z-[1] rounded-[9px] bg-white shadow-pill-active"
                    />
                  )}
                  {isDomain && <span className={`relative z-10 h-1.5 w-1.5 shrink-0 rounded-full ${DOM_CLS.dot}`} />}
                  <span className="relative z-10">{isDomain ? domains.labelOf(opt.id) : opt.label}</span>
                  <span className={`relative z-10 text-xs tabular-nums transition-colors duration-150 ${active ? (isDomain ? DOM_CLS.text : "text-stone-600") : "text-stone-400"}`}>
                    {opt.count}
                  </span>
                </button>
              );
            })}
          </div>
        )}
      </div>

      <div className="flex shrink-0 items-center gap-2">
        {alerts.length > 0 && (
          <Popover open={alertsOpen} onOpenChange={setAlertsOpen}>
            <PopoverTrigger asChild>
              <button
                type="button"
                aria-label={t.shell.alerts}
                className={`inline-flex items-center gap-1.5 rounded-lg border px-2.5 py-1 text-xs font-medium transition hover:brightness-95 ${hasErrorAlert ? "border-rose-200/80 bg-rose-50 text-rose-700" : "border-amber-200/80 bg-amber-50 text-amber-800"} ${noDrag}`}
              >
                {hasErrorAlert ? <CircleAlert className="h-3.5 w-3.5 shrink-0" /> : <TriangleAlert className="h-3.5 w-3.5 shrink-0" />}
                <span>{t.shell.alertCount(alerts.length)}</span>
              </button>
            </PopoverTrigger>
            <PopoverContent align="end" className="w-[360px] max-w-[calc(100vw-2rem)] space-y-2">
              <div className="text-xs font-semibold text-stone-900">{t.shell.alerts}</div>
              <ul className="max-h-72 space-y-1.5 overflow-y-auto">
                {alerts.map((a) => (
                  <li key={a.key} className="flex items-start gap-2 text-xs leading-5 text-stone-700">
                    {a.level === "error" ? <CircleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0 text-rose-600" /> : <TriangleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-600" />}
                    <span className="min-w-0 flex-1 break-words whitespace-pre-wrap">{a.message}</span>
                    {onDismissAlert && (
                      <Tooltip content={t.shell.health.dismissTip}>
                        <Button
                          variant="ghost" size="icon-sm"
                          aria-label={t.shell.health.dismiss}
                          disabled={dismissingKey !== null}
                          onClick={() => void handleDismiss(a.key)}
                          className="h-5 w-5 shrink-0 text-stone-400 hover:text-stone-700"
                        >
                          <X className="h-3 w-3" />
                        </Button>
                      </Tooltip>
                    )}
                  </li>
                ))}
              </ul>
              {onOpenSettings && <div className="flex justify-end border-t border-border-subtle pt-2"><Button variant="ghost" size="sm" onClick={() => { setAlertsOpen(false); onOpenSettings("status"); }}>{t.shell.viewStatus}</Button></div>}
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

export function MobileTopBar({
  activeView, hasAlerts, hasUpdate = false, onOpenNav, onSearch, onOpenAskZeno, desktopPlatform, desktopFullScreen, reminders,
}: {
  activeView: NavView; hasAlerts: boolean; hasUpdate?: boolean; onOpenNav: () => void; onSearch?: () => void; onOpenAskZeno?: () => void;
  desktopPlatform?: string | null; desktopFullScreen?: boolean; reminders?: ReactNode;
}) {
  const t = useT();
  const noDrag = desktopPlatform ? "zeno-no-drag" : "";
  return (
    <header className={`flex h-12 shrink-0 items-center justify-between gap-2 border-b border-border-subtle bg-white px-3 lg:hidden ${desktopPlatform ? "zeno-drag" : ""} ${desktopPlatform === "darwin" && !desktopFullScreen ? "pl-[78px]" : ""} ${desktopPlatform === "win32" ? "pr-[140px]" : ""}`}>
      <div className="flex min-w-0 items-center gap-2">
        <Button variant="ghost" size="icon-sm" onClick={onOpenNav} aria-label={t.shell.openNav} className={`relative ${noDrag}`}>
          <Menu className="h-4 w-4" />{(hasAlerts || hasUpdate) && <span className="absolute top-1 right-1 h-1.5 w-1.5 rounded-full bg-brand" />}
        </Button>
        <span className="truncate text-sm font-semibold text-stone-900">{t.shell.views[activeView]}</span>
      </div>
      <div className={`flex shrink-0 items-center gap-1.5 ${noDrag}`}>
        {reminders}
        {onSearch && (
          <Button variant="ghost" size="icon-sm" onClick={onSearch} aria-label={t.shell.sidebar.search}>
            <Search className="h-4 w-4" />
          </Button>
        )}
        {onOpenAskZeno && (
          <Button variant="secondary" size="sm" onClick={onOpenAskZeno} className="hover:border-brand-border hover:bg-brand-tint/60">
            <ZenoGlyph className="h-3.5 w-3.5 text-brand" />{t.shell.askZeno}
          </Button>
        )}
      </div>
    </header>
  );
}
