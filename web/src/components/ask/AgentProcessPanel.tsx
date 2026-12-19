import { useState } from "react";
import { AlertCircle, CheckCircle2 } from "lucide-react";
import type { ChatToolRecord } from "../../types";
import { tr, useT } from "../../i18n";
import { formatDuration } from "../../i18n/format";
import { bareToolName } from "../../legacy";
import LoadingState from "../beautiful-ui/LoadingState";
import ThinkingState from "../beautiful-ui/ThinkingState";
import ToolChips, { type ToolStep } from "../beautiful-ui/ToolChips";

// Tool name → step icon; labels come from the `ask.process.tools` dictionary.
const TOOL_ICON: Record<string, ToolStep["icon"]> = {
  get_todos: "read", add_todo: "write", complete_todo: "write", update_todo: "write",
  search_messages: "read", search_wechat: "read", get_message_context: "read",
  get_inbox: "read",
  get_artifacts: "read", attach_artifact: "write", list_domains: "read",
  status: "read", sync: "run", propose_task_session: "run", propose_task_group: "run", spawn_agent: "run",
  calendar_events: "read", draft_reply: "write", save_todo_draft: "write", propose_memory: "think",
  propose_skill: "think", search_history: "read", search_notes: "read", read_note: "read", save_note: "write", daily_triage: "run",
  read_file: "read", write_file: "write", edit_file: "write",
  run_command: "run", command_execution: "run", file_change: "write", search_web: "read", read_url_content: "read",
  grep_search: "read", find_by_name: "read", list_dir: "read",
  invoke_subagent: "think", update_steps: "think",
  read: "read", write: "write", edit: "write", multiedit: "write",
  bash: "run", websearch: "read", webfetch: "read",
  grep: "read", glob: "read", agent: "think", task: "think", todowrite: "think",
};

const resolveToolMeta = (name: string): { label: string; icon: ToolStep["icon"] } => {
  const bare = bareToolName(name), icon = TOOL_ICON[bare];
  return icon ? { label: tr().ask.process.tools[bare] ?? bare, icon } : { label: name, icon: "run" };
};
const argLabel = (tool: string, k: string) => {
  const t = tr().ask.process;
  return k === "to" && bareToolName(tool) === "draft_reply" ? t.recipient : t.args[k] ?? k;
};
const compactPath = (raw: string) => { const p = raw.split(/[\\/]/).filter(Boolean); return p.length > 2 && raw.length > 32 ? `…/${p.slice(-2).join("/")}` : raw; };
const strArg = (args: Record<string, unknown>, keys: string[]) => { for (const k of keys) if (typeof args[k] === "string" && args[k].trim()) return args[k].trim(); return null; };

const CHIP_RULES: Array<[string[], boolean, ((s: string) => string)?]> = [
  [["CommandLine", "command"], true], [["query", "Query"], false], [["pattern", "Pattern"], true], [["url", "Url"], true],
  [["Path", "path", "file_path", "TargetFile", "AbsolutePath", "DirectoryPath"], true, compactPath], [["Role", "role", "description"], false],
];
const FALLBACK_KEYS: Array<[string, boolean]> = [["repo", true], ["keyword", false], ["todo_id", true], ["id", true], ["domain", true]];

function chipForTool(tc: ChatToolRecord): { text: string; mono: boolean } {
  const args = tc.arguments;
  if (args) {
    for (const [keys, mono, fmt] of CHIP_RULES) { const v = strArg(args, keys); if (v) return { text: fmt ? fmt(v) : v, mono }; }
    if (typeof args.text === "string" && typeof args.to === "string" && args.to.trim()) return { text: tr().ask.process.chipTo(args.to.trim()), mono: false };
    if (typeof args.from === "string" && args.from.trim()) return { text: `${args.from.trim()}${typeof args.to === "string" && args.to.trim() ? ` → ${args.to.trim()}` : ""}`, mono: true };
    for (const [k, mono] of FALLBACK_KEYS) { const v = strArg(args, [k]); if (v) return { text: v, mono }; }
  }
  return { text: tc.summary?.trim() || "", mono: false };
}

const fmtArg = (v: unknown) => (typeof v === "string" || typeof v === "number" || typeof v === "boolean" ? String(v) : (() => { try { return JSON.stringify(v); } catch { return String(v); } })());

export interface AgentProcessPanelProps { toolCalls: ChatToolRecord[]; running: boolean; hasText: boolean; hasError: boolean; durationSeconds?: number; }

export function AgentProcessPanel({ toolCalls, running, hasText, hasError, durationSeconds }: AgentProcessPanelProps) {
  const t = useT().ask.process;
  const [manualOpen, setManualOpen] = useState<boolean | null>(null);
  const hasTools = toolCalls.length > 0;
  if (!running && !hasTools) return null;

  const runningTool = [...toolCalls].reverse().find((tc) => tc.status === "running");
  const title = running ? t.titleRunning : hasError ? t.titleError : t.titleDone;
  const summary = running
    ? runningTool ? (() => { const m = resolveToolMeta(runningTool.name), c = chipForTool(runningTool).text; return c ? `${m.label} · ${c}` : m.label; })() : hasText ? t.composing : t.thinking
    : [hasTools && t.toolsUsed(toolCalls.length), typeof durationSeconds === "number" && durationSeconds > 0 && t.took(formatDuration(durationSeconds))].filter(Boolean).join(" · ");
  const icon = running ? <LoadingState /> : hasError || toolCalls.some((t) => t.status === "error") ? <AlertCircle className="h-4 w-4 text-red" aria-hidden="true" /> : <CheckCircle2 className="h-4 w-4 text-green" aria-hidden="true" />;

  const steps: ToolStep[] = toolCalls.map((tc, idx) => {
    const meta = resolveToolMeta(tc.name), chip = chipForTool(tc);
    const entries = Object.entries(tc.arguments ?? {}).filter(([, v]) => v !== undefined && v !== null);
    return {
      id: tc.id || `${tc.name}-${idx}`, icon: meta.icon, label: meta.label, chip: chip.text, mono: chip.mono,
      status: tc.status, statusLabel: t.status[tc.status] ?? t.returned,
      detail: (
        <dl>
          {entries.map(([k, v]) => <div key={k}><dt>{argLabel(tc.name, k)}</dt><dd className="font-mono text-xs">{fmtArg(v)}</dd></div>)}
          <div><dt>{t.result}</dt><dd>{tc.summary || (t.resultFallback[tc.status] ?? t.completed)}</dd></div>
        </dl>
      ),
    };
  });

  return (
    <ThinkingState title={title} summary={summary} working={running} expanded={manualOpen ?? true} onOpenChange={setManualOpen} icon={icon} className="mb-1">
      {!hasTools && running && <p className="py-1 text-xs text-ink-3">{t.preparing}</p>}
      {hasTools && <ToolChips steps={steps} label={t.toolCalls(toolCalls.length)} defaultOpen={running} maxVisible={3} />}
    </ThinkingState>
  );
}
