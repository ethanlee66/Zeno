import type { Messages } from "../zh-CN";

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

const usage = {
  ranges: { "24h": "24 hours", "7d": "7 days", "30d": "30 days", "90d": "90 days" },
  metrics: { cost: "Cost", tokens: "Tokens" },
  dims: { kind: "Purpose", domain: "Workspace", model: "Model", provider: "Provider" },
  kinds: {
    chat: "Ask Zeno", workbench: "To-do sessions", task_session: "Child threads", triage: "Background triage", triage_fallback: "Triage fallback",
    memory_dream: "Memory consolidation", memory_eval: "Memory evaluation", reply_draft: "Reply drafts", preexec: "Pre-run",
    session_acceptance: "Task acceptance", task_group_summary: "Old task summary", task_lessons: "Task lessons", wechat_route: "WeChat routing", crew_talk: "Crew member chat", crew_notes: "Crew member lessons", crew_handover: "Crew lead handover", probe: "Connection test",
  } as Record<string, string>,
  unknownKind: "Unknown purpose",
  providers: { custom: "Custom CLI", openai_compatible: "OpenAI-compatible" } as Record<string, string>,
  unknownProvider: "Unknown provider",
  crossDomain: "Across workspaces",
  other: "Other",
  dayLabel: (month: number, day: number) => `${MONTHS[month - 1] ?? month} ${day}`,
  aria: "Usage",
  description: "Token usage and cost of model calls by purpose, workspace and model",
  title: "Usage",
  refreshAria: "Refresh usage",
  closeAria: "Close usage",
  loadFailed: (err: string) => `Failed to load usage: ${err}`,
  emptyTitle: "No usage in this period yet",
  emptyHint: "Try a longer time range.",
  noMatch: "No usage matches these filters",
  clearFilters: "Clear filters",
  clearFilter: (label: string) => `Remove filter: ${label}`,
  unmeteredCalls: (n: string) => `${n} calls didn't report usage`,
  uncostedCalls: (n: string) => `${n} calls didn't report cost`,
  sessions: (n: string) => `${n} sessions`,
  hitRate: (pct: string) => `${pct} hit`,
  totalTokens: "Tokens processed",
  newInput: "New input",
  cacheRead: "Cache read",
  cacheWrite: "Cache write",
  cacheHit: "Cache hit",
  output: "Output",
  calls: "Calls",
  cost: "Cost",
  share: "Share",
  chartAria: "Usage trend chart; pick a column to see only that period",
} satisfies Messages["usage"];

export default usage;
