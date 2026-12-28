import { tr } from "../i18n";
import { bareToolName } from "../legacy";
import type { SessionEventRecord } from "../sessionDetailTypes";
import { stripNextInput } from "./session/nextInput";

export type StepIconKind = "read" | "write" | "run" | "think";
export type StepStatus = "running" | "done" | "error";

export interface TimelineToolStep {
  kind: "tool";
  id: string;
  seq: number;
  name: string;
  label: string;
  icon: StepIconKind;
  chip: string;
  monoChip: boolean;
  subtitle: string;
  status: StepStatus;
  startedTs: string;
  durationMs?: number;
  arguments?: Record<string, unknown>;
  summary?: string;
}

export interface TimelineNoteItem {
  /** `steer`: a message the owner sent while the turn ran. */
  kind: "thinking" | "text" | "error" | "steer";
  id: string;
  seq: number;
  ts: string;
  text: string;
}

export type TimelineItem = TimelineToolStep | TimelineNoteItem;

export interface TurnGroup {
  turn: number;
  promptPreview?: string;
  items: TimelineItem[];
  toolTotal: number;
  toolDone: number;
  toolActive: number;
}

const TOOL_ICON: Record<string, StepIconKind> = {
  read_file: "read", read: "read", grep_search: "read", grep: "read", find_by_name: "read", glob: "read",
  list_dir: "read", search_web: "read", websearch: "read", read_url_content: "read", webfetch: "read",
  get_todos: "read", search_messages: "read", search_wechat: "read", get_message_context: "read",
  get_inbox: "read", get_artifacts: "read", list_domains: "read", status: "read", calendar_events: "read",
  search_history: "read", search_notes: "read", read_note: "read", get_setup: "read",
  write_file: "write", write: "write", edit_file: "write", edit: "write", multiedit: "write",
  file_change: "write", configure_domains: "write", configure_source: "write",
  add_todo: "write", complete_todo: "write", update_todo: "write", attach_artifact: "write",
  draft_reply: "write", save_todo_draft: "write", save_note: "write",
  run_command: "run", bash: "run", command_execution: "run", prepare_worktree: "run", test_source: "run",
  sync: "run", propose_task_session: "run", propose_task_group: "run",
  spawn_agent: "run", daily_triage: "run",
  invoke_subagent: "think", update_steps: "think", agent: "think", task: "think", todowrite: "think",
  propose_memory: "think", propose_skill: "think",
};

const CHIP_RULES: Array<[string[], boolean, ((s: string) => string)?]> = [
  [["CommandLine", "command"], true],
  [["Path", "path", "file_path", "TargetFile", "AbsolutePath", "DirectoryPath"], true, compactPath],
  [["pattern", "Pattern"], true],
  [["query", "Query"], false],
  [["url", "Url"], true],
  [["Role", "role", "description"], false],
];

export function compactPath(raw: string): string {
  const parts = raw.split(/[\\/]/).filter(Boolean);
  return parts.length > 2 && raw.length > 36 ? `…/${parts.slice(-2).join("/")}` : raw;
}

export function resolveToolMeta(name: string): { label: string; icon: StepIconKind } {
  const bare = bareToolName(name);
  const icon = TOOL_ICON[bare] ?? "run";
  const label = tr().ask.process.tools[bare] ?? bare;
  return { label, icon };
}

function pickArgChip(args?: Record<string, unknown>): { text: string; mono: boolean } {
  if (!args) return { text: "", mono: false };
  for (const [keys, mono, fmt] of CHIP_RULES) {
    for (const k of keys) {
      const val = args[k];
      if (typeof val === "string" && val.trim()) {
        const clean = val.trim();
        return { text: fmt ? fmt(clean) : clean, mono };
      }
    }
  }
  return { text: "", mono: false };
}

export function formatArgValue(v: unknown): string {
  if (typeof v === "string") return v;
  if (typeof v === "number" || typeof v === "boolean") return String(v);
  try {
    return JSON.stringify(v, null, 2);
  } catch {
    return String(v);
  }
}

/** T3-style readable clock duration: zh-CN "29 分 11 秒" / "14 秒", en "29m 11s" / "14s". */
export function formatElapsedClock(totalSeconds: number): string {
  const secs = Math.max(0, Math.floor(totalSeconds));
  const td = tr().verify.card.detail;
  const h = Math.floor(secs / 3600);
  const m = Math.floor((secs % 3600) / 60);
  const s = secs % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  if (h > 0) return td.clockHms(h, pad(m), pad(s));
  if (m > 0) return td.clockMs(m, pad(s));
  return td.clockS(s);
}

export function formatStepDuration(durationMs: number | undefined, startedTs: string, running: boolean, nowMs: number): string {
  if (typeof durationMs === "number" && durationMs >= 0) {
    if (durationMs < 1000) return `${Math.max(1, Math.round(durationMs))}ms`;
    return formatElapsedClock(Math.round(durationMs / 1000));
  }
  if (running) {
    const start = Date.parse(startedTs);
    if (!Number.isNaN(start)) {
      return formatElapsedClock(Math.max(0, Math.floor((nowMs - start) / 1000)));
    }
  }
  return "";
}

/** The events without the turns that were removed later; `events` is in `seq` order. */
export function dropRewound(events: SessionEventRecord[]): SessionEventRecord[] {
  if (!events.some((ev) => ev.kind === "rewind")) return events;
  let kept: SessionEventRecord[] = [];
  for (const ev of events) {
    const from = ev.from_turn;
    if (ev.kind !== "rewind") kept.push(ev);
    else if (from) kept = kept.filter((e) => Math.max(e.turn, 1) < from);
  }
  return kept;
}

/** Merges raw JSONL session events into turn groups with paired tool steps and narrative blocks. */
export function buildTurnGroups(events: SessionEventRecord[], sessionActive: boolean, sessionFailed = false): TurnGroup[] {
  const byTurn = new Map<number, TurnGroup>();
  const ensureTurn = (turnNum: number): TurnGroup => {
    const t = turnNum > 0 ? turnNum : 1;
    let g = byTurn.get(t);
    if (!g) {
      g = { turn: t, items: [], toolTotal: 0, toolDone: 0, toolActive: 0 };
      byTurn.set(t, g);
    }
    return g;
  };

  const stepIndex = new Map<string, TimelineToolStep>();

  for (const ev of events) {
    const group = ensureTurn(ev.turn);
    if (ev.kind === "turn_start") {
      if (ev.text?.trim() && !group.promptPreview) group.promptPreview = ev.text.trim();
      continue;
    }
    if (ev.kind === "turn_end") {
      const failed = ev.ok === false;
      for (const item of group.items) {
        if (item.kind === "tool" && item.status === "running") {
          item.status = failed ? "error" : "done";
        }
      }
      const errText = failed ? ev.text?.trim() : "";
      if (errText) {
        const last = group.items[group.items.length - 1];
        if (!(last && last.kind === "error" && last.text === errText)) {
          group.items.push({ kind: "error", id: `turn-error-${ev.seq}`, seq: ev.seq, ts: ev.ts, text: errText });
        }
      }
      continue;
    }
    if (ev.kind === "tool_start") {
      const id = ev.step_id || `seq-${ev.seq}`;
      const key = `${group.turn}:${id}`;
      const existing = stepIndex.get(key);
      const name = ev.name || existing?.name || "tool";
      const meta = resolveToolMeta(name);
      const args = ev.arguments ?? existing?.arguments;
      const chip = pickArgChip(args);
      if (existing) {
        existing.name = name;
        existing.label = meta.label;
        existing.icon = meta.icon;
        if (args) existing.arguments = args;
        if (chip.text) {
          existing.chip = chip.text;
          existing.monoChip = chip.mono;
          if (!existing.summary) existing.subtitle = chip.text;
        }
      } else {
        const step: TimelineToolStep = {
          kind: "tool",
          id,
          seq: ev.seq,
          name,
          label: meta.label,
          icon: meta.icon,
          chip: chip.text,
          monoChip: chip.mono,
          subtitle: chip.text,
          status: sessionActive ? "running" : sessionFailed ? "error" : "done",
          startedTs: ev.ts,
          arguments: args,
        };
        stepIndex.set(key, step);
        group.items.push(step);
      }
      continue;
    }
    if (ev.kind === "tool_done") {
      const id = ev.step_id || `seq-${ev.seq}`;
      const key = `${group.turn}:${id}`;
      const existing = stepIndex.get(key);
      const name = ev.name || existing?.name || "tool";
      const meta = resolveToolMeta(name);
      const args = ev.arguments ?? existing?.arguments;
      const chip = pickArgChip(args);
      const ok = ev.ok !== false;
      const summary = ev.summary?.trim() || existing?.summary;
      const firstLine = summary ? summary.split("\n").find((l) => l.trim())?.trim() ?? "" : "";
      if (existing) {
        existing.name = name;
        existing.label = meta.label;
        existing.icon = meta.icon;
        existing.status = ok ? "done" : "error";
        existing.durationMs = ev.duration_ms ?? existing.durationMs;
        if (args) existing.arguments = args;
        if (chip.text) {
          existing.chip = chip.text;
          existing.monoChip = chip.mono;
        }
        if (summary) existing.summary = summary;
        existing.subtitle = chip.text || firstLine || existing.subtitle;
      } else {
        const step: TimelineToolStep = {
          kind: "tool",
          id,
          seq: ev.seq,
          name,
          label: meta.label,
          icon: meta.icon,
          chip: chip.text,
          monoChip: chip.mono,
          subtitle: chip.text || firstLine,
          status: ok ? "done" : "error",
          startedTs: ev.ts,
          durationMs: ev.duration_ms,
          arguments: args,
          summary,
        };
        stepIndex.set(key, step);
        group.items.push(step);
      }
      continue;
    }
    if (ev.kind === "thinking" || ev.kind === "text" || ev.kind === "error" || ev.kind === "steer") {
      const text = ev.text?.trim();
      if (!text) continue;
      const prev = group.items[group.items.length - 1];
      // Merge consecutive chunks of the same narrative kind (e.g. streamed text deltas).
      if (prev && prev.kind === ev.kind && ev.kind !== "error" && ev.kind !== "steer") {
        prev.text = `${prev.text}\n${text}`;
      } else {
        group.items.push({ kind: ev.kind, id: `${ev.kind}-${ev.seq}`, seq: ev.seq, ts: ev.ts, text });
      }
    }
  }

  const groups = Array.from(byTurn.values()).sort((a, b) => a.turn - b.turn);
  for (const g of groups) {
    // After merging, because a block can span several events.
    g.items = g.items.filter((item) => {
      if (item.kind !== "text" && item.kind !== "thinking") return true;
      item.text = stripNextInput(item.text);
      return Boolean(item.text.trim());
    });
    let total = 0;
    let done = 0;
    let active = 0;
    for (const item of g.items) {
      if (item.kind === "tool") {
        total += 1;
        if (item.status === "running") active += 1;
        else done += 1;
      }
    }
    g.toolTotal = total;
    g.toolDone = done;
    g.toolActive = active;
  }
  return groups;
}

export function deriveElapsedSeconds(startedAt: string | undefined, updatedAt: string | undefined, isActive: boolean, nowMs: number, fallbackSec?: number): number {
  const start = startedAt ? Date.parse(startedAt) : Number.NaN;
  if (!Number.isNaN(start)) {
    const end = isActive ? nowMs : (updatedAt && !Number.isNaN(Date.parse(updatedAt)) ? Date.parse(updatedAt) : nowMs);
    return Math.max(0, Math.floor((end - start) / 1000));
  }
  return typeof fallbackSec === "number" && fallbackSec >= 0 ? Math.floor(fallbackSec) : 0;
}
