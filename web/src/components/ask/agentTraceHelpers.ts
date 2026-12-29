import { tr } from "../../i18n";
import { bareToolName, unwrapToolCall } from "../../legacy";
import type { ChatThoughtRecord, ChatToolRecord } from "../../types";
import { formatClock } from "../../utils/common";

export type TraceVisualKind =
  | "thinking"
  | "command"
  | "read"
  | "folder"
  | "write"
  | "search"
  | "web"
  | "subagent"
  | "plan"
  | "waiting"
  | "action";

export type TraceSummaryBucket = "commands" | "reads" | "edits" | "searches" | "actions";

export type PlanItemStatus = "done" | "active" | "pending" | "cancelled";
export interface PlanItem { title: string; status: PlanItemStatus }
export interface TracePlan { items: PlanItem[]; truncated: boolean }

export interface AgentTraceStep {
  id: string;
  order: number;
  tieRank: number;
  visualKind: TraceVisualKind;
  bucket?: TraceSummaryBucket;
  status: ChatToolRecord["status"];
  prefix: string;
  primary: string;
  monoPrimary: boolean;
  clock: string;
  showClock: boolean;
  durationLabel: string;
  hasDetail: boolean;
  detailKind: "thinking" | "tool";
  thoughtText?: string;
  toolTitle?: string;
  toolArgs?: Array<[string, string]>;
  toolOutput?: string;
  /** Set when a progress update carries a readable step list; replaces the raw argument. */
  plan?: TracePlan;
  /** Where the owner answers, for a run that waits for them. */
  link?: string;
}

const COMMAND_TOOLS = new Set(["run_command", "bash", "command_execution"]);
const FILE_READ_TOOLS = new Set(["read_file", "read", "read_note"]);
const FOLDER_TOOLS = new Set(["list_dir"]);
const FILE_WRITE_TOOLS = new Set(["write_file", "write"]);
const FILE_EDIT_TOOLS = new Set(["edit_file", "edit", "multiedit", "file_change"]);
const CODE_SEARCH_TOOLS = new Set(["grep_search", "grep", "find_by_name", "glob"]);
const MSG_SEARCH_TOOLS = new Set(["search_messages", "search_wechat", "search_history", "search_notes"]);
const WEB_TOOLS = new Set(["search_web", "websearch", "read_url_content", "webfetch"]);
const SUBAGENT_TOOLS = new Set(["invoke_subagent", "spawn_agent", "propose_task_session", "propose_task_group", "agent", "task"]);
const PLAN_TOOLS = new Set(["update_steps", "todowrite"]);
/** Not a tool: the step an external session shows while it waits for the owner. The backend writes the same name. */
export const WAITING_STEP = "waiting_for_owner";
const MUTATION_ACTION_TOOLS = new Set([
  "add_todo", "complete_todo", "update_todo", "attach_artifact",
  "draft_reply", "save_todo_draft", "save_note", "configure_domains", "configure_source",
  "propose_memory", "propose_skill",
]);
const RUN_ACTION_TOOLS = new Set(["sync", "test_source", "daily_triage"]);

const WORKSPACE_ROOT_RE = /^(?:\/(?:Users|home)\/[^/]+|[A-Za-z]:\/Users\/[^/]+)\/(?:Desktop|Documents|Downloads|Code|Projects|Repos|Workspace|Developer|src|work|dev)\/(.+)$/i;
const WORKTREE_SLOT_RE = /\/(?:\.zeno-worktrees|worktrees)\/[^/]+\/(?:[^/]+\/)?(.+)$/i;
const HOME_DIR_RE = /^(?:\/(?:Users|home)\/[^/]+|[A-Za-z]:\/Users\/[^/]+)\/(.+)$/;

export function formatWorkspacePath(raw: string): string {
  const norm = raw.trim().replace(/\\/g, "/").replace(/\/+$/, "");
  if (!norm) return "";
  const ws = norm.match(WORKSPACE_ROOT_RE);
  const wt = !ws ? norm.match(WORKTREE_SLOT_RE) : null;
  const home = !ws && !wt ? norm.match(HOME_DIR_RE) : null;
  const rel = ws ? ws[1] : wt ? wt[1] : home ? `~/${home[1]}` : norm;
  const parts = rel.split("/").filter(Boolean);
  if (rel.length > 78 && parts.length > 4) {
    return `${parts[0]}/…/${parts.slice(-3).join("/")}`;
  }
  return rel;
}

export function formatWorkDuration(totalSeconds: number): string {
  const t = tr().ask.process;
  const secs = Math.max(0, Math.round(totalSeconds));
  const h = Math.floor(secs / 3600);
  const m = Math.floor((secs % 3600) / 60);
  const s = secs % 60;
  if (h > 0) return t.clockHms(h, m, s);
  if (m > 0) return t.clockMs(m, s);
  return t.clockS(s);
}

function formatStepMs(ms?: number): string {
  if (typeof ms !== "number" || !Number.isFinite(ms) || ms < 2000) return "";
  return formatWorkDuration(Math.round(ms / 1000));
}

export function summarizeThoughtPreview(raw: string): string {
  const lines = raw.split(/\r?\n/);
  for (const line of lines) {
    const cleaned = line
      .trim()
      .replace(/^```.*$/, "")
      .replace(/^(?:#{1,6}|>+|-|\*|\d+\.)\s+/, "")
      .replace(/\*\*([^*]+)\*\*/g, "$1")
      .replace(/__([^_]+)__/g, "$1")
      .replace(/\s+/g, " ")
      .trim();
    if (cleaned) return cleaned;
  }
  return tr().ask.process.thoughtTitle;
}

function strArg(args: Record<string, unknown> | undefined, keys: string[]): string {
  if (!args) return "";
  for (const k of keys) {
    const v = args[k];
    if (typeof v === "string" && v.trim()) return v.trim();
  }
  return "";
}

function numArg(args: Record<string, unknown> | undefined, keys: string[]): number | undefined {
  if (!args) return undefined;
  for (const k of keys) {
    const v = args[k];
    if (typeof v === "number" && Number.isFinite(v)) return v;
  }
  return undefined;
}

function fmtArgValue(v: unknown): string {
  if (typeof v === "string") return v;
  if (typeof v === "number" || typeof v === "boolean") return String(v);
  try {
    return JSON.stringify(v, null, 2);
  } catch {
    return String(v);
  }
}

function argLabel(toolName: string, key: string): string {
  const t = tr().ask.process;
  return key === "to" && bareToolName(toolName) === "draft_reply" ? t.recipient : t.args[key] ?? key;
}

function extractLineRangeSuffix(args?: Record<string, unknown>): string {
  const start = numArg(args, ["StartLine", "start_line", "offset"]);
  const end = numArg(args, ["EndLine", "end_line"]);
  if (start !== undefined && end !== undefined && end >= start) return `#L${start}-${end}`;
  if (start !== undefined && start > 1) return `#L${start}`;
  return "";
}

const PLAN_ARG_KEYS = ["steps", "todos"];

function planItemStatus(raw: unknown): PlanItemStatus {
  switch (typeof raw === "string" ? raw.toLowerCase() : "") {
    case "done": case "complete": case "completed": return "done";
    case "in_progress": case "running": case "active": return "active";
    case "cancelled": case "canceled": case "skipped": return "cancelled";
    default: return "pending";
  }
}

/** Nested arguments arrive as JSON text that the backend may have cut; a cut list keeps its complete items. */
function parsePlanArray(raw: unknown): { items: unknown[]; truncated: boolean } | null {
  if (Array.isArray(raw)) return { items: raw, truncated: false };
  if (typeof raw !== "string" || !raw.trim().startsWith("[")) return null;
  const parse = (text: string): unknown[] | null => {
    try {
      const doc: unknown = JSON.parse(text);
      return Array.isArray(doc) ? doc : null;
    } catch {
      return null;
    }
  };
  const whole = parse(raw);
  if (whole) return { items: whole, truncated: false };
  for (let end = raw.lastIndexOf("}"); end > 0; end = raw.lastIndexOf("}", end - 1)) {
    const items = parse(`${raw.slice(0, end + 1)}]`);
    if (items) return { items, truncated: true };
  }
  return null;
}

function extractPlan(args: Record<string, unknown>): TracePlan | undefined {
  const key = PLAN_ARG_KEYS.find((k) => args[k] !== undefined);
  const parsed = key ? parsePlanArray(args[key]) : null;
  if (!parsed) return undefined;
  const items = parsed.items.flatMap((item): PlanItem[] => {
    if (!item || typeof item !== "object") return [];
    const rec = item as Record<string, unknown>;
    const title = strArg(rec, ["title", "content"]);
    return title ? [{ title, status: planItemStatus(rec.status) }] : [];
  });
  return items.length > 0 ? { items, truncated: parsed.truncated } : undefined;
}

function extractFallbackArgChip(args?: Record<string, unknown>, summary?: string): { text: string; mono: boolean } {
  if (args) {
    const to = strArg(args, ["to"]);
    if (to && typeof args.text === "string") return { text: tr().ask.process.chipTo(to), mono: false };
    const from = strArg(args, ["from"]);
    if (from) return { text: to ? `${from} → ${to}` : from, mono: true };
    for (const [keys, mono, isPath] of [
      [["Role", "role", "title", "description", "keyword", "query", "Query"], false, false],
      [["repo", "branch", "kind", "todo_id", "id", "domain"], true, false],
      [["Path", "path", "file_path", "TargetFile", "AbsolutePath", "DirectoryPath"], false, true],
    ] as Array<[string[], boolean, boolean]>) {
      const v = strArg(args, keys);
      if (v) return { text: isPath ? formatWorkspacePath(v) : v, mono };
    }
  }
  const firstLine = summary?.split(/\r?\n/).find((l) => l.trim())?.trim() ?? "";
  if (firstLine && firstLine !== tr().ask.process.returned && firstLine !== tr().ask.process.completed) {
    return { text: firstLine, mono: false };
  }
  return { text: "", mono: false };
}

function validClock(ts?: string): string {
  if (!ts) return "";
  const c = formatClock(ts);
  return /^\d{2}:\d{2}$/.test(c) ? c : "";
}

function buildToolTraceStep(tc: ChatToolRecord, fallbackIndex: number): AgentTraceStep {
  const t = tr().ask.process;
  const unwrapped = unwrapToolCall(tc.name, tc.arguments);
  const bare = bareToolName(unwrapped.name);
  const args = unwrapped.args;
  const isRunning = tc.status === "running";
  const toolLabel = t.tools[bare] ?? unwrapped.name;

  let visualKind: TraceVisualKind = "action";
  let bucket: TraceSummaryBucket = "actions";
  let prefix = toolLabel;
  let primary = "";
  let monoPrimary = false;
  let plan: TracePlan | undefined;
  let link: string | undefined;

  if (COMMAND_TOOLS.has(bare)) {
    visualKind = "command";
    bucket = "commands";
    const cmd = strArg(args, ["CommandLine", "command"]).replace(/\s+/g, " ").trim();
    if (cmd) {
      prefix = "";
      primary = cmd;
      monoPrimary = true;
    } else {
      primary = strArg(args, ["toolSummary", "description"]);
    }
  } else if (FILE_READ_TOOLS.has(bare)) {
    visualKind = "read";
    bucket = "reads";
    prefix = isRunning ? t.verbReadRun : t.verbReadDone;
    const rawPath = strArg(args, ["Path", "path", "file_path", "TargetFile", "AbsolutePath", "id"]);
    primary = rawPath ? `${formatWorkspacePath(rawPath)}${extractLineRangeSuffix(args)}` : "";
  } else if (FOLDER_TOOLS.has(bare)) {
    visualKind = "folder";
    bucket = "reads";
    prefix = isRunning ? t.verbBrowseRun : t.verbBrowseDone;
    const rawPath = strArg(args, ["DirectoryPath", "AbsolutePath", "Path", "path"]);
    primary = rawPath ? formatWorkspacePath(rawPath) : "";
  } else if (FILE_WRITE_TOOLS.has(bare) || FILE_EDIT_TOOLS.has(bare)) {
    visualKind = "write";
    bucket = "edits";
    const isWrite = FILE_WRITE_TOOLS.has(bare);
    prefix = isWrite
      ? (isRunning ? t.verbWriteRun : t.verbWriteDone)
      : (isRunning ? t.verbEditRun : t.verbEditDone);
    const rawPath = strArg(args, ["Path", "path", "file_path", "TargetFile", "AbsolutePath"]);
    const summaryFirst = !rawPath ? (tc.summary?.split(/\r?\n/).find((l) => l.trim())?.trim() ?? "") : "";
    primary = rawPath ? formatWorkspacePath(rawPath) : formatWorkspacePath(summaryFirst);
  } else if (CODE_SEARCH_TOOLS.has(bare)) {
    visualKind = "search";
    bucket = "searches";
    const pat = strArg(args, ["pattern", "Pattern", "query", "Query"]);
    const dir = strArg(args, ["Path", "path", "SearchPath", "SearchDirectory", "DirectoryPath"]);
    primary = [pat, dir ? formatWorkspacePath(dir) : ""].filter(Boolean).join("  ");
    monoPrimary = Boolean(pat);
  } else if (MSG_SEARCH_TOOLS.has(bare)) {
    visualKind = "search";
    bucket = "searches";
    primary = strArg(args, ["query", "Query", "keyword", "domain"]);
  } else if (WEB_TOOLS.has(bare)) {
    visualKind = "web";
    bucket = "searches";
    const q = strArg(args, ["query", "Query"]);
    const url = strArg(args, ["url", "Url"]);
    primary = q || url;
    monoPrimary = !q && Boolean(url);
  } else if (SUBAGENT_TOOLS.has(bare)) {
    visualKind = "subagent";
    bucket = "actions";
    primary = strArg(args, ["Role", "role", "title", "description", "TypeName", "type", "repo"]);
  } else if (PLAN_TOOLS.has(bare)) {
    visualKind = "plan";
    bucket = "actions";
    plan = extractPlan(args);
    if (plan) {
      const { items, truncated } = plan;
      if (!truncated) prefix = `${toolLabel} ${items.filter((i) => i.status === "done").length}/${items.length}`;
      primary = currentPlanItem(plan)?.title ?? "";
    }
  } else if (bare === WAITING_STEP) {
    visualKind = "waiting";
    const url = strArg(args, ["url"]);
    if (/^https?:\/\//i.test(url)) link = url;
  } else {
    bucket = "actions";
    if (bare === "prepare_worktree") {
      visualKind = "subagent";
    } else if (MUTATION_ACTION_TOOLS.has(bare)) {
      visualKind = "write";
    } else if (RUN_ACTION_TOOLS.has(bare)) {
      visualKind = "command";
    } else {
      visualKind = "read";
    }
    const chip = extractFallbackArgChip(args, tc.summary);
    primary = chip.text;
    monoPrimary = chip.mono;
  }

  const argEntries: Array<[string, string]> = Object.entries(args)
    .filter(([k, v]) => v !== undefined && v !== null && v !== "" && !(plan && PLAN_ARG_KEYS.includes(k)))
    .map(([k, v]) => [argLabel(unwrapped.name, k), fmtArgValue(v)]);
  const outputText = tc.summary?.trim() || "";
  const hasMeaningfulOutput = Boolean(outputText && outputText !== t.returned && outputText !== t.completed);

  return {
    id: tc.id || `${bare}-${fallbackIndex}`,
    order: typeof tc.order === "number" ? tc.order : Number.MAX_SAFE_INTEGER,
    tieRank: 10_000 + fallbackIndex,
    visualKind,
    bucket,
    status: tc.status,
    prefix,
    primary,
    monoPrimary,
    clock: validClock(tc.at),
    showClock: false,
    durationLabel: formatStepMs(tc.duration_ms),
    hasDetail: Boolean(plan) || argEntries.length > 0 || hasMeaningfulOutput || tc.status === "error",
    detailKind: "tool",
    toolTitle: unwrapped.name,
    toolArgs: argEntries,
    toolOutput: outputText || (t.resultFallback[tc.status] ?? t.completed),
    plan,
    link,
  };
}

/** The newest readable step list of a run; a step still open when the run ended counts as not started. */
export function latestPlan(steps: AgentTraceStep[], running: boolean): TracePlan | undefined {
  const plan = steps.filter((s) => s.plan && s.status !== "error").at(-1)?.plan;
  if (!plan || running) return plan;
  return { ...plan, items: plan.items.map((i) => (i.status === "active" ? { ...i, status: "pending" } : i)) };
}

/** The step in hand, or the first one waiting. */
export function currentPlanItem(plan: TracePlan): PlanItem | undefined {
  return plan.items.find((i) => i.status === "active") ?? plan.items.find((i) => i.status === "pending");
}

/** Every readable progress update is already in the one task list, so only the unreadable or failed ones stay rows. */
export function withoutPlanUpdates(steps: AgentTraceStep[]): AgentTraceStep[] {
  return steps.filter((s) => !s.plan || s.status === "error");
}

/** The one line shown while a run works: the step in hand, else what Zeno is doing between steps. */
export function liveActivity(steps: AgentTraceStep[], hasText: boolean): { prefix: string; primary: string; mono: boolean; kind: TraceVisualKind; link?: string } {
  const t = tr().ask.process;
  // Once the owner has answered, the wait is no longer what the run is at.
  const step = steps.filter((s) => s.status === "running").at(-1)
    ?? (hasText ? undefined : steps.filter((s) => s.visualKind !== "waiting").at(-1));
  if (!step) return { prefix: hasText ? t.composing : t.preparing, primary: "", mono: false, kind: "thinking" };
  const isBareCommand = step.visualKind === "command" && !step.prefix;
  return {
    prefix: isBareCommand ? (step.status === "running" ? t.verbCommandRun : t.verbCommandDone) : step.prefix,
    primary: step.primary,
    mono: step.monoPrimary,
    kind: step.visualKind,
    link: step.link,
  };
}

function joinNaturalParts(parts: string[]): string {
  const t = tr().ask.process;
  if (parts.length === 0) return "";
  const joined = parts.length === 1
    ? parts[0]
    : parts.length === 2
      ? t.summaryJoinTwo(parts[0], parts[1])
      : t.summaryJoinMany(parts.slice(0, -1), parts[parts.length - 1]);
  // Capitalize leading ASCII letter for English when the first bucket isn't `commands`.
  const firstCode = joined.charCodeAt(0);
  if (firstCode >= 97 && firstCode <= 122) {
    return `${joined[0].toUpperCase()}${joined.slice(1)}`;
  }
  return joined;
}

/** What a finished run did, in one line. */
export function buildTraceSummaryText(
  steps: AgentTraceStep[],
): string {
  const t = tr().ask.process;
  let commands = 0;
  let reads = 0;
  let edits = 0;
  let searches = 0;
  let actions = 0;
  let thoughts = 0;
  let errors = 0;

  for (const s of steps) {
    if (s.visualKind === "thinking") {
      thoughts += 1;
      continue;
    }
    if (s.status === "error") errors += 1;
    switch (s.bucket) {
      case "commands": commands += 1; break;
      case "reads": reads += 1; break;
      case "edits": edits += 1; break;
      case "searches": searches += 1; break;
      default: actions += 1; break;
    }
  }

  const parts: string[] = [];
  if (commands > 0) parts.push(t.summaryCommands(commands));
  if (reads > 0) parts.push(t.summaryReads(reads));
  if (edits > 0) parts.push(t.summaryEdits(edits));
  if (searches > 0) parts.push(t.summarySearches(searches));
  if (actions > 0) parts.push(t.summaryActions(actions));

  if (parts.length > 0) {
    const base = joinNaturalParts(parts);
    return errors > 0 ? `${base} · ${t.summaryErrors(errors)}` : base;
  }
  if (thoughts > 0) {
    return t.summaryThoughtsOnly(thoughts);
  }
  return t.titleDone;
}

export function buildAgentTraceSteps(
  toolCalls: ChatToolRecord[],
  thoughts?: ChatThoughtRecord[],
): AgentTraceStep[] {
  const list: AgentTraceStep[] = [];
  (thoughts ?? []).forEach((th, idx) => {
    const clean = th.text?.trim();
    if (!clean) return;
    list.push({
      id: th.id || `thought-${idx}`,
      order: typeof th.order === "number" ? th.order : Number.MAX_SAFE_INTEGER - 1,
      tieRank: idx,
      visualKind: "thinking",
      status: "complete",
      prefix: "",
      primary: summarizeThoughtPreview(clean),
      monoPrimary: false,
      clock: validClock(th.at),
      showClock: false,
      durationLabel: "",
      hasDetail: clean.length > 64 || clean.includes("\n"),
      detailKind: "thinking",
      thoughtText: clean,
    });
  });

  toolCalls.forEach((tc, idx) => {
    list.push(buildToolTraceStep(tc, idx));
  });

  list.sort((a, b) => (a.order !== b.order ? a.order - b.order : a.tieRank - b.tieRank));

  let lastShownClock = "";
  for (const item of list) {
    if (item.clock && item.clock !== lastShownClock) {
      item.showClock = true;
      lastShownClock = item.clock;
    }
  }
  return list;
}
