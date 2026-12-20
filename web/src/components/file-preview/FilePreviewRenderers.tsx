import { useEffect, useMemo, useState, type WheelEvent } from "react";
import { FileWarning, ImageOff } from "lucide-react";
import { useT } from "../../i18n";
import type { FilePreviewSheet } from "../../types";
import { cn } from "../../utils/cn";
import { MarkdownBody } from "../MarkdownBody";
import { Button, Skeleton } from "../ui";

const CODE_INITIAL_LINES = 1500;
const CODE_STEP_LINES = 2000;

const NUMERIC_CELL_RE = /^[+-]?[$¥€£]?\s*\d[\d,]*(\.\d+)?\s*%?$/;

function isNumericCell(val: string): boolean {
  const trimmed = val.trim();
  return trimmed.length > 0 && trimmed.length <= 28 && NUMERIC_CELL_RE.test(trimmed);
}

export function TruncatedNotice({ text }: { text: string }) {
  return (
    <div className="border-b border-amber-200 bg-amber-50 px-4 py-2 text-xs text-amber-900">
      {text}
    </div>
  );
}

export function ImagePreviewView({
  url,
  name,
  zoom,
  rotation,
  onToggleZoom,
  onStepZoom,
}: {
  url: string;
  name: string;
  zoom: number | null;
  rotation: number;
  onToggleZoom: () => void;
  onStepZoom?: (dir: -1 | 1) => void;
}) {
  const fp = useT().todos.filePreview;
  const [failedUrl, setFailedUrl] = useState<string | null>(null);

  if (failedUrl === url) {
    return (
      <div className="flex h-full flex-col items-center justify-center gap-2.5 bg-shell px-6 text-center">
        <ImageOff className="h-9 w-9 text-ink-subtle" aria-hidden="true" />
        <p className="text-sm text-ink-secondary">{fp.imageLoadFailed}</p>
      </div>
    );
  }

  const isFit = zoom === null;
  const scale = zoom ?? 1;

  function handleWheel(e: WheelEvent<HTMLDivElement>) {
    if (!(e.ctrlKey || e.metaKey) || !onStepZoom) return;
    e.preventDefault();
    if (Math.abs(e.deltaY) < 2) return;
    onStepZoom(e.deltaY < 0 ? 1 : -1);
  }

  return (
    <div
      onWheel={handleWheel}
      className={cn(
        "flex h-full w-full bg-shell",
        isFit ? "items-center justify-center overflow-hidden p-5" : "overflow-auto p-6",
      )}
    >
      <button
        type="button"
        onDoubleClick={onToggleZoom}
        aria-label={name}
        className={cn(
          "group relative flex items-center justify-center rounded-lg focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none",
          isFit ? "max-h-full max-w-full cursor-zoom-in" : "m-auto cursor-zoom-out",
        )}
      >
        <img
          src={url}
          alt={name}
          onError={() => setFailedUrl(url)}
          style={
            rotation !== 0 || !isFit
              ? { transform: `rotate(${rotation}deg)${isFit ? "" : ` scale(${scale})`}` }
              : undefined
          }
          className={cn(
            "origin-center rounded-lg shadow-float-card transition-transform duration-150 ease-out select-none motion-reduce:transition-none",
            isFit ? "max-h-[calc(85dvh-8.5rem)] max-w-full object-contain" : "max-w-none",
          )}
        />
      </button>
    </div>
  );
}

export function PdfPreviewView({
  inlineUrl,
  name,
  mode,
  text,
  textLoading,
  truncated,
  reason,
}: {
  inlineUrl: string;
  name: string;
  mode: "original" | "text";
  text?: string;
  textLoading: boolean;
  truncated?: boolean;
  reason?: string;
}) {
  const fp = useT().todos.filePreview;

  if (mode === "original") {
    return (
      <iframe
        title={name}
        src={inlineUrl}
        className="h-full w-full border-0 bg-shell"
      />
    );
  }

  if (textLoading) {
    return (
      <div className="h-full bg-card">
        <div className="mx-auto max-w-3xl space-y-3 px-6 py-6">
          <Skeleton className="h-4 w-2/3" />
          <Skeleton className="h-3.5 w-full" />
          <Skeleton className="h-3.5 w-5/6" />
          <Skeleton className="h-3.5 w-3/4" />
        </div>
      </div>
    );
  }

  if (!text?.trim()) {
    const msg =
      reason === "pdf_open_failed"
        ? fp.pdfOpenFailed
        : reason === "pdf_unavailable"
          ? fp.pdfUnavailable
          : fp.pdfNoText;
    return (
      <div className="flex h-full flex-col items-center justify-center gap-2.5 bg-card px-6 text-center">
        <FileWarning className="h-8 w-8 text-ink-subtle" aria-hidden="true" />
        <p className="max-w-md text-sm leading-relaxed text-ink-secondary">{msg}</p>
      </div>
    );
  }

  return (
    <div className="h-full overflow-y-auto bg-card">
      {truncated && <TruncatedNotice text={fp.truncatedNote} />}
      <div className="mx-auto max-w-3xl px-6 py-6">
        <div className="text-sm leading-relaxed whitespace-pre-wrap break-words text-ink-primary">
          {text}
        </div>
      </div>
    </div>
  );
}

export function CodePreviewView({
  text,
  truncated,
}: {
  text: string;
  truncated?: boolean;
}) {
  const fp = useT().todos.filePreview;
  const lines = useMemo(() => (text ? text.split(/\r?\n/) : []), [text]);
  const [lineCap, setLineCap] = useState(CODE_INITIAL_LINES);

  useEffect(() => {
    setLineCap(CODE_INITIAL_LINES);
  }, [text]);

  if (!lines.length || (lines.length === 1 && !lines[0])) {
    return (
      <div className="flex h-full items-center justify-center bg-card px-6 text-sm text-ink-muted">
        {fp.emptyText}
      </div>
    );
  }

  const visibleLines = lines.length > lineCap ? lines.slice(0, lineCap) : lines;
  const remaining = lines.length - visibleLines.length;

  return (
    <div className="flex h-full flex-col overflow-hidden bg-subtle">
      {truncated && <TruncatedNotice text={fp.truncatedNote} />}
      <div className="min-h-0 flex-1 overflow-auto px-2 py-3">
        <table className="w-full border-collapse font-mono text-xs leading-relaxed">
          <tbody>
            {visibleLines.map((line, idx) => (
              <tr key={idx} className="hover:bg-pill">
                <td className="w-12 pr-3 pl-2 text-right align-top tabular-nums text-ink-subtle select-none">
                  {idx + 1}
                </td>
                <td className="pr-4 whitespace-pre text-ink-primary">{line || " "}</td>
              </tr>
            ))}
          </tbody>
        </table>
        {remaining > 0 && (
          <div className="flex flex-wrap items-center justify-center gap-2 border-t border-border-subtle px-4 pt-3 pb-1">
            <Button
              variant="secondary"
              size="xs"
              onClick={() => setLineCap((c) => Math.min(lines.length, c + CODE_STEP_LINES))}
            >
              {fp.showMoreLines(Math.min(remaining, CODE_STEP_LINES), visibleLines.length, lines.length)}
            </Button>
            {remaining > CODE_STEP_LINES && (
              <Button variant="ghost" size="xs" onClick={() => setLineCap(lines.length)}>
                {fp.showAllLines(lines.length)}
              </Button>
            )}
          </div>
        )}
      </div>
    </div>
  );
}

export function DocumentPreviewView({
  text,
  isMarkdown,
  mode,
  truncated,
}: {
  text: string;
  isMarkdown: boolean;
  mode: "rendered" | "source";
  truncated?: boolean;
}) {
  const fp = useT().todos.filePreview;

  if (!text.trim()) {
    return (
      <div className="flex h-full items-center justify-center bg-card px-6 text-sm text-ink-muted">
        {fp.emptyText}
      </div>
    );
  }

  if (isMarkdown && mode === "source") {
    return <CodePreviewView text={text} truncated={truncated} />;
  }

  return (
    <div className="h-full overflow-y-auto bg-card">
      {truncated && <TruncatedNotice text={fp.truncatedNote} />}
      <div className="mx-auto max-w-3xl px-6 py-6">
        {isMarkdown ? (
          <MarkdownBody markdown={text} className="text-sm leading-relaxed text-ink-primary" />
        ) : (
          <div className="text-sm leading-relaxed whitespace-pre-wrap break-words text-ink-primary">
            {text}
          </div>
        )}
      </div>
    </div>
  );
}

export function SpreadsheetPreviewView({
  sheets,
  rawText,
  mode,
  truncated,
}: {
  sheets: FilePreviewSheet[];
  rawText?: string;
  mode: "table" | "source";
  truncated?: boolean;
}) {
  const fp = useT().todos.filePreview;
  const [sheetIdx, setSheetIdx] = useState(0);
  const safeIdx = Math.min(sheetIdx, Math.max(0, sheets.length - 1));
  const active = sheets[safeIdx];

  if (mode === "source" && typeof rawText === "string") {
    return <CodePreviewView text={rawText} truncated={truncated} />;
  }

  if (!active || active.rows.length === 0) {
    return (
      <div className="flex h-full flex-col bg-card">
        {sheets.length > 1 && (
          <SheetTabs sheets={sheets} activeIndex={safeIdx} onSelect={setSheetIdx} />
        )}
        <div className="flex flex-1 items-center justify-center px-6 text-sm text-ink-muted">
          {fp.sheetEmpty}
        </div>
      </div>
    );
  }

  const colCount = active.rows.reduce((max, r) => Math.max(max, r.length), 0);
  const [headerRow, ...bodyRows] = active.rows;

  return (
    <div className="flex h-full flex-col overflow-hidden bg-card">
      {sheets.length > 1 && (
        <SheetTabs sheets={sheets} activeIndex={safeIdx} onSelect={setSheetIdx} />
      )}
      {active.truncated && (
        <TruncatedNotice text={fp.sheetTruncated(active.rows.length, active.total_rows)} />
      )}
      <div className="min-h-0 flex-1 overflow-auto overscroll-x-contain">
        <table className="min-w-full border-collapse text-left">
          <thead className="sticky top-0 z-10 bg-subtle">
            <tr className="border-b border-border-default">
              <th className="w-11 border-r border-border-subtle px-2.5 py-2 text-right font-mono text-xs font-normal tabular-nums text-ink-subtle">
                #
              </th>
              {Array.from({ length: colCount }).map((_, ci) => {
                const label = headerRow?.[ci] ?? "";
                const num = isNumericCell(label);
                return (
                  <th
                    key={ci}
                    className={cn(
                      "max-w-[320px] min-w-[96px] border-r border-border-subtle px-3 py-2 text-xs font-semibold text-ink-secondary last:border-r-0",
                      num ? "text-right tabular-nums" : "text-left",
                    )}
                  >
                    <span className="block truncate" title={label || undefined}>
                      {label || "—"}
                    </span>
                  </th>
                );
              })}
            </tr>
          </thead>
          <tbody className="divide-y divide-border-subtle">
            {bodyRows.map((row, ri) => (
              <tr key={ri} className="hover:bg-pill/60">
                <td className="border-r border-border-subtle bg-subtle px-2.5 py-1.5 text-right font-mono text-xs tabular-nums text-ink-subtle select-none">
                  {ri + 2}
                </td>
                {Array.from({ length: colCount }).map((_, ci) => {
                  const val = row[ci] ?? "";
                  const num = isNumericCell(val);
                  return (
                    <td
                      key={ci}
                      className={cn(
                        "max-w-[360px] border-r border-border-subtle px-3 py-1.5 align-top text-sm text-ink-primary last:border-r-0",
                        num ? "text-right whitespace-nowrap tabular-nums" : "text-left break-words",
                      )}
                    >
                      {val || <span className="text-ink-subtle">—</span>}
                    </td>
                  );
                })}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}

function SheetTabs({
  sheets,
  activeIndex,
  onSelect,
}: {
  sheets: FilePreviewSheet[];
  activeIndex: number;
  onSelect: (idx: number) => void;
}) {
  return (
    <div
      role="tablist"
      className="flex shrink-0 items-center gap-1 overflow-x-auto border-b border-border-subtle bg-subtle px-3 py-1.5"
    >
      {sheets.map((s, idx) => {
        const on = idx === activeIndex;
        return (
          <button
            key={`${s.name}-${idx}`}
            type="button"
            role="tab"
            aria-selected={on}
            onClick={() => onSelect(idx)}
            className={cn(
              "shrink-0 rounded-md px-2.5 py-1 text-xs font-medium transition focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none",
              on
                ? "bg-card text-ink-primary shadow-pill-active"
                : "text-ink-muted hover:bg-pill hover:text-ink-primary",
            )}
          >
            {s.name}
          </button>
        );
      })}
    </div>
  );
}
