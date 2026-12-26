import { useCallback, useEffect, useMemo, useState } from "react";
import {
  ChevronLeft, ChevronRight, FileCode, File as FileIcon, FileJson,
  FileSpreadsheet, FileText, FileWarning, Image as ImageIcon,
  Presentation, RotateCw, X, ZoomIn, ZoomOut, type LucideIcon,
} from "lucide-react";
import { buildFileRawUrl, fetchFilePreview } from "../../api";
import { useT } from "../../i18n";
import type { FilePreviewResponse } from "../../types";
import { cn } from "../../utils/cn";
import { errMsg, useCopyFeedback } from "../../utils/common";
import { filePreviewBus, type FilePreviewItem } from "../../utils/filePreviewBus";
import { hasTextSelection, isEditableTarget } from "../../utils/shortcuts";
import { extOf } from "../ask/chatAttachments";
import {
  Button, CopyIcon, Dialog, DialogContent, DialogDescription,
  DialogTitle, SegmentedControl, Skeleton, Tooltip,
} from "../ui";
import {
  CodePreviewView, DocumentPreviewView, ImagePreviewView,
  PdfPreviewView, SpreadsheetPreviewView,
} from "./FilePreviewRenderers";

const SHEET_EXTS = new Set(["xlsx", "csv", "tsv"]);
const DOC_EXTS = new Set(["pdf", "docx", "txt", "md", "markdown", "log"]);
const DATA_EXTS = new Set(["json", "yaml", "yml", "toml", "xml", "ini"]);
const IMAGE_EXTS = new Set(["png", "jpg", "jpeg", "gif", "webp", "bmp", "heic", "heif"]);
const ZOOM_STEPS = [0.5, 0.75, 1, 1.25, 1.5, 2, 3];

function formatBytesSpaced(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(bytes < 10 * 1024 ? 1 : 0)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function iconForFile(name: string, isImage?: boolean): LucideIcon {
  if (isImage) return ImageIcon;
  const ext = extOf(name);
  if (IMAGE_EXTS.has(ext)) return ImageIcon;
  if (SHEET_EXTS.has(ext)) return FileSpreadsheet;
  if (ext === "pptx") return Presentation;
  if (DOC_EXTS.has(ext)) return FileText;
  if (DATA_EXTS.has(ext)) return FileJson;
  return ext ? FileCode : FileIcon;
}

type LoadState =
  | { status: "loading" }
  | { status: "uploading" }
  | { status: "ready"; data: FilePreviewResponse }
  | { status: "error"; message: string };

export function FilePreviewDialog({ onOpenChange }: { onOpenChange?: (open: boolean) => void }) {
  const fp = useT().todos.filePreview;
  const [items, setItems] = useState<FilePreviewItem[]>([]);
  const [index, setIndex] = useState(0);
  const [open, setOpen] = useState(false);

  const [loadState, setLoadState] = useState<LoadState>({ status: "loading" });
  const [zoom, setZoom] = useState<number | null>(null);
  const [rotation, setRotation] = useState(0);
  const [pdfMode, setPdfMode] = useState<"original" | "text">("original");
  const [pdfText, setPdfText] = useState<{ loading: boolean; text?: string; truncated?: boolean; reason?: string }>({
    loading: false,
  });
  const [mdMode, setMdMode] = useState<"rendered" | "source">("rendered");
  const [sheetMode, setSheetMode] = useState<"table" | "source">("table");
  const copy = useCopyFeedback(1500);

  const updateOpen = useCallback((next: boolean) => {
    setOpen(next);
    onOpenChange?.(next);
  }, [onOpenChange]);

  useEffect(() => {
    const initial = filePreviewBus.consumePending();
    if (initial) {
      setItems(initial.items);
      setIndex(initial.index);
      updateOpen(true);
    }
    return filePreviewBus.subscribe((payload) => {
      filePreviewBus.consumePending();
      setItems(payload.items);
      setIndex(payload.index);
      updateOpen(true);
    });
  }, [updateOpen]);

  const activeItem = items[index] ?? null;
  const target = activeItem?.target;

  useEffect(() => {
    setZoom(null);
    setRotation(0);
    setPdfMode("original");
    setPdfText({ loading: false });
    setMdMode("rendered");
    setSheetMode("table");
  }, [activeItem?.key]);

  useEffect(() => {
    if (!open || !activeItem) return;
    if (!target) {
      if (activeItem.localPreviewUrl) {
        setLoadState({
          status: "ready",
          data: {
            ok: true,
            name: activeItem.name,
            ext: extOf(activeItem.name),
            size: activeItem.size,
            viewer: "image",
          },
        });
        return;
      }
      if (activeItem.localFile) {
        let cancelled = false;
        const ext = extOf(activeItem.name);
        if (DOC_EXTS.has(ext) || DATA_EXTS.has(ext) || ext === "csv" || ext === "tsv") {
          setLoadState({ status: "loading" });
          void activeItem.localFile.text().then((txt) => {
            if (cancelled) return;
            setLoadState({
              status: "ready",
              data: {
                ok: true,
                name: activeItem.name,
                ext,
                size: activeItem.size,
                viewer: ext === "md" || ext === "markdown" ? "markdown" : "code",
                text: txt.slice(0, 200_000),
                truncated: txt.length > 200_000,
              },
            });
          }).catch(() => {
            if (!cancelled) setLoadState({ status: "uploading" });
          });
          return () => { cancelled = true; };
        }
      }
      setLoadState({ status: "uploading" });
      return;
    }

    const ctrl = new AbortController();
    setLoadState({ status: "loading" });
    void fetchFilePreview(target, false, ctrl.signal)
      .then((res) => {
        if (ctrl.signal.aborted) return;
        setLoadState({ status: "ready", data: res });
      })
      .catch((err) => {
        if (ctrl.signal.aborted) return;
        setLoadState({ status: "error", message: errMsg(err, fp.loadFailed) });
      });
    return () => ctrl.abort();
  }, [open, activeItem, target, fp.loadFailed]);

  useEffect(() => {
    if (!open || pdfMode !== "text" || !target) return;
    if (loadState.status !== "ready" || loadState.data.viewer !== "pdf") return;
    if (pdfText.text !== undefined || pdfText.reason !== undefined) return;
    const ctrl = new AbortController();
    setPdfText({ loading: true });
    void fetchFilePreview(target, true, ctrl.signal)
      .then((res) => {
        if (ctrl.signal.aborted) return;
        setPdfText({
          loading: false,
          text: res.text ?? "",
          truncated: res.truncated,
          reason: res.reason,
        });
      })
      .catch((err) => {
        if (ctrl.signal.aborted) return;
        setPdfText({ loading: false, text: "", reason: errMsg(err, fp.loadFailed) });
      });
    return () => ctrl.abort();
  }, [open, pdfMode, target, loadState, pdfText.text, pdfText.reason, fp.loadFailed]);

  useEffect(() => {
    if (!open || items.length <= 1) return;
    function onKeyDown(e: KeyboardEvent) {
      if (e.defaultPrevented || e.metaKey || e.ctrlKey || e.altKey || e.shiftKey) return;
      if (isEditableTarget(e.target) || hasTextSelection()) return;
      if (e.key === "ArrowLeft") {
        e.preventDefault();
        setIndex((i) => (i > 0 ? i - 1 : items.length - 1));
      } else if (e.key === "ArrowRight") {
        e.preventDefault();
        setIndex((i) => (i < items.length - 1 ? i + 1 : 0));
      }
    }
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, items.length]);

  const inlineUrl = useMemo(
    () => (target ? buildFileRawUrl(target, true) : activeItem?.localPreviewUrl ?? ""),
    [target, activeItem?.localPreviewUrl],
  );

  const previewData = loadState.status === "ready" ? loadState.data : null;
  const viewer = previewData?.viewer;

  const copyableText = useMemo(() => {
    if (!previewData) return "";
    if (viewer === "pdf" && pdfMode === "text") return pdfText.text ?? "";
    if (viewer === "markdown" || viewer === "document" || viewer === "code") return previewData.text ?? "";
    if (viewer === "spreadsheet" && sheetMode === "source") return previewData.text ?? "";
    return "";
  }, [previewData, viewer, pdfMode, pdfText.text, sheetMode]);

  const adjustZoom = useCallback((dir: -1 | 1) => {
    setZoom((prev) => {
      const cur = prev ?? 1;
      if (dir > 0) {
        return ZOOM_STEPS.find((s) => s > cur + 0.01) ?? ZOOM_STEPS[ZOOM_STEPS.length - 1];
      }
      return [...ZOOM_STEPS].reverse().find((s) => s < cur - 0.01) ?? ZOOM_STEPS[0];
    });
  }, []);

  const isImgLike = Boolean(activeItem?.isImage || viewer === "image");
  const TitleIcon = activeItem ? iconForFile(activeItem.name, isImgLike) : FileIcon;
  const sizeLabel = activeItem && activeItem.size > 0 ? formatBytesSpaced(activeItem.size) : "";
  const metaParts = [
    sizeLabel,
    activeItem?.badge ?? "",
    items.length > 1 ? fp.counter(index + 1, items.length) : "",
  ].filter(Boolean);

  return (
    <Dialog open={open} onOpenChange={updateOpen}>
      {activeItem && (
        <DialogContent
          overlayClassName="z-[70]"
          aria-label={fp.dialogAria(activeItem.name)}
          className={cn(
            "z-[70] flex flex-col bg-card p-0",
            isImgLike
              ? "h-[min(84dvh,780px)] w-[calc(100vw-2.5rem)] max-w-4xl"
              : "h-[min(86dvh,840px)] w-[calc(100vw-2.5rem)] max-w-5xl",
          )}
        >
          <DialogDescription className="sr-only">{fp.dialogAria(activeItem.name)}</DialogDescription>

          {/* Solid opaque header bar */}
          <header className="flex h-12 shrink-0 items-center justify-between gap-3 border-b border-border-subtle bg-card px-4">
            <div className="flex min-w-0 flex-1 items-center gap-2.5">
              <span className="flex size-7 shrink-0 items-center justify-center rounded-lg bg-pill text-ink-secondary">
                <TitleIcon className="h-3.5 w-3.5" aria-hidden="true" />
              </span>
              <DialogTitle
                className="min-w-0 truncate text-base font-semibold text-ink-primary"
                title={activeItem.name}
              >
                {activeItem.name}
              </DialogTitle>
              {metaParts.length > 0 && (
                <span className="hidden shrink-0 text-xs tabular-nums text-ink-muted sm:inline">
                  {metaParts.join(" · ")}
                </span>
              )}
            </div>

            <div className="flex shrink-0 items-center gap-1.5">
              {viewer === "image" && (
                <div className="flex items-center gap-0.5 rounded-lg bg-pill p-0.5">
                  <Tooltip content={fp.zoomOut}>
                    <button
                      type="button"
                      aria-label={fp.zoomOut}
                      onClick={() => adjustZoom(-1)}
                      className="inline-flex size-6 items-center justify-center rounded-md text-ink-secondary transition hover:bg-card hover:text-ink-primary focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
                    >
                      <ZoomOut className="h-3.5 w-3.5" aria-hidden="true" />
                    </button>
                  </Tooltip>
                  <Tooltip content={fp.zoomFit}>
                    <button
                      type="button"
                      onClick={() => setZoom((z) => (z === null ? 1 : null))}
                      aria-label={fp.zoomFit}
                      className="inline-flex h-6 min-w-11 items-center justify-center rounded-md px-1.5 text-xs font-medium tabular-nums text-ink-secondary transition hover:bg-card hover:text-ink-primary focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
                    >
                      {zoom === null ? fp.zoomFitShort : `${Math.round(zoom * 100)}%`}
                    </button>
                  </Tooltip>
                  <Tooltip content={fp.zoomIn}>
                    <button
                      type="button"
                      aria-label={fp.zoomIn}
                      onClick={() => adjustZoom(1)}
                      className="inline-flex size-6 items-center justify-center rounded-md text-ink-secondary transition hover:bg-card hover:text-ink-primary focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
                    >
                      <ZoomIn className="h-3.5 w-3.5" aria-hidden="true" />
                    </button>
                  </Tooltip>
                  <Tooltip content={fp.rotate}>
                    <button
                      type="button"
                      aria-label={fp.rotate}
                      onClick={() => setRotation((r) => (r + 90) % 360)}
                      className="inline-flex size-6 items-center justify-center rounded-md text-ink-secondary transition hover:bg-card hover:text-ink-primary focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
                    >
                      <RotateCw className="h-3.5 w-3.5" aria-hidden="true" />
                    </button>
                  </Tooltip>
                </div>
              )}

              {viewer === "pdf" && previewData?.can_extract_text && (
                <SegmentedControl
                  size="sm"
                  value={pdfMode}
                  onChange={setPdfMode}
                  options={[
                    { value: "original", label: fp.viewOriginal },
                    { value: "text", label: fp.viewText },
                  ]}
                />
              )}

              {viewer === "markdown" && previewData?.subkind === "markdown" && (
                <SegmentedControl
                  size="sm"
                  value={mdMode}
                  onChange={setMdMode}
                  options={[
                    { value: "rendered", label: fp.viewRendered },
                    { value: "source", label: fp.viewSource },
                  ]}
                />
              )}

              {viewer === "spreadsheet" && typeof previewData?.text === "string" && (
                <SegmentedControl
                  size="sm"
                  value={sheetMode}
                  onChange={setSheetMode}
                  options={[
                    { value: "table", label: fp.viewTable },
                    { value: "source", label: fp.viewSource },
                  ]}
                />
              )}

              {copyableText && (
                <Tooltip content={copy.copied ? fp.copiedText : fp.copyText}>
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    aria-label={fp.copyText}
                    onClick={() => copy.copy(copyableText)}
                  >
                    <CopyIcon copied={copy.copied} className="h-3.5 w-3.5" />
                  </Button>
                </Tooltip>
              )}

              <Tooltip content={fp.closeAria} shortcut="Esc">
                <Button
                  variant="ghost"
                  size="icon-sm"
                  aria-label={fp.closeAria}
                  onClick={() => updateOpen(false)}
                >
                  <X className="h-4 w-4" aria-hidden="true" />
                </Button>
              </Tooltip>
            </div>
          </header>

          {/* Solid opaque main preview body */}
          <div className="relative min-h-0 flex-1 overflow-hidden bg-card">
            {loadState.status === "loading" && (
              <div className="mx-auto max-w-3xl space-y-3 px-6 py-8">
                <Skeleton className="h-4 w-1/3" />
                <Skeleton className="h-3.5 w-full" />
                <Skeleton className="h-3.5 w-5/6" />
                <Skeleton className="h-3.5 w-2/3" />
              </div>
            )}

            {loadState.status === "uploading" && (
              <div className="flex h-full flex-col items-center justify-center gap-2 bg-card px-6 text-center">
                <FileText className="h-8 w-8 text-ink-subtle" aria-hidden="true" />
                <p className="max-w-md text-sm text-ink-secondary">{fp.uploadingHint}</p>
              </div>
            )}

            {loadState.status === "error" && (
              <div className="flex h-full flex-col items-center justify-center gap-2.5 bg-card px-6 text-center">
                <FileWarning className="h-8 w-8 text-rose-500" aria-hidden="true" />
                <p className="max-w-md text-sm text-ink-secondary">{loadState.message}</p>
              </div>
            )}

            {previewData && viewer === "image" && inlineUrl && (
              <ImagePreviewView
                url={inlineUrl}
                name={activeItem.name}
                zoom={zoom}
                rotation={rotation}
                onToggleZoom={() => setZoom((z) => (z === null ? 1 : null))}
                onStepZoom={adjustZoom}
              />
            )}

            {previewData && viewer === "pdf" && inlineUrl && (
              <PdfPreviewView
                inlineUrl={inlineUrl}
                name={activeItem.name}
                mode={pdfMode}
                text={pdfText.text}
                textLoading={pdfText.loading}
                truncated={pdfText.truncated}
                reason={pdfText.reason}
              />
            )}

            {previewData && viewer === "spreadsheet" && (
              <SpreadsheetPreviewView
                sheets={previewData.sheets ?? []}
                rawText={previewData.text}
                mode={sheetMode}
                truncated={previewData.truncated}
              />
            )}

            {previewData && (viewer === "markdown" || viewer === "document") && (
              <DocumentPreviewView
                text={previewData.text ?? ""}
                isMarkdown={viewer === "markdown"}
                mode={mdMode}
                truncated={previewData.truncated}
              />
            )}

            {previewData && viewer === "code" && (
              <CodePreviewView
                text={previewData.text ?? ""}
                truncated={previewData.truncated}
              />
            )}

            {previewData && viewer === "unsupported" && (
              <div className="flex h-full flex-col items-center justify-center gap-2.5 bg-card px-6 text-center">
                <FileWarning className="h-8 w-8 text-ink-subtle" aria-hidden="true" />
                <div className="max-w-md space-y-1">
                  <p className="text-sm font-medium text-ink-primary">{fp.unsupportedTitle}</p>
                  <p className="text-xs leading-relaxed text-ink-muted">
                    {previewData.reason === "legacy_office"
                      ? fp.reasonLegacyOffice
                      : previewData.reason === "corrupt_office"
                        ? fp.reasonCorruptOffice
                        : fp.reasonBinary}
                  </p>
                </div>
              </div>
            )}
          </div>

          {/* Solid multi-file switcher strip */}
          {items.length > 1 && (
            <footer className="flex shrink-0 items-center justify-between gap-2 border-t border-border-subtle bg-subtle px-3 py-2">
              <Tooltip content={fp.prevAria}>
                <Button
                  variant="ghost"
                  size="icon-sm"
                  aria-label={fp.prevAria}
                  onClick={() => setIndex((i) => (i > 0 ? i - 1 : items.length - 1))}
                >
                  <ChevronLeft className="h-4 w-4" aria-hidden="true" />
                </Button>
              </Tooltip>

              <div role="tablist" className="flex min-w-0 flex-1 items-center gap-1.5 overflow-x-auto py-0.5">
                {items.map((it, idx) => {
                  const active = idx === index;
                  const ItemIcon = iconForFile(it.name, it.isImage);
                  return (
                    <button
                      key={it.key}
                      type="button"
                      role="tab"
                      aria-selected={active}
                      onClick={() => setIndex(idx)}
                      className={cn(
                        "inline-flex max-w-[200px] shrink-0 items-center gap-1.5 rounded-lg px-2.5 py-1 text-xs transition focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none",
                        active
                          ? "bg-card font-medium text-ink-primary shadow-pill-active"
                          : "text-ink-muted hover:bg-pill hover:text-ink-primary",
                      )}
                    >
                      {it.localPreviewUrl ? (
                        <img src={it.localPreviewUrl} alt="" aria-hidden="true" className="size-4 shrink-0 rounded object-cover" />
                      ) : (
                        <ItemIcon className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                      )}
                      <span className="truncate" title={it.name}>{it.name}</span>
                    </button>
                  );
                })}
              </div>

              <Tooltip content={fp.nextAria}>
                <Button
                  variant="ghost"
                  size="icon-sm"
                  aria-label={fp.nextAria}
                  onClick={() => setIndex((i) => (i < items.length - 1 ? i + 1 : 0))}
                >
                  <ChevronRight className="h-4 w-4" aria-hidden="true" />
                </Button>
              </Tooltip>
            </footer>
          )}
        </DialogContent>
      )}
    </Dialog>
  );
}
