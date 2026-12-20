import {
  CheckCircle2,
  Inbox,
  Search,
  Settings,
  Sparkles,
} from "lucide-react";
import { ZenoMark } from "../BrandIcons";
import type { DemoSnapshot } from "./demoScenario";

export function DemoSidebar({
  isEn,
  snap,
}: {
  isEn: boolean;
  snap: DemoSnapshot;
}) {
  return (
    <aside
      aria-hidden="true"
      className="hidden flex-col justify-between border-r border-line-subtle bg-app-sidebar p-3.5 lg:flex"
    >
      <div className="space-y-3.5">
        <div className="flex items-center justify-between px-1.5 pt-0.5">
          <div className="flex items-center gap-2">
            <ZenoMark size={22} />
            <span className="text-sm font-semibold tracking-tight text-ink">
              Zeno
            </span>
          </div>
          <kbd className="rounded border border-line bg-app-surface px-1.5 py-0.5 font-mono text-xs text-ink-subtle">
            ⌘K
          </kbd>
        </div>

        <div className="flex h-7 items-center gap-2 rounded-lg border border-line-subtle bg-app-surface px-2.5 text-xs text-ink-subtle">
          <Search className="h-3.5 w-3.5" />
          <span>{isEn ? "Search..." : "搜索待办与记忆..."}</span>
        </div>

        {/* Logo-Unified Warm Vermilion Active Pill */}
        <div className="space-y-0.5">
          <div className="flex h-8 items-center justify-between rounded-lg bg-brand-tint px-2.5 text-sub font-medium text-brand-ink">
            <span className="inline-flex items-center gap-2">
              <Inbox className="h-3.5 w-3.5" />
              {isEn ? "Today" : "今日聚焦"}
            </span>
            <span className="font-mono text-xs font-semibold tabular-nums">
              {snap.pendingCount}
            </span>
          </div>

          <div className="flex h-8 items-center justify-between rounded-lg px-2.5 text-sub text-ink-muted">
            <span className="inline-flex items-center gap-2">
              <Sparkles className="h-3.5 w-3.5" />
              {isEn ? "Ask Zeno" : "问 Zeno"}
            </span>
          </div>

          <div className="flex h-8 items-center justify-between rounded-lg px-2.5 text-sub text-ink-muted">
            <span className="inline-flex items-center gap-2">
              <CheckCircle2 className="h-3.5 w-3.5" />
              {isEn ? "Completed" : "已完成"}
            </span>
            <span className="font-mono text-xs tabular-nums text-ink-subtle">
              {snap.doneCount}
            </span>
          </div>
        </div>

        <div className="pt-1">
          <div className="px-2.5 pb-1.5 text-xs font-medium text-ink-subtle">
            {isEn ? "Domains" : "隔离工作域"}
          </div>
          <div className="space-y-0.5 text-sub text-ink-secondary">
            <div className="flex h-7 items-center justify-between rounded-lg px-2.5">
              <span className="inline-flex items-center gap-2">
                <span className="h-2 w-2 rounded-full bg-dom-work" />
                {isEn ? "Work" : "工作"}
              </span>
              <span className="font-mono text-xs tabular-nums text-ink-subtle">
                {snap.ciApproved ? 2 : 3}
              </span>
            </div>
            <div className="flex h-7 items-center justify-between rounded-lg px-2.5">
              <span className="inline-flex items-center gap-2">
                <span className="h-2 w-2 rounded-full bg-dom-side" />
                {isEn ? "Side" : "副业"}
              </span>
              <span className="font-mono text-xs tabular-nums text-ink-subtle">
                {snap.obsApproved ? 0 : 1}
              </span>
            </div>
            <div className="flex h-7 items-center justify-between rounded-lg px-2.5">
              <span className="inline-flex items-center gap-2">
                <span className="h-2 w-2 rounded-full bg-dom-personal" />
                {isEn ? "Personal" : "个人"}
              </span>
              <span className="font-mono text-xs tabular-nums text-ink-subtle">
                1
              </span>
            </div>
          </div>
        </div>
      </div>

      {/* Warm Vermilion Progress Bar */}
      <div className="space-y-2.5 border-t border-line-subtle pt-3">
        <div className="px-2">
          <div className="flex items-center justify-between text-xs text-ink-muted">
            <span>{isEn ? "Daily Progress" : "今日进度"}</span>
            <span className="font-mono font-semibold tabular-nums text-brand-ink">
              {snap.progressPct}%
            </span>
          </div>
          <div className="mt-1.5 h-1.5 overflow-hidden rounded-full bg-pill">
            <div
              className="h-full rounded-full bg-brand transition-all duration-300"
              style={{ width: `${snap.progressPct}%` }}
            />
          </div>
        </div>
        <div className="flex items-center gap-2 px-2 font-mono text-xs text-ink-subtle">
          <Settings className="h-3.5 w-3.5" />
          <span>~/ZenoData</span>
        </div>
      </div>
    </aside>
  );
}
