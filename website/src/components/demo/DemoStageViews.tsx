import {
  ArrowUp,
  Check,
  ChevronRight,
  Copy,
  FileCode2,
  GitBranch,
  Loader2,
  ShieldCheck,
  Terminal,
} from "lucide-react";
import { ChannelIcon } from "../BrandIcons";
import { cn } from "../../utils/cn";
import type {
  DemoSnapshot,
  DemoTodoRow,
  DemoTraceStep,
} from "./demoScenario";

function TraceIcon({ step }: { step: DemoTraceStep }) {
  if (step.status === "running") {
    return (
      <Loader2
        className="h-3.5 w-3.5 shrink-0 animate-spin text-brand"
        aria-hidden="true"
      />
    );
  }
  if (step.kind === "branch") {
    return <GitBranch className="h-3.5 w-3.5 shrink-0 text-diff-add-ink" aria-hidden="true" />;
  }
  if (step.kind === "test") {
    return <Terminal className="h-3.5 w-3.5 shrink-0 text-diff-add-ink" aria-hidden="true" />;
  }
  if (step.kind === "guard") {
    return <ShieldCheck className="h-3.5 w-3.5 shrink-0 text-diff-add-ink" aria-hidden="true" />;
  }
  if (step.kind === "edit") {
    return <FileCode2 className="h-3.5 w-3.5 shrink-0 text-brand" aria-hidden="true" />;
  }
  return <Check className="h-3.5 w-3.5 shrink-0 text-diff-add-ink" aria-hidden="true" />;
}

interface DemoStageViewsProps {
  isEn: boolean;
  snap: DemoSnapshot;
  visibleRows: DemoTodoRow[];
  onJump: (targetMs: number) => void;
}

export function DemoStageViews({
  isEn,
  snap,
  visibleRows,
  onJump,
}: DemoStageViewsProps) {
  return (
    <div className="grid min-h-[530px] flex-1 grid-cols-1 md:grid-cols-[272px_minmax(0,1fr)]">
      {/* ==================== WARM PORCELAIN QUEUE COLUMN ==================== */}
      <div
        className={cn(
          "flex-col border-b border-line-subtle bg-app-surface md:flex md:border-r md:border-b-0",
          snap.mobileFocus === "queue" ? "flex" : "hidden"
        )}
      >
        <div className="flex h-12 items-center justify-between border-b border-line-subtle px-4">
          <span className="text-sub font-semibold text-ink">
            {isEn ? "Today" : "今日聚焦"}
          </span>

          <div className="flex items-center gap-1">
            <button
              type="button"
              data-demo-target="chip-all"
              onClick={() => onJump(14800)}
              className={cn(
                "h-6 rounded-md px-2 text-xs transition-colors",
                snap.filter === "all"
                  ? "bg-brand-tint font-medium text-brand-ink"
                  : "text-ink-muted hover:text-ink"
              )}
            >
              {isEn ? "All" : "全部"}
            </button>
            <button
              type="button"
              data-demo-target="chip-work"
              onClick={() => onJump(1750)}
              className={cn(
                "inline-flex h-6 items-center gap-1.5 rounded-md px-2 text-xs transition-colors",
                snap.filter === "work"
                  ? "bg-brand-tint font-medium text-brand-ink"
                  : "text-ink-muted hover:text-ink"
              )}
            >
              <span className="h-1.5 w-1.5 rounded-full bg-dom-work" />
              {isEn ? "Work" : "工作"}
            </button>
          </div>
        </div>

        <div className="divide-y divide-line-subtle">
          {visibleRows.map((row) => {
            const isSelected = snap.activeTodo === row.id;
            const isCompleted =
              (row.id === "ci" && snap.ciApproved) ||
              (row.id === "obsidian" && snap.obsApproved);
            const isHovered =
              Boolean(row.targetId) && snap.hoveredTarget === row.targetId;
            const dotCls =
              row.domain === "work"
                ? "bg-dom-work"
                : row.domain === "side"
                  ? "bg-dom-side"
                  : "bg-dom-personal";

            return (
              <button
                key={row.id}
                type="button"
                data-demo-target={row.targetId}
                onClick={() => {
                  if (row.id === "ci") onJump(6000);
                  else if (row.id === "obsidian") onJump(16800);
                }}
                className={cn(
                  "flex w-full flex-col px-4 py-3.5 text-left transition-colors",
                  isSelected
                    ? "bg-app-selected shadow-[inset_2.5px_0_0_var(--brand)]"
                    : isHovered
                      ? "bg-app-subtle"
                      : "hover:bg-app-subtle/60",
                  isCompleted && "opacity-50"
                )}
              >
                <div className="flex items-center justify-between gap-2 text-xs text-ink-muted">
                  <span className="inline-flex items-center gap-1.5">
                    <ChannelIcon kind={row.source} size={12} />
                    <span className="max-w-[140px] truncate">{row.channel}</span>
                  </span>
                  <span className="font-mono tabular-nums text-ink-subtle">
                    {isCompleted ? "✓" : row.due}
                  </span>
                </div>

                <span
                  className={cn(
                    "mt-1 line-clamp-1 text-sub text-ink",
                    isSelected ? "font-semibold" : "font-medium",
                    isCompleted && "line-through"
                  )}
                >
                  {row.title}
                </span>

                <div className="mt-1.5 flex items-center justify-between text-xs text-ink-subtle">
                  <span className="inline-flex items-center gap-1.5">
                    <span className={cn("h-1.5 w-1.5 rounded-full", dotCls)} />
                    <span>{row.domainLabel}</span>
                  </span>
                  {row.draftReady && !isCompleted && (
                    <span className="font-medium text-brand-ink">
                      {isEn ? "Draft ready" : "草稿待发"}
                    </span>
                  )}
                </div>
              </button>
            );
          })}
        </div>
      </div>

      {/* ==================== WARM WORKBENCH + ESPRESSO TERMINAL + PEACH DRAFT CARD ==================== */}
      {snap.activeTodo === "ci" ? (
        <div
          className={cn(
            "flex-1 flex-col justify-between bg-app-surface px-5 py-4 sm:px-7 sm:py-5 md:flex",
            snap.mobileFocus === "workbench" ? "flex" : "hidden"
          )}
        >
          <div>
            <div className="flex flex-wrap items-center justify-between gap-2 border-b border-line-subtle pb-3 text-xs text-ink-muted">
              <div className="flex items-center gap-2">
                <span className="inline-flex items-center gap-1.5 font-medium text-ink">
                  <span className="h-2 w-2 rounded-full bg-dom-work" />
                  {isEn ? "Work" : "工作域"}
                </span>
                <span>/</span>
                <span className="font-mono">todos/work.md</span>
                <span>·</span>
                <span className="rounded bg-brand-tint px-1.5 py-0.5 font-mono font-medium text-brand-ink">
                  P1
                </span>
              </div>

              <span className="inline-flex items-center gap-1.5 rounded-md border border-line bg-app-subtle px-2 py-0.5 font-mono text-xs text-ink-secondary">
                <GitBranch className="h-3 w-3 text-brand" />
                fix/auth-clock-skew
              </span>
            </div>

            <h3 className="mt-3.5 text-xl font-semibold tracking-tight text-ink">
              {isEn
                ? "Fix flaky auth_session_refresh login test in CI"
                : "修复 CI 里时好时坏的登录测试"}
            </h3>

            <div className="mt-2.5 rounded-xl border border-line-subtle bg-app-subtle px-4 py-2.5">
              <div className="flex items-center gap-2 text-xs text-ink-muted">
                <ChannelIcon kind="feishu" size={13} />
                <span className="font-medium text-ink">
                  {isEn ? "Zhou Yuan" : "周远"}
                </span>
                <span>{isEn ? "· #platform" : "· 澄光平台组"}</span>
                <span className="ml-auto font-mono tabular-nums text-ink-subtle">
                  11:05
                </span>
              </div>
              <p className="mt-1 text-sub leading-relaxed text-ink-secondary">
                {isEn
                  ? "@alex auth_session_refresh timed out twice on staging CI today—could you check if it's clock skew?"
                  : "@alex 预发流水线里的 auth_session_refresh 单测今天又偶发超时了两次，麻烦空了看一眼是不是时钟偏移。"}
              </p>
            </div>

            {/* Warm Espresso Dark Terminal / Execution Trace Block */}
            <div className="mt-3 overflow-hidden rounded-xl bg-code p-3 text-code-ink">
              <div className="flex items-center justify-between border-b border-code-muted/20 pb-2 text-xs text-code-muted">
                <span className="inline-flex items-center gap-1.5 font-mono">
                  <ChannelIcon kind="claude" size={12} />
                  <span>claude · worktree/fix-auth-clock-skew</span>
                </span>
                <span className="font-mono tabular-nums">34s</span>
              </div>

              <div className="mt-2 space-y-1">
                {snap.ciTrace.map((step) => (
                  <div key={step.id}>
                    <div
                      data-demo-target={step.targetId}
                      className={cn(
                        "flex items-center justify-between gap-2 rounded-md px-2 py-1 font-mono text-xs transition-colors",
                        step.targetId && snap.hoveredTarget === step.targetId
                          ? "bg-code-muted/20 text-code-ink"
                          : "text-code-muted"
                      )}
                    >
                      <span className="inline-flex min-w-0 items-center gap-2 truncate">
                        <TraceIcon step={step} />
                        <span className="truncate text-code-ink/90">{step.label}</span>
                      </span>
                      {step.duration && step.status === "done" ? (
                        <span className="shrink-0 tabular-nums text-diff-add-ink">
                          {step.duration}
                        </span>
                      ) : (
                        <ChevronRight className="h-3 w-3 shrink-0 opacity-60" />
                      )}
                    </div>

                    {step.id === "patch" && snap.diffExpanded && (
                      <div className="animate-step-enter my-1 ml-5 overflow-hidden rounded-md border border-code-muted/20 font-mono text-xs">
                        <div className="bg-diff-del-bg px-2.5 py-0.5 text-diff-del-ink">
                          - thread::sleep(Duration::from_millis(80));
                        </div>
                        <div className="bg-diff-add-bg px-2.5 py-0.5 text-diff-add-ink">
                          + MockClock::advance(Duration::from_millis(80));
                        </div>
                      </div>
                    )}
                  </div>
                ))}
              </div>
            </div>

            {/* Warm Peach-Tinted Reply Draft Card + Vermilion Primary Approval Button */}
            <div className="mt-3 rounded-xl border border-app-draft-border bg-app-draft p-3.5">
              <div className="flex items-center justify-between text-xs">
                <span className="inline-flex items-center gap-1.5 font-semibold text-ink">
                  <ChannelIcon kind="feishu" size={12} />
                  {isEn ? "Reply Draft · #platform" : "回复草稿 · 澄光平台组"}
                </span>

                <span
                  className={cn(
                    "rounded-full px-2 py-0.5 font-medium",
                    snap.ciApproved
                      ? "bg-ok-bg text-ok"
                      : "bg-brand-tint text-brand-ink"
                  )}
                >
                  {snap.ciApproved
                    ? isEn
                      ? "Copied & Done ✓"
                      : "已复制并结项 ✓"
                    : isEn
                      ? "Awaiting sign-off"
                      : "待你拍板"}
                </span>
              </div>

              <p
                data-demo-target="draft-body"
                className="mt-1.5 text-sub leading-relaxed text-ink"
              >
                {isEn
                  ? "@ZhouYuan Fixed auth_session_refresh timeout on fix/auth-clock-skew using MockClock::advance(80ms). All 4 local tests green—opening PR"
                  : "@周远 已在隔离分支 fix/auth-clock-skew 改为 MockClock::advance(80ms) 消除抖动，本地 4 项单测全绿，确认后我就推 PR"}
                <span className="font-semibold text-brand">
                  {snap.ciDraftAppend}
                </span>
                {!snap.ciDraftAppend && (isEn ? "." : "。")}
              </p>

              <div className="mt-2.5 flex items-center justify-end gap-2 border-t border-app-draft-border pt-2.5 text-xs">
                <span className="inline-flex h-7 items-center gap-1 rounded-lg border border-line bg-app-surface px-2.5 text-ink-secondary">
                  <Copy className="h-3 w-3" />
                  {isEn ? "Copy" : "仅复制"}
                </span>
                <button
                  type="button"
                  data-demo-target="btn-approve-ci"
                  onClick={() => onJump(11600)}
                  className={cn(
                    "inline-flex h-7 items-center gap-1.5 rounded-lg px-3 font-medium transition-colors",
                    snap.ciApproved
                      ? "bg-ok text-on-brand"
                      : "zeno-logo-btn"
                  )}
                >
                  <Check className="h-3.5 w-3.5" />
                  <span>{isEn ? "Copy & Complete" : "复制并完成"}</span>
                  <kbd className="ml-0.5 font-mono text-xs opacity-85">⌘⇧C</kbd>
                </button>
              </div>
            </div>
          </div>

          <div className="mt-3 flex h-9 items-center justify-between rounded-xl border border-line-subtle bg-app-subtle px-3.5 text-xs text-ink-subtle">
            <span>
              {isEn
                ? "Follow up in fix/auth-clock-skew..."
                : "继续在 fix/auth-clock-skew 隔离分支追问或修改..."}
            </span>
            <ArrowUp className="h-3.5 w-3.5" />
          </div>
        </div>
      ) : (
        /* ==================== SIDE-DOMAIN OBSIDIAN WORKBENCH ==================== */
        <div
          className={cn(
            "flex-1 flex-col justify-between bg-app-surface px-5 py-4 sm:px-7 sm:py-5 md:flex",
            snap.mobileFocus === "workbench" ? "flex" : "hidden"
          )}
        >
          <div>
            <div className="flex items-center justify-between border-b border-line-subtle pb-3 text-xs text-ink-muted">
              <div className="flex items-center gap-2">
                <span className="inline-flex items-center gap-1.5 font-medium text-ink">
                  <span className="h-2 w-2 rounded-full bg-dom-side" />
                  {isEn ? "Side" : "副业域"}
                </span>
                <span>/</span>
                <span className="font-mono">todos/side.md</span>
              </div>
              <span className="inline-flex items-center gap-1.5 rounded-md border border-line bg-app-subtle px-2 py-0.5 text-ink-secondary">
                <ChannelIcon kind="obsidian" size={12} />
                {isEn ? "Side Vault Locked" : "已锁定副业 Obsidian 库"}
              </span>
            </div>

            <h3 className="mt-3.5 text-xl font-semibold tracking-tight text-ink">
              {isEn
                ? "Reply to pilot client on air-gapped seat pricing"
                : "回复试点客户关于私有化部署与报价档位的问题"}
            </h3>

            <div className="mt-2.5 rounded-xl border border-line-subtle bg-app-subtle px-4 py-2.5">
              <div className="flex items-center gap-2 text-xs text-ink-muted">
                <ChannelIcon kind="wecom" size={13} />
                <span className="font-medium text-ink">
                  {isEn ? "Alex Chen · Pebble Pilot" : "陈总 · 卵石试点客户群"}
                </span>
              </div>
              <p className="mt-1 text-sub text-ink-secondary">
                {isEn
                  ? "Do you offer tiered seat licensing for air-gapped intranet deployments, and what is the lead time?"
                  : "咱们私有化内网版支持按并发席位阶梯授权吗？离线安装包交付周期大概多久？"}
              </p>
            </div>

            <div className="mt-3 overflow-hidden rounded-xl bg-code p-3 font-mono text-xs text-code-ink">
              <div className="space-y-1">
                {snap.obsTrace.map((step) => (
                  <div
                    key={step.id}
                    className="flex items-center gap-2 px-1 py-0.5 text-code-ink/90"
                  >
                    <TraceIcon step={step} />
                    <span>{step.label}</span>
                  </div>
                ))}
              </div>
            </div>

            <div className="mt-3 rounded-xl border border-app-draft-border bg-app-draft p-3.5">
              <div className="flex items-center justify-between text-xs">
                <span className="inline-flex items-center gap-1.5 font-semibold text-ink">
                  <ChannelIcon kind="wecom" size={12} />
                  {isEn ? "Reply Draft · Pebble Pilot" : "回复草稿 · 卵石试点客户群"}
                </span>
                <span
                  className={cn(
                    "rounded-full px-2 py-0.5 font-medium",
                    snap.obsApproved
                      ? "bg-ok-bg text-ok"
                      : "bg-brand-tint text-brand-ink"
                  )}
                >
                  {snap.obsApproved
                    ? isEn
                      ? "Copied & Done ✓"
                      : "已复制并结项 ✓"
                    : isEn
                      ? "1 local note cited"
                      : "已引用 1 篇本域笔记"}
                </span>
              </div>

              <p className="mt-1.5 text-sub leading-relaxed text-ink">
                {isEn
                  ? "Hi Alex, our air-gapped edition offers 20, 50, and unlimited seat annual tiers. Offline Docker bundles are delivered within 3 business days."
                  : "陈总好，内网版提供 20 / 50 / 不限席位三档年度授权，标准 Docker 离线镜像包 3 个工作日内即可完成交付联调。"}
              </p>

              <div className="mt-2.5 flex items-center justify-end border-t border-app-draft-border pt-2.5 text-xs">
                <button
                  type="button"
                  data-demo-target="btn-approve-obs"
                  onClick={() => onJump(20100)}
                  className={cn(
                    "inline-flex h-7 items-center gap-1.5 rounded-lg px-3 font-medium transition-colors",
                    snap.obsApproved
                      ? "bg-ok text-on-brand"
                      : "zeno-logo-btn"
                  )}
                >
                  <Check className="h-3.5 w-3.5" />
                  <span>{isEn ? "Copy & Complete" : "复制并完成"}</span>
                  <kbd className="ml-0.5 font-mono text-xs opacity-85">⌘⇧C</kbd>
                </button>
              </div>
            </div>
          </div>

          <div className="mt-3 flex h-9 items-center justify-between rounded-xl border border-line-subtle bg-app-subtle px-3.5 text-xs text-ink-subtle">
            <span>
              {isEn
                ? "zeno-mcp locked strictly to [Side] domain..."
                : "zeno-mcp 单域边界已锁定 [副业] 工作域..."}
            </span>
            <ArrowUp className="h-3.5 w-3.5" />
          </div>
        </div>
      )}
    </div>
  );
}
