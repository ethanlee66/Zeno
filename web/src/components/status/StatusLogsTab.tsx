import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle, CheckCircle2, FileWarning, RefreshCw, Search, ShieldCheck, Terminal, WrapText,
} from "lucide-react";
import {
  fetchLogBundle, fetchLogEntries,
  type LogEntry, type LogLevelFilter, type LogReadResponse, type LogSourceMeta, type LogSourcesResponse,
} from "../../logsApi";
import { useT } from "../../i18n";
import { errMsg, formatShortTime, useCopyFeedback } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import { sleep } from "../ask/askModelHelpers";
import { Badge, Button, CopyIcon, Input, SegmentedControl, Select, Skeleton, Tooltip } from "../ui";

const LINE_LIMITS = [100, 300, 800] as const;
const QUERY_DEBOUNCE_MS = 300;

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

function rowToneClass(entry: LogEntry): string {
  if (entry.level === "error") return "zeno-terminal-row-error";
  if (entry.level === "warn") return "zeno-terminal-row-warn";
  return entry.hint ? "zeno-terminal-row-hint" : "zeno-terminal-row-info";
}

function pillToneClass(active: boolean, errors: number, warnings: number): string {
  if (active) return "border-stone-900 bg-stone-900 text-white";
  if (errors > 0) return "border-rose-200 bg-rose-50 text-rose-700 hover:bg-rose-100/80";
  if (warnings > 0) return "border-amber-200 bg-amber-50 text-amber-800 hover:bg-amber-100/80";
  return "border-stone-200 bg-white text-stone-600 hover:bg-stone-50";
}

interface LoadedLog { source: string; filterKey: string; data: LogReadResponse }

export interface StatusLogsTabProps {
  /** Owned by StatusPanel; null while unknown. */
  inventory: LogSourcesResponse | null;
  source: string;
  onSourceChange: (source: string) => void;
  onReloadInventory: () => void;
  onToast: ToastFn;
}

export function StatusLogsTab({
  inventory,
  source,
  onSourceChange,
  onReloadInventory,
  onToast,
}: StatusLogsTabProps) {
  const ts = useT().settings.status;
  const tl = ts.logs;

  const [level, setLevel] = useState<LogLevelFilter>("all");
  const [limit, setLimit] = useState<number>(300);
  const [queryInput, setQueryInput] = useState("");
  const [query, setQuery] = useState("");
  const [wrap, setWrap] = useState(true);
  const [refreshTick, setRefreshTick] = useState(0);

  const [loaded, setLoaded] = useState<LoadedLog | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [copyingBundle, setCopyingBundle] = useState(false);

  const copyLogs = useCopyFeedback(1500);
  const copyBundle = useCopyFeedback(1500);
  const scrollRef = useRef<HTMLDivElement>(null);
  const querySeq = useRef(0);

  useEffect(() => {
    const ctrl = new AbortController();
    const filterKey = JSON.stringify([source, level, limit, query]);
    setLoading(true);
    setError(null);
    fetchLogEntries({ source, limit, level, q: query || undefined }, ctrl.signal)
      .then((data) => {
        if (!ctrl.signal.aborted) setLoaded({ source, filterKey, data });
      })
      .catch((err) => {
        if (ctrl.signal.aborted) return;
        setError(errMsg(err, tl.loadFailed));
        // A failed refresh keeps its lines; lines of another filter would be mislabelled.
        setLoaded((cur) => (cur?.filterKey === filterKey ? cur : null));
      })
      .finally(() => {
        if (!ctrl.signal.aborted) setLoading(false);
      });
    return () => ctrl.abort();
  }, [source, limit, level, query, refreshTick, tl.loadFailed]);

  // Never show the previous source's lines under the new one.
  const logData = loaded?.source === source ? loaded.data : null;
  const entries = logData?.entries ?? [];
  const lineNoWidth = `${Math.max(3, ...entries.map((e) => String(e.line_no).length))}ch`;

  // Newest lines are at the bottom.
  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (el && logData) el.scrollTop = el.scrollHeight;
  }, [logData]);

  function applyQuery(value: string) {
    querySeq.current += 1;
    setQuery(value.trim());
  }

  async function handleQueryInput(value: string) {
    setQueryInput(value);
    const seq = ++querySeq.current;
    await sleep(QUERY_DEBOUNCE_MS);
    if (seq === querySeq.current) setQuery(value.trim());
  }

  function handleRefresh() {
    setRefreshTick((t) => t + 1);
    onReloadInventory();
  }

  const sortedSources = useMemo<LogSourceMeta[]>(() => {
    const list = inventory?.sources ?? [];
    return [...list].sort((a, b) => {
      if (a.error_count !== b.error_count) return b.error_count - a.error_count;
      if (a.exists !== b.exists) return a.exists ? -1 : 1;
      if (a.warn_count !== b.warn_count) return b.warn_count - a.warn_count;
      return 0;
    });
  }, [inventory]);

  const issueSources = useMemo(
    () => sortedSources.filter((s) => s.exists && (s.error_count > 0 || s.warn_count > 0)).slice(0, 4),
    [sortedSources],
  );

  const sourceOptions = useMemo(() => {
    if (!inventory) return Object.entries(tl.sourceNames).map(([value, label]) => ({ value, label }));
    const totalIssues = inventory.summary.total_errors + inventory.summary.total_warnings;
    const first = {
      value: "all_errors",
      label: totalIssues > 0
        ? `${tl.sourceNames.all_errors} · ${totalIssues}`
        : tl.sourceNames.all_errors,
    };
    const rest = sortedSources.map((s) => {
      const base = tl.sourceNames[s.id] ?? s.file;
      const tags: string[] = [];
      if (s.error_count > 0) tags.push(tl.errorsBadge(s.error_count));
      if (s.warn_count > 0) tags.push(tl.warnsBadge(s.warn_count));
      if (!s.exists) tags.push("—");
      else if (tags.length === 0 && s.size_bytes > 0) tags.push(formatBytes(s.size_bytes));
      return { value: s.id, label: tags.length > 0 ? `${base} (${tags.join(" · ")})` : base };
    });
    return [first, ...rest];
  }, [inventory, sortedSources, tl]);

  async function handleCopyBundle() {
    setCopyingBundle(true);
    try {
      const res = await fetchLogBundle();
      copyBundle.copy(res.markdown);
      onToast(tl.bundleCopied);
    } catch (err) {
      onToast(errMsg(err, tl.bundleFailed));
    } finally {
      setCopyingBundle(false);
    }
  }

  const totalErrors = inventory?.summary.total_errors ?? 0;
  const totalWarnings = inventory?.summary.total_warnings ?? 0;
  const counts = logData?.counts ?? { error: 0, warn: 0 };
  const warnPlusCount = counts.error + counts.warn;
  const plainText = entries.map((e) => (source === "all_errors" ? `[${e.source}] ${e.text}` : e.text)).join("\n");

  return (
    <div className="space-y-3.5">
      {/* Quick-jump issue pills */}
      <div className="flex flex-wrap items-center gap-1.5">
        <button
          type="button"
          onClick={() => onSourceChange("all_errors")}
          aria-pressed={source === "all_errors"}
          className={`inline-flex cursor-pointer items-center gap-1.5 rounded-full border px-2.5 py-1 text-xs font-medium transition ${
            pillToneClass(source === "all_errors", totalErrors, totalWarnings)
          }`}
        >
          {totalErrors > 0 ? (
            <AlertTriangle className="h-3 w-3" aria-hidden="true" />
          ) : (
            <CheckCircle2 className="h-3 w-3" aria-hidden="true" />
          )}
          <span>{tl.sourceNames.all_errors}</span>
          {(totalErrors > 0 || totalWarnings > 0) && (
            <span className="tabular-nums opacity-85">{totalErrors + totalWarnings}</span>
          )}
        </button>

        <button
          type="button"
          onClick={() => onSourceChange("events")}
          aria-pressed={source === "events"}
          className={`inline-flex cursor-pointer items-center gap-1.5 rounded-full border px-2.5 py-1 text-xs font-medium transition ${
            pillToneClass(source === "events", 0, 0)
          }`}
        >
          <span>events.log</span>
        </button>

        {issueSources.filter((s) => s.id !== "events").map((s) => {
          const activePill = source === s.id;
          return (
            <button
              key={s.id}
              type="button"
              onClick={() => onSourceChange(s.id)}
              aria-pressed={activePill}
              className={`inline-flex cursor-pointer items-center gap-1.5 rounded-full border px-2.5 py-1 text-xs font-medium transition ${
                pillToneClass(activePill, s.error_count, s.warn_count)
              }`}
            >
              <FileWarning className="h-3 w-3" aria-hidden="true" />
              <span className="font-mono">{s.file.replace(/^state\//, "")}</span>
              <span className="tabular-nums opacity-85">{s.error_count > 0 ? s.error_count : s.warn_count}</span>
            </button>
          );
        })}
      </div>

      {/* Filter Toolbar */}
      <div className="flex flex-wrap items-center gap-2">
        <div className="min-w-52 flex-1 sm:max-w-xs">
          <Select
            value={source}
            onValueChange={onSourceChange}
            options={sourceOptions}
            aria-label={tl.sourceAria}
          />
        </div>

        <SegmentedControl
          value={level}
          onChange={setLevel}
          options={[
            { value: "all", label: tl.levelAll, count: logData ? logData.total_lines : undefined },
            { value: "warn", label: tl.levelWarn, count: warnPlusCount > 0 ? warnPlusCount : undefined },
            { value: "error", label: tl.levelError, count: counts.error > 0 ? counts.error : undefined },
          ]}
        />

        <form onSubmit={(e) => { e.preventDefault(); applyQuery(queryInput); }} className="min-w-36 flex-1 sm:max-w-52">
          <Input
            size="sm"
            leftIcon={<Search className="h-3 w-3" />}
            clearable
            value={queryInput}
            onChange={(e) => void handleQueryInput(e.target.value)}
            onClear={() => {
              setQueryInput("");
              applyQuery("");
            }}
            placeholder={ts.logFilterPlaceholder}
            aria-label={ts.logFilterAria}
          />
        </form>

        <div className="w-28">
          <Select
            value={String(limit)}
            onValueChange={(v) => setLimit(Number(v) || 300)}
            options={LINE_LIMITS.map((n) => ({ value: String(n), label: tl.linesOption(n) }))}
            aria-label={tl.limitAria}
          />
        </div>

        <Tooltip content={tl.refresh}>
          <Button
            variant="secondary"
            size="icon-sm"
            aria-label={tl.refresh}
            disabled={loading}
            onClick={handleRefresh}
          >
            <RefreshCw className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} />
          </Button>
        </Tooltip>
      </div>

      {/* Error state */}
      {error && (
        <div className="flex items-center justify-between gap-2 rounded-xl border border-rose-200 bg-rose-50 px-3.5 py-2.5 text-xs text-rose-700">
          <span>{error}</span>
          <Button variant="ghost" size="xs" onClick={handleRefresh}>
            {tl.refresh}
          </Button>
        </div>
      )}

      {/* Terminal Log Console */}
      <section className="zeno-terminal overflow-hidden rounded-xl border">
        <div className="zeno-terminal-bar flex flex-wrap items-center justify-between gap-2 border-b px-3.5 py-2 text-xs">
          <div className="flex min-w-0 flex-wrap items-center gap-2">
            <span className="zeno-terminal-title inline-flex items-center gap-1.5 font-mono font-medium">
              <Terminal className="h-3.5 w-3.5 opacity-75" aria-hidden="true" />
              {logData?.file ?? inventory?.sources.find((s) => s.id === source)?.file ?? "state/*.log"}
            </span>
            {logData && logData.size_bytes > 0 && (
              <span className="tabular-nums opacity-75">{formatBytes(logData.size_bytes)}</span>
            )}
            {logData?.updated_at && (
              <span className="tabular-nums opacity-75">· {formatShortTime(logData.updated_at)}</span>
            )}
            {logData && (
              <span className="tabular-nums opacity-75">
                · {tl.matchedSummary(entries.length, logData.matched_lines, logData.total_lines)}
              </span>
            )}
            {logData?.truncated && (
              <Badge tone="neutral" className="opacity-85">{tl.truncatedNote}</Badge>
            )}
          </div>

          <div className="flex items-center gap-1">
            <button
              type="button"
              onClick={() => setWrap((w) => !w)}
              aria-pressed={wrap}
              className={`zeno-terminal-btn inline-flex cursor-pointer items-center gap-1 rounded px-2 py-1 transition ${
                wrap ? "zeno-terminal-btn-active" : ""
              }`}
            >
              <WrapText className="h-3 w-3" aria-hidden="true" />
              <span>{tl.wrap}</span>
            </button>

            <button
              type="button"
              disabled={entries.length === 0}
              onClick={() => copyLogs.copy(plainText)}
              className="zeno-terminal-btn inline-flex cursor-pointer items-center gap-1 rounded px-2 py-1 transition disabled:cursor-not-allowed disabled:opacity-40"
            >
              <CopyIcon copied={copyLogs.copied} className="h-3 w-3" checkClassName="text-emerald-400" />
              <span>{copyLogs.copied ? ts.copied : tl.copyLogs}</span>
            </button>

            <Tooltip content={tl.bundleHint}>
              <button
                type="button"
                disabled={copyingBundle}
                onClick={() => void handleCopyBundle()}
                className="zeno-terminal-btn inline-flex cursor-pointer items-center gap-1 rounded px-2 py-1 transition disabled:opacity-50"
              >
                <CopyIcon copied={copyBundle.copied} className="h-3 w-3" checkClassName="text-emerald-400" />
                <span>{copyBundle.copied ? ts.copied : tl.copyBundle}</span>
              </button>
            </Tooltip>
          </div>
        </div>

        <div ref={scrollRef} className="max-h-96 overflow-auto py-2 font-mono text-xs leading-relaxed">
          {!logData && error ? (
            <div className="px-4 py-10 text-center text-xs opacity-70">—</div>
          ) : !logData ? (
            <div className="space-y-2 px-4 py-3">
              <Skeleton className="h-4 w-4/5 bg-white/10" />
              <Skeleton className="h-4 w-3/5 bg-white/10" />
              <Skeleton className="h-4 w-5/6 bg-white/10" />
              <Skeleton className="h-4 w-2/3 bg-white/10" />
            </div>
          ) : !logData.exists ? (
            <div className="px-4 py-10 text-center text-xs opacity-70">{tl.fileMissing}</div>
          ) : entries.length === 0 ? (
            <div className="px-4 py-10 text-center text-xs opacity-70">
              {query
                ? ts.logNoMatch(query)
                : source === "all_errors" || level !== "all"
                  ? tl.noErrorsFound
                  : ts.noLogs}
            </div>
          ) : (
            <div className="min-w-0">
              {entries.map((entry, idx) => {
                return (
                  <div
                    key={`${entry.source}-${entry.line_no}-${idx}`}
                    className={`flex items-start gap-2.5 px-3 py-0.5 ${rowToneClass(entry)}`}
                  >
                    <span className="shrink-0 select-none text-right tabular-nums opacity-45" style={{ width: lineNoWidth }}>
                      {entry.line_no}
                    </span>
                    {source === "all_errors" && (
                      <span className="zeno-terminal-tag shrink-0 rounded px-1.5 py-0 text-2xs">
                        {entry.source}
                      </span>
                    )}
                    <span className={wrap ? "min-w-0 flex-1 whitespace-pre-wrap break-all" : "min-w-0 flex-1 whitespace-pre"}>
                      {entry.text}
                    </span>
                  </div>
                );
              })}
            </div>
          )}
        </div>

        <div className="zeno-terminal-bar flex flex-wrap items-center justify-between gap-2 border-t px-3.5 py-1.5 text-2xs opacity-80">
          <span className="inline-flex items-center gap-1.5">
            <ShieldCheck className="h-3 w-3 text-emerald-400" aria-hidden="true" />
            {tl.redactedHint}
          </span>
        </div>
      </section>
    </div>
  );
}
