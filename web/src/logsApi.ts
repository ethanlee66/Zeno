import { get, post } from "./api";

export type LogLevel = "info" | "warn" | "error";
export type LogLevelFilter = "all" | "warn" | "error";

export interface LogSourceMeta {
  id: string;
  file: string;
  stream: "out" | "err";
  daemon_key: string | null;
  exists: boolean;
  size_bytes: number;
  updated_at: string | null;
  error_count: number;
  warn_count: number;
}

export interface LogSourcesResponse {
  ok: boolean;
  sources: LogSourceMeta[];
  summary: {
    total_errors: number;
    total_warnings: number;
    window_days: number;
  };
}

export interface LogEntry {
  line_no: number;
  source: string;
  /** Set by the log writer; null for lines without a level (old logs, raw process output). */
  level: LogLevel | null;
  /** An unlevelled line that contains a failure word: highlighted, never counted. */
  hint: boolean;
  timestamp: string | null;
  text: string;
}

export interface LogReadResponse {
  ok: boolean;
  source: string;
  file: string;
  exists: boolean;
  size_bytes: number;
  updated_at: string | null;
  truncated: boolean;
  total_lines: number;
  matched_lines: number;
  counts: { error: number; warn: number };
  entries: LogEntry[];
}

export interface LogBundleResponse {
  ok: boolean;
  generated_at: string;
  filename: string;
  markdown: string;
}

export const fetchLogSources = (signal?: AbortSignal) =>
  get<LogSourcesResponse>("/api/logs/sources", undefined, "logs", signal);

export const fetchLogEntries = (
  params: { source: string; limit?: number; level?: LogLevelFilter; q?: string },
  signal?: AbortSignal,
) => get<LogReadResponse>("/api/logs/read", params, "logs", signal);

export const fetchLogBundle = () =>
  get<LogBundleResponse>("/api/logs/bundle", undefined, "logs");

export const restartDaemon = (name: "feishu-events" | "wecom-events") =>
  post<{ ok: boolean; error?: string; label?: string }>("/api/daemons/restart", { name }, "daemonRestart");
