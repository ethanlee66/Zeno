import type { ChannelKind } from "../BrandIcons";
import type { Locale } from "../../hooks/usePreferences";

export const DEMO_TOTAL_MS = 23500;
export const DEMO_REDUCED_MOTION_DEFAULT_MS = 10200;

export type ActiveTodoId = "ci" | "obsidian";
export type DemoFilter = "all" | "work";

export interface DemoChapter {
  id: string;
  index: string;
  startMs: number;
  label: string;
}

export interface DemoTodoRow {
  id: "ci" | "obsidian" | "roadmap" | "website" | "dental";
  targetId?: string;
  source: ChannelKind;
  channel: string;
  domain: "work" | "side" | "personal";
  domainLabel: string;
  priority?: "P1" | "P2";
  due: string;
  title: string;
  preview: string;
  draftReady?: boolean;
}

export interface DemoTraceStep {
  id: string;
  targetId?: string;
  kind: "read" | "branch" | "edit" | "test" | "guard" | "note";
  label: string;
  duration?: string;
  status: "running" | "done";
}

export interface CursorSegment {
  t0: number;
  t1: number;
  from: string;
  to: string;
  fx?: number;
  fy?: number;
  arc?: number;
  clickAt?: number;
  hudZh?: string;
  hudEn?: string;
}

export interface DemoSnapshot {
  activeTodo: ActiveTodoId;
  mobileFocus: "queue" | "workbench";
  filter: DemoFilter;
  activeChapterIndex: number;
  pendingCount: number;
  doneCount: number;
  progressPct: number;
  hoveredTarget: string | null;
  clickingTarget: string | null;
  cursorPressed: boolean;
  cursorHud: string | null;
  ciTrace: DemoTraceStep[];
  diffExpanded: boolean;
  ciDraftAppend: string;
  ciApproved: boolean;
  obsTrace: DemoTraceStep[];
  obsApproved: boolean;
  toastMessage: string | null;
}

/**
 * Rich-from-Frame-0 Choreography:
 * The Zeno Workbench starts fully populated (source context, trace, and warm reply draft
 * are visible immediately—never half-empty!). The cursor demonstrates domain filtering,
 * expanding the inline Git Worktree Rust diff, tweaking the reply draft, pressing ⌘⇧C,
 * and switching to the Side-domain Obsidian Todo.
 */
export const CURSOR_SEGMENTS: CursorSegment[] = [
  {
    t0: 450,
    t1: 1450,
    from: "park",
    to: "chip-work",
    fx: 0.5,
    fy: 0.52,
    arc: -16,
    clickAt: 1580,
    hudZh: "筛选 [工作] 域",
    hudEn: "Filter [Work]",
  },
  {
    t0: 2100,
    t1: 3050,
    from: "chip-work",
    to: "row-ci",
    fx: 0.52,
    fy: 0.52,
    arc: 14,
    clickAt: 3180,
    hudZh: "聚焦飞书待办",
    hudEn: "Focus Todo",
  },
  {
    t0: 4100,
    t1: 5250,
    from: "row-ci",
    to: "trace-patch",
    fx: 0.46,
    fy: 0.5,
    arc: -20,
    clickAt: 5380,
    hudZh: "展开 Worktree Diff",
    hudEn: "Expand Diff",
  },
  {
    t0: 6900,
    t1: 7950,
    from: "trace-patch",
    to: "draft-body",
    fx: 0.62,
    fy: 0.56,
    arc: 16,
    clickAt: 8080,
    hudZh: "E · 微调草稿",
    hudEn: "E · Tweak draft",
  },
  {
    t0: 10300,
    t1: 11250,
    from: "draft-body",
    to: "btn-approve-ci",
    fx: 0.5,
    fy: 0.52,
    arc: 14,
    clickAt: 11400,
    hudZh: "⌘⇧C 复制并完成",
    hudEn: "⌘⇧C Copy & Done",
  },
  {
    t0: 13500,
    t1: 14550,
    from: "btn-approve-ci",
    to: "chip-all",
    fx: 0.5,
    fy: 0.5,
    arc: -26,
    clickAt: 14680,
    hudZh: "切回全部工作域",
    hudEn: "All Domains",
  },
  {
    t0: 15150,
    t1: 16150,
    from: "chip-all",
    to: "row-obsidian",
    fx: 0.48,
    fy: 0.52,
    arc: 16,
    clickAt: 16280,
    hudZh: "切换 [副业] 待办",
    hudEn: "Open [Side] Todo",
  },
  {
    t0: 18500,
    t1: 19650,
    from: "row-obsidian",
    to: "btn-approve-obs",
    fx: 0.5,
    fy: 0.52,
    arc: 22,
    clickAt: 19800,
    hudZh: "⌘⇧C 复制并完成",
    hudEn: "⌘⇧C Copy & Done",
  },
];

export function getDemoChapters(locale: Locale): DemoChapter[] {
  if (locale === "en") {
    return [
      { id: "triage", index: "01", startMs: 0, label: "Domain Filter" },
      { id: "worktree", index: "02", startMs: 4000, label: "Worktree Diff" },
      { id: "approve", index: "03", startMs: 6900, label: "⌘⇧C Sign-off" },
      { id: "obsidian", index: "04", startMs: 13500, label: "Obsidian Vault" },
    ];
  }
  return [
    { id: "triage", index: "01", startMs: 0, label: "按域过滤" },
    { id: "worktree", index: "02", startMs: 4000, label: "隔离分支 Diff" },
    { id: "approve", index: "03", startMs: 6900, label: "微调拍板结项" },
    { id: "obsidian", index: "04", startMs: 13500, label: "切副业查笔记" },
  ];
}

export function getDemoRows(locale: Locale): DemoTodoRow[] {
  if (locale === "en") {
    return [
      {
        id: "ci",
        targetId: "row-ci",
        source: "feishu",
        channel: "Platform · Zhou Yuan",
        domain: "work",
        domainLabel: "Work",
        priority: "P1",
        due: "17:00",
        title: "Fix flaky auth_session_refresh login test in CI",
        preview: "Timed out twice on staging—clock skew tolerance?",
        draftReady: true,
      },
      {
        id: "obsidian",
        targetId: "row-obsidian",
        source: "wecom",
        channel: "Pebble Pilot",
        domain: "side",
        domainLabel: "Side",
        priority: "P1",
        due: "18:30",
        title: "Reply to pilot client on air-gapped seat pricing",
        preview: "20/50 seat annual tiers & offline Docker bundle?",
        draftReady: true,
      },
      {
        id: "roadmap",
        source: "feishu",
        channel: "Roadmap · Lin Xiao",
        domain: "work",
        domainLabel: "Work",
        priority: "P1",
        due: "Tomorrow",
        title: "Review Q3 product roadmap PDF attachment",
        preview: "Confirm API freeze milestone in attached v2 sheet.",
      },
      {
        id: "website",
        source: "github",
        channel: "zeno-core #142",
        domain: "work",
        domainLabel: "Work",
        priority: "P2",
        due: "12-22",
        title: "Audit MCP streamable HTTP idle timeout",
        preview: "Keep native --resume alive across long test suites.",
      },
      {
        id: "dental",
        source: "mail",
        channel: "Riverside Dental",
        domain: "personal",
        domainLabel: "Personal",
        due: "Thu 15:30",
        title: "Confirm Thursday dental checkup slot",
        preview: "Reply to confirm 15:30 appointment.",
      },
    ];
  }

  return [
    {
      id: "ci",
      targetId: "row-ci",
      source: "feishu",
      channel: "澄光平台组 · 周远",
      domain: "work",
      domainLabel: "工作",
      priority: "P1",
      due: "今天 17:00",
      title: "修复 CI 里时好时坏的登录测试",
      preview: "预发 auth_session_refresh 单测偶发超时两次",
      draftReady: true,
    },
    {
      id: "obsidian",
      targetId: "row-obsidian",
      source: "wecom",
      channel: "卵石试点客户群",
      domain: "side",
      domainLabel: "副业",
      priority: "P1",
      due: "今天 18:30",
      title: "回复试点客户关于私有化部署与报价档位的问题",
      preview: "内网版席位阶梯授权与离线交付周期咨询",
      draftReady: true,
    },
    {
      id: "roadmap",
      source: "feishu",
      channel: "路线图群 · 林晓",
      domain: "work",
      domainLabel: "工作",
      priority: "P1",
      due: "明天 10:00",
      title: "审阅林晓发来的三季度路线图草案 PDF",
      preview: "重点确认接口冻结节点与桌面端排期",
    },
    {
      id: "website",
      source: "github",
      channel: "zeno-core #142",
      domain: "work",
      domainLabel: "工作",
      priority: "P2",
      due: "12-22",
      title: "核对本地 MCP HTTP 会话空闲回收阈值",
      preview: "确保长耗时单测不断原生 --resume 上下文",
    },
    {
      id: "dental",
      source: "mail",
      channel: "河畔口腔",
      domain: "personal",
      domainLabel: "个人",
      due: "明天 15:30",
      title: "确认周四下午牙医复诊预约",
      preview: "确认明天 15:30 复诊时段是否调整",
    },
  ];
}

function sliceStreamText(full: string, t: number, startMs: number, endMs: number): string {
  if (t <= startMs) return "";
  if (t >= endMs) return full;
  const ratio = (t - startMs) / (endMs - startMs);
  const count = Math.max(1, Math.floor(full.length * ratio));
  return full.slice(0, count);
}

export function deriveDemoSnapshot(ms: number, locale: Locale): DemoSnapshot {
  const t = Math.max(0, Math.min(DEMO_TOTAL_MS, ms));
  const isEn = locale === "en";

  const chapters = getDemoChapters(locale);
  let activeChapterIndex = 0;
  for (let i = chapters.length - 1; i >= 0; i--) {
    if (t >= chapters[i].startMs) {
      activeChapterIndex = i;
      break;
    }
  }

  const activeTodo: ActiveTodoId = t >= 16320 ? "obsidian" : "ci";
  const mobileFocus: "queue" | "workbench" =
    t < 3300 || (t >= 13500 && t < 16350) ? "queue" : "workbench";
  const filter: DemoFilter = t >= 1600 && t < 14700 ? "work" : "all";

  // All 4 trace rows are visible from t=0 so the workbench never looks empty
  const ciTrace: DemoTraceStep[] = [
    {
      id: "read",
      kind: "read",
      label: isEn
        ? "Read platform-api/tests/auth_session_refresh.rs"
        : "已读取 platform-api/tests/auth_session_refresh.rs",
      status: "done",
    },
    {
      id: "branch",
      kind: "branch",
      label: isEn
        ? "zeno_prepare_worktree -> fix/auth-clock-skew"
        : "准备隔离代码分支 · fix/auth-clock-skew",
      status: "done",
    },
    {
      id: "patch",
      targetId: "trace-patch",
      kind: "edit",
      label: isEn
        ? "Patched auth_session_refresh.rs (MockClock::advance)"
        : "已修改 auth_session_refresh.rs（点击查看 Diff）",
      status: "done",
    },
    {
      id: "test",
      kind: "test",
      label: "cargo test -p platform-api auth_session_refresh",
      duration: isEn ? "4/4 green · 4s" : "4/4 通过 · 4 秒",
      status: t < 2400 ? "running" : "done",
    },
  ];

  const diffExpanded = t >= 5420;
  const appendFull = isEn ? ", merging to staging this afternoon." : "，下午合入预发。";
  const ciDraftAppend = sliceStreamText(appendFull, t, 8220, 9950);
  const ciApproved = t >= 11430;

  const obsTrace: DemoTraceStep[] = [
    {
      id: "guard",
      kind: "guard",
      label: isEn
        ? "zeno_mcp single-domain lock verified: [Side]"
        : "zeno_mcp 单域硬隔离校验通过：锁定工作域 [副业]",
      status: "done",
    },
    {
      id: "note",
      kind: "note",
      label: isEn
        ? "zeno_search_notes -> on-prem-pricing-2026.md"
        : "zeno_search_notes -> 检索本域 Obsidian《私有化报价手册.md》",
      status: "done",
    },
  ];

  const obsApproved = t >= 19830;

  let pendingCount = 8;
  let doneCount = 3;
  let progressPct = 27;
  if (ciApproved) {
    pendingCount = 7;
    doneCount = 4;
    progressPct = 38;
  }
  if (obsApproved) {
    pendingCount = 6;
    doneCount = 5;
    progressPct = 50;
  }

  let clickingTarget: string | null = null;
  let cursorPressed = false;
  let hoveredTarget: string | null = null;
  let cursorHud: string | null = null;

  if (t >= 8200 && t <= 10050) {
    cursorHud = isEn ? "Editing draft..." : "补充回复细节...";
  }

  for (const seg of CURSOR_SEGMENTS) {
    if (t >= seg.t0 + 200 && t <= seg.t1 + 650) {
      cursorHud = isEn ? (seg.hudEn ?? null) : (seg.hudZh ?? null);
    }
    if (t >= seg.t1 - 120 && t <= seg.t1 + 850) {
      hoveredTarget = seg.to;
    }
    if (seg.clickAt !== undefined && t >= seg.clickAt - 40 && t <= seg.clickAt + 360) {
      clickingTarget = seg.to;
      if (t <= seg.clickAt + 140) {
        cursorPressed = true;
      }
    }
  }

  let toastMessage: string | null = null;
  if (t >= 11460 && t <= 13200) {
    toastMessage = isEn
      ? "Copied Feishu reply & archived Todo"
      : "已复制飞书回复草稿并归档待办";
  } else if (t >= 19860 && t <= 22800) {
    toastMessage = isEn
      ? "Copied cited WeCom reply & archived Todo"
      : "已复制带笔记出处的企微回复并结项";
  }

  return {
    activeTodo,
    mobileFocus,
    filter,
    activeChapterIndex,
    pendingCount,
    doneCount,
    progressPct,
    hoveredTarget,
    clickingTarget,
    cursorPressed,
    cursorHud,
    ciTrace,
    diffExpanded,
    ciDraftAppend,
    ciApproved,
    obsTrace,
    obsApproved,
    toastMessage,
  };
}
