/** Shared agent trace logic for Ask Zeno and its topics: tool normalization, progress checklists, thought previews and summary buckets. */

import { siteOf } from "./inline.ts";
import { obj, str, type Json } from "./model.ts";

export type PlanItemStatus = "done" | "active" | "pending" | "cancelled";
export interface PlanItem {
  title: string;
  status: PlanItemStatus;
}
export interface TracePlan {
  items: PlanItem[];
  truncated: boolean;
}

type TraceBucket = "commands" | "reads" | "edits" | "searches" | "actions";

export type StepState = "running" | "ok" | "failed" | "stopped";
/** One thing Zeno did for a reply. */
export interface Step {
  id: string;
  kind?: "tool" | "thinking";
  /** As `canonicalTool` names it. */
  tool: string;
  /** What it works on: a command, a file, a search, or a thought preview. */
  detail: string;
  state: StepState;
  /** As the computer sent them; `formatStepArgs` makes them readable once somebody looks. */
  args?: Json;
  output?: string;
  durationMs?: number;
  at?: string;
  order?: number;
  plan?: TracePlan;
}

export function bareToolName(raw: string): string {
  return raw
    .trim()
    .toLowerCase()
    .replace(/^mcp__[^_]+__/, "")
    .replace(/^mcp__.+?__/, "")
    .replace(/^zeno_/, "");
}

const CANONICAL_TOOLS: Record<string, string> = {
  bash: "Bash",
  run_command: "Bash",
  command_execution: "Bash",
  read: "Read",
  read_file: "Read",
  view_file: "Read",
  read_note: "Read",
  list_dir: "Read",
  glob: "Glob",
  find_by_name: "Glob",
  grep: "Grep",
  grep_search: "Grep",
  search_messages: "Grep",
  search_wechat: "Grep",
  search_history: "Grep",
  search_notes: "Grep",
  write: "Write",
  write_file: "Write",
  write_to_file: "Write",
  edit: "Edit",
  edit_file: "Edit",
  multiedit: "Edit",
  notebookedit: "Edit",
  replace_file_content: "Edit",
  file_change: "Edit",
  webfetch: "WebFetch",
  read_url_content: "WebFetch",
  websearch: "WebSearch",
  search_web: "WebSearch",
  update_steps: "Plan",
  todowrite: "Plan",
};

const BUCKETS: Record<string, TraceBucket> = {
  Bash: "commands",
  Read: "reads",
  Write: "edits",
  Edit: "edits",
  Glob: "searches",
  Grep: "searches",
  WebFetch: "searches",
  WebSearch: "searches",
};

/** Maps runner-specific tool names onto the canonical tool key (`Bash`, `Read`, `Edit`, …) or falls back to the bare name. */
export function canonicalTool(raw: string): string {
  const bare = bareToolName(raw);
  return CANONICAL_TOOLS[bare] ?? (bare || raw.trim());
}

/** The step an external session shows while it waits for the owner; the computer writes the same name. */
export const WAITING_STEP = "waiting_for_owner";
export const isWaitingStep = (step: Step): boolean => step.tool === WAITING_STEP;
/** Where the owner answers, if the app opens such an address. */
export function waitingLink(step: Step): string | null {
  const url = isWaitingStep(step) ? str(step.args?.url) : "";
  return url && siteOf(url) ? url : null;
}

export const isPlanTool = (raw: string): boolean => canonicalTool(raw) === "Plan";

const PATH_KEYS = ["Path", "path", "file_path", "TargetFile", "AbsolutePath", "DirectoryPath"];
const DETAIL_KEYS = [
  "CommandLine",
  "command",
  ...PATH_KEYS,
  "pattern",
  "Pattern",
  "query",
  "Query",
  "url",
  "Url",
  "Role",
  "role",
  "title",
  "name",
  "description",
];

export function shortPath(path: string): string {
  const norm = path.trim().replace(/\\/g, "/").replace(/\/+$/, "");
  const parts = norm.split("/").filter(Boolean);
  return parts.length > 2 && norm.length > 36 ? `…/${parts.slice(-2).join("/")}` : norm;
}

export function stepDetail(rawTool: string, args: Json): string {
  const bare = bareToolName(rawTool);
  if (bare === WAITING_STEP) return "";
  const key = DETAIL_KEYS.find((k) => str(args[k]).trim());
  const val = key ? str(args[key]).trim() : "";
  const formatted = key && PATH_KEYS.includes(key) ? shortPath(val) : (val.split("\n")[0] ?? "");
  const known = bare in CANONICAL_TOOLS;
  return [known ? "" : bare, formatted].filter(Boolean).join(" ");
}

const isBlank = (v: unknown): boolean => v === undefined || v === null || (typeof v === "string" && !v.trim());
export const hasArgs = (args: Json): boolean => Object.values(args).some((v) => !isBlank(v));

const MAX_ARG_VALUE = 1600;
export function formatStepArgs(args: Json): [string, string][] {
  const out: [string, string][] = [];
  for (const [k, v] of Object.entries(args)) {
    if (isBlank(v)) continue;
    let text: string;
    if (typeof v === "string") text = v;
    else if (typeof v === "number" || typeof v === "boolean") text = String(v);
    else {
      try {
        text = JSON.stringify(v, null, 2);
      } catch {
        text = String(v);
      }
    }
    out.push([k, text.length > MAX_ARG_VALUE ? `${text.slice(0, MAX_ARG_VALUE)}…` : text]);
  }
  return out;
}

const PLAN_ARG_KEYS = ["steps", "todos"];

function planItemStatus(raw: unknown): PlanItemStatus {
  switch (typeof raw === "string" ? raw.toLowerCase() : "") {
    case "done":
    case "complete":
    case "completed":
      return "done";
    case "in_progress":
    case "running":
    case "active":
      return "active";
    case "cancelled":
    case "canceled":
    case "skipped":
      return "cancelled";
    default:
      return "pending";
  }
}

/** Nested arguments may arrive as JSON text that the backend truncated; keep every complete item. */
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

export function extractPlan(rawTool: string, args: Json): TracePlan | undefined {
  if (!isPlanTool(rawTool)) return undefined;
  const key = PLAN_ARG_KEYS.find((k) => args[k] !== undefined);
  const parsed = key ? parsePlanArray(args[key]) : null;
  if (!parsed) return undefined;
  const items: PlanItem[] = [];
  for (const entry of parsed.items) {
    const e = obj(entry);
    const title = str(e.title || e.content || e.step || e.activeForm).trim();
    if (!title) continue;
    items.push({ title, status: planItemStatus(e.status) });
  }
  return items.length > 0 ? { items, truncated: parsed.truncated } : undefined;
}

/** The newest progress checklist in a turn, if any. An item still open when the turn ended counts as not started. */
export function latestPlan(steps: readonly Step[], running: boolean): TracePlan | undefined {
  const plan = steps.findLast((s) => s.plan && s.state !== "failed")?.plan;
  if (!plan || running || !plan.items.some((i) => i.status === "active")) return plan;
  return { ...plan, items: plan.items.map((i) => (i.status === "active" ? { ...i, status: "pending" } : i)) };
}

/** Steps as they happened: by the computer's count where it has one, a thought before what followed from it. */
export function inOrder(steps: readonly Step[]): Step[] {
  return steps
    .map((step, i) => ({ step, i, ord: step.order ?? i, tie: step.kind === "thinking" ? 0 : 1 }))
    .sort((a, b) => a.ord - b.ord || a.tie - b.tie || a.i - b.i)
    .map((x) => x.step);
}

/** Drops successful plan updates once the turn shows a single live checklist at top. */
export function visibleSteps(steps: readonly Step[], hasPlan: boolean): Step[] {
  if (!hasPlan) return [...steps];
  return steps.filter((s) => !(s.plan && s.state !== "failed"));
}

export function summarizeThought(raw: string, fallback: string): string {
  for (const line of raw.split(/\r?\n/)) {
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
  return fallback;
}

export interface StepCounts {
  commands: number;
  reads: number;
  edits: number;
  searches: number;
  actions: number;
  thoughts: number;
  failed: number;
  totalDurationMs: number;
}

export function countSteps(steps: readonly Step[]): StepCounts {
  const counts: StepCounts = { commands: 0, reads: 0, edits: 0, searches: 0, actions: 0, thoughts: 0, failed: 0, totalDurationMs: 0 };
  for (const s of steps) {
    if (s.durationMs && s.durationMs > 0) counts.totalDurationMs += s.durationMs;
    if (s.kind === "thinking") {
      counts.thoughts++;
      continue;
    }
    if (s.state === "failed") counts.failed++;
    counts[BUCKETS[s.tool] ?? "actions"]++;
  }
  return counts;
}
