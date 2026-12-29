import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useT } from "../../i18n";
import { errMsg } from "../../utils/common";
import { useWindowKeydown } from "../../utils/shortcuts";
import type { ToastFn } from "../../utils/useTodoActions";
import { stopRecording } from "../voice/useVoiceRecorder";
import type { AskMessage } from "./askModelHelpers";
import { copyImage, downloadImage, isShareable, renderShareImage, ShareTooLongError, type ShareCanvasProps } from "./ShareImage";

/** The reply `id` with the message it answers, the nearest one before it that `asks`. */
export function withQuestion(messages: AskMessage[], id: string, asks: (m: AskMessage) => boolean): string[] {
  const idx = messages.findIndex((m) => m.id === id);
  if (idx === -1) return [];
  const question = messages.slice(0, idx).filter(asks).at(-1);
  return question ? [question.id, id] : [id];
}

export interface ShareSelection {
  /** The picked messages; null while nothing is being shared. */
  selected: ReadonlySet<string> | null;
  count: number;
  allSelected: boolean;
  canSelectAll: boolean;
  exporting: "copy" | "download" | null;
  start: (ids: string[]) => void;
  toggle: (id: string) => void;
  toggleAll: () => void;
  cancel: () => void;
  run: (kind: "copy" | "download") => void;
}

/** Picking messages of a conversation and turning them into one image. */
export function useShareSelection({ messages, resetKey, domainShort, replies, onToast }: {
  /** In thread order. */
  messages: AskMessage[];
  /** Another conversation ends the selection. */
  resetKey: string | undefined;
  domainShort: ShareCanvasProps["domainShort"];
  replies?: ShareCanvasProps["replies"];
  onToast?: ToastFn;
}): ShareSelection {
  const t = useT().ask.shareBar;
  const [selected, setSelected] = useState<ReadonlySet<string> | null>(null);
  const [exporting, setExporting] = useState<ShareSelection["exporting"]>(null);

  /** The export under way; one that is no longer current leaves the selection alone. */
  const jobRef = useRef<object | null>(null);
  const cancel = useCallback(() => {
    jobRef.current = null;
    setSelected(null);
    setExporting(null);
  }, []);

  useEffect(cancel, [cancel, resetKey]);

  // Before anyone else: Esc would also close the page around the conversation.
  useWindowKeydown((e) => {
    if (!selected || e.key !== "Escape" || e.isComposing) return;
    e.preventDefault();
    e.stopPropagation();
    if (!exporting) cancel();
  }, true);

  const shareable = useMemo(() => messages.filter(isShareable), [messages]);
  const picked = useMemo(() => (selected ? shareable.filter((m) => selected.has(m.id)) : []), [shareable, selected]);
  const allSelected = shareable.length > 0 && picked.length === shareable.length;

  const start = useCallback((ids: string[]) => {
    if (!ids.length) return;
    // The message box is out of sight now: what was said so far still goes in it.
    stopRecording();
    setSelected(new Set(ids));
  }, []);
  const toggle = useCallback((id: string) => {
    setSelected((prev) => {
      if (!prev) return prev;
      const next = new Set(prev);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  }, []);

  const run = (kind: "copy" | "download") => {
    if (exporting || !picked.length) return;
    const job = {};
    jobRef.current = job;
    setExporting(kind);
    const blob = renderShareImage(picked, domainShort, replies);
    const done = kind === "copy" ? copyImage(blob) : blob.then((b) => { downloadImage(b); return "downloaded" as const; });
    void done
      .then((result) => {
        if (kind === "download") onToast?.(t.downloaded);
        else if (result === "copied") onToast?.(t.copiedImage);
        else onToast?.(t.clipboardFallback);
        if (jobRef.current === job) cancel();
      })
      .catch((err) => {
        onToast?.(err instanceof ShareTooLongError ? err.message : errMsg(err, t.failed), { tone: "error" });
        if (jobRef.current === job) setExporting(null);
      });
  };

  return {
    selected, count: picked.length, allSelected, canSelectAll: shareable.length > 0, exporting,
    start, toggle, toggleAll: () => setSelected(new Set(allSelected ? [] : shareable.map((m) => m.id))), cancel, run,
  };
}
