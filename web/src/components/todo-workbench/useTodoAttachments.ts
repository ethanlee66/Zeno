import {
  useCallback, useEffect, useMemo, useRef, useState,
  type ClipboardEvent, type DragEvent,
} from "react";
import {
  fetchTodoAttachments, removeTodoAttachment, uploadTodoAttachment,
  type AttachmentPick, type TaskInputParam,
} from "../../api";
import { useT } from "../../i18n";
import type { AttachmentNote, DomainId, TaskInputRef } from "../../types";
import { errMsg } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import { isImageFileName, type TodoComposerAttachment } from "./TodoAttachmentStrip";

const MAX_TODO_UPLOAD_BYTES = 20 * 1024 * 1024;
export const MAX_TODO_ATTACHMENTS = 10;

function inputKey(ref: TaskInputRef): string {
  return `${ref.kind}:${ref.source_id ?? ""}:${ref.attachment_id ?? ref.path ?? ref.id ?? ref.name}`;
}

function toComposerAttachment(ref: TaskInputRef): TodoComposerAttachment {
  return {
    key: inputKey(ref),
    name: ref.name,
    size: ref.size,
    isImage: isImageFileName(ref.name),
    status: "ready",
    auto: Boolean(ref.auto),
    inputRef: ref,
  };
}

function revokePreview(url?: string) {
  if (url && url.startsWith("blob:")) {
    try { URL.revokeObjectURL(url); } catch { /* ignore */ }
  }
}

function toParam(r: TaskInputRef): TaskInputParam | null {
  if (r.kind === "source_attachment" && r.source_id && r.attachment_id) {
    return { kind: "source_attachment", source_id: r.source_id, attachment_id: r.attachment_id };
  }
  if (r.kind === "local_file" && r.path) return { path: r.path };
  if (r.kind === "chat_attachment" && r.session && r.id) return { session: r.session, id: r.id };
  return null;
}

export interface UseTodoAttachmentsArgs {
  domain: DomainId;
  todoId: string;
  proposalsLoaded: boolean;
  hasBoundSession: boolean;
  sending: boolean;
  onToast?: ToastFn;
}

export function useTodoAttachments({
  domain,
  todoId,
  proposalsLoaded,
  hasBoundSession,
  sending,
  onToast,
}: UseTodoAttachmentsArgs) {
  const tw = useT().todos.workbench;
  const [attachments, setAttachments] = useState<TodoComposerAttachment[]>([]);
  const attachmentsRef = useRef<TodoComposerAttachment[]>([]);
  const [notes, setNotes] = useState<AttachmentNote[]>([]);
  const [picks, setPicks] = useState<Record<string, string>>({});
  const [attachmentsTouched, setAttachmentsTouched] = useState(false);
  const [autoLoaded, setAutoLoaded] = useState(false);
  const [rechecking, setRechecking] = useState(false);
  const [dragging, setDragging] = useState(false);
  const dragDepthRef = useRef(0);
  const removedKeysRef = useRef<Set<string>>(new Set());
  const uploadCtrlsRef = useRef<Map<string, AbortController>>(new Map());
  const activeKeyRef = useRef(`${domain}::${todoId}`);

  const updateAttachments = useCallback((fn: (prev: TodoComposerAttachment[]) => TodoComposerAttachment[]) => {
    setAttachments((prev) => {
      const next = fn(prev);
      attachmentsRef.current = next;
      return next;
    });
  }, []);

  const clearAfterSend = useCallback(() => {
    for (const item of attachmentsRef.current) revokePreview(item.previewUrl);
    attachmentsRef.current = [];
    setAttachments([]);
    setNotes([]);
    setPicks({});
    setAttachmentsTouched(false);
  }, []);

  useEffect(() => {
    activeKeyRef.current = `${domain}::${todoId}`;
    for (const ctrl of uploadCtrlsRef.current.values()) ctrl.abort();
    uploadCtrlsRef.current.clear();
    for (const item of attachmentsRef.current) revokePreview(item.previewUrl);
    attachmentsRef.current = [];
    setAttachments([]);
    setNotes([]);
    setPicks({});
    setAttachmentsTouched(false);
    setAutoLoaded(false);
    setRechecking(false);
    setDragging(false);
    dragDepthRef.current = 0;
    removedKeysRef.current.clear();
  }, [domain, todoId]);

  useEffect(() => () => {
    for (const ctrl of uploadCtrlsRef.current.values()) ctrl.abort();
    for (const item of attachmentsRef.current) revokePreview(item.previewUrl);
  }, []);

  const syncTodoAttachments = useCallback(async (refresh: boolean) => {
    if (hasBoundSession) return;
    const scopeKey = `${domain}::${todoId}`;
    if (refresh) setRechecking(true);
    try {
      const res = await fetchTodoAttachments(domain, todoId, refresh);
      if (activeKeyRef.current !== scopeKey) return;
      setNotes(res.source_attachments ?? []);
      updateAttachments((prev) => {
        const uploading = prev.filter((p) => p.status === "uploading");
        const localUploads = prev.filter((p) => p.status === "ready" && !p.auto);
        const merged: TodoComposerAttachment[] = [...localUploads];
        for (const inp of res.inputs ?? []) {
          const k = inputKey(inp);
          if (removedKeysRef.current.has(k)) continue;
          if (!merged.some((m) => m.key === k)) merged.push(toComposerAttachment(inp));
        }
        return [...merged, ...uploading];
      });
      setAutoLoaded(true);
    } catch {
      // Non-blocking: composer stays usable even if attachment discovery fails.
    } finally {
      if (refresh && activeKeyRef.current === scopeKey) setRechecking(false);
    }
  }, [domain, todoId, hasBoundSession, updateAttachments]);

  useEffect(() => {
    if (!proposalsLoaded) return;
    if (hasBoundSession) {
      setNotes([]);
      setPicks({});
      setAutoLoaded(false);
      updateAttachments((prev) => {
        for (const item of prev) {
          if (item.auto) revokePreview(item.previewUrl);
        }
        return prev.filter((item) => !item.auto);
      });
      return;
    }
    void syncTodoAttachments(false);
  }, [domain, todoId, proposalsLoaded, hasBoundSession, syncTodoAttachments, updateAttachments]);

  const addFiles = useCallback((rawFiles: File[]) => {
    if (!rawFiles.length || sending) return;
    const scopeKey = `${domain}::${todoId}`;
    const availableSlots = Math.max(0, MAX_TODO_ATTACHMENTS - attachmentsRef.current.length);
    if (availableSlots <= 0) return;

    const accepted: Array<{ file: File; name: string; isImage: boolean; tempKey: string; previewUrl?: string }> = [];
    for (const file of rawFiles.slice(0, availableSlots)) {
      const fallbackExt = file.type.startsWith("image/") ? (file.type.split("/")[1]?.replace("jpeg", "jpg") || "png") : "bin";
      const rawName = (file.name || "").trim();
      const name = rawName && rawName !== "image.png" && rawName !== "blob"
        ? rawName
        : `screenshot-${new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19)}.${fallbackExt}`;
      if (file.size > MAX_TODO_UPLOAD_BYTES) {
        onToast?.(tw.fileTooLarge(name));
        continue;
      }
      const isImage = isImageFileName(name, file.type);
      const previewUrl = isImage ? URL.createObjectURL(file) : undefined;
      const tempKey = `uploading:${Date.now()}:${Math.random().toString(36).slice(2, 8)}`;
      accepted.push({ file, name, isImage, tempKey, previewUrl });
    }
    if (!accepted.length) return;

    setAttachmentsTouched(true);
    updateAttachments((prev) => [
      ...prev,
      ...accepted.map((a) => ({
        key: a.tempKey,
        name: a.name,
        size: a.file.size,
        isImage: a.isImage,
        status: "uploading" as const,
        auto: false,
        previewUrl: a.previewUrl,
        localFile: a.file,
      })),
    ]);

    for (const item of accepted) {
      const ctrl = new AbortController();
      uploadCtrlsRef.current.set(item.tempKey, ctrl);
      void uploadTodoAttachment(domain, todoId, item.name, item.file, ctrl.signal)
        .then((inp) => {
          if (ctrl.signal.aborted || activeKeyRef.current !== scopeKey) {
            revokePreview(item.previewUrl);
            return;
          }
          const finalKey = inputKey(inp);
          removedKeysRef.current.delete(finalKey);
          updateAttachments((prev) => {
            if (prev.some((p) => p.key === finalKey)) {
              revokePreview(item.previewUrl);
              return prev.filter((p) => p.key !== item.tempKey);
            }
            return prev.map((p) =>
              p.key === item.tempKey
                ? {
                    key: finalKey,
                    name: inp.name || item.name,
                    size: inp.size || item.file.size,
                    isImage: item.isImage || isImageFileName(inp.name),
                    status: "ready",
                    auto: false,
                    previewUrl: item.previewUrl,
                    inputRef: inp,
                  }
                : p,
            );
          });
        })
        .catch((err) => {
          revokePreview(item.previewUrl);
          if (ctrl.signal.aborted || activeKeyRef.current !== scopeKey) return;
          updateAttachments((prev) => prev.filter((p) => p.key !== item.tempKey));
          onToast?.(errMsg(err, tw.uploadFailed(item.name)));
        })
        .finally(() => {
          if (uploadCtrlsRef.current.get(item.tempKey) === ctrl) {
            uploadCtrlsRef.current.delete(item.tempKey);
          }
        });
    }
  }, [domain, todoId, sending, onToast, tw, updateAttachments]);

  const removeAttachment = useCallback((key: string) => {
    const ctrl = uploadCtrlsRef.current.get(key);
    if (ctrl) {
      ctrl.abort();
      uploadCtrlsRef.current.delete(key);
    }
    const existing = attachmentsRef.current.find((p) => p.key === key);
    if (existing?.inputRef?.source_kind === "upload" && existing.inputRef.attachment_id) {
      void removeTodoAttachment(domain, todoId, existing.inputRef.attachment_id).catch(() => {});
    }
    removedKeysRef.current.add(key);
    setAttachmentsTouched(true);
    updateAttachments((prev) => {
      const target = prev.find((p) => p.key === key);
      revokePreview(target?.previewUrl);
      return prev.filter((p) => p.key !== key);
    });
  }, [domain, todoId, updateAttachments]);

  const pickCandidate = useCallback((noteKey: string, aid: string) => {
    setPicks((prev) => ({ ...prev, [noteKey]: aid }));
  }, []);

  const handlePaste = useCallback((e: ClipboardEvent<HTMLTextAreaElement>) => {
    const files: File[] = [];
    for (const item of Array.from(e.clipboardData?.items ?? [])) {
      if (item.kind === "file") {
        const f = item.getAsFile();
        if (f) files.push(f);
      }
    }
    if (files.length > 0) {
      const plain = e.clipboardData?.getData("text/plain") ?? "";
      if (!plain.trim()) e.preventDefault();
      addFiles(files);
    }
  }, [addFiles]);

  const dragHandlers = useMemo(() => ({
    onDragEnter: (e: DragEvent<HTMLDivElement>) => {
      if (!e.dataTransfer?.types.includes("Files")) return;
      e.preventDefault();
      dragDepthRef.current += 1;
      setDragging(true);
    },
    onDragOver: (e: DragEvent<HTMLDivElement>) => {
      if (!e.dataTransfer?.types.includes("Files")) return;
      e.preventDefault();
    },
    onDragLeave: (e: DragEvent<HTMLDivElement>) => {
      if (!e.dataTransfer?.types.includes("Files")) return;
      e.preventDefault();
      dragDepthRef.current = Math.max(0, dragDepthRef.current - 1);
      if (dragDepthRef.current === 0) setDragging(false);
    },
    onDrop: (e: DragEvent<HTMLDivElement>) => {
      if (!e.dataTransfer?.files?.length) return;
      e.preventDefault();
      dragDepthRef.current = 0;
      setDragging(false);
      addFiles(Array.from(e.dataTransfer.files));
    },
  }), [addFiles]);

  const uploading = attachments.some((a) => a.status === "uploading");
  const readyAttachments = useMemo(
    () => attachments.filter((a) => a.status === "ready" && a.inputRef),
    [attachments],
  );
  const userUploadedAttachments = useMemo(
    () => readyAttachments.filter((a) => !a.auto),
    [readyAttachments],
  );

  const buildPayloadFields = useCallback(() => {
    const userParams = userUploadedAttachments
      .map((a) => toParam(a.inputRef!))
      .filter((x): x is TaskInputParam => x !== null);
    const allReadyParams = readyAttachments
      .map((a) => toParam(a.inputRef!))
      .filter((x): x is TaskInputParam => x !== null);

    const inputs: TaskInputParam[] | undefined = hasBoundSession
      ? (userParams.length > 0 ? userParams : undefined)
      : (autoLoaded && (attachmentsTouched || userParams.length > 0) ? allReadyParams : undefined);
    const extra_inputs: TaskInputParam[] | undefined =
      !hasBoundSession && !autoLoaded && userParams.length > 0 ? userParams : undefined;
    const attachment_picks: AttachmentPick[] = !hasBoundSession
      ? Object.entries(picks).filter(([, aid]) => Boolean(aid)).map(([key, attachment_id]) => ({ key, attachment_id }))
      : [];

    return {
      ...(inputs !== undefined ? { inputs } : {}),
      ...(extra_inputs !== undefined ? { extra_inputs } : {}),
      ...(attachment_picks.length > 0 ? { attachment_picks } : {}),
    };
  }, [hasBoundSession, autoLoaded, attachmentsTouched, userUploadedAttachments, readyAttachments, picks]);

  const restoreQueuedInputs = useCallback((rawInputs?: unknown[], fallbackNames?: string[]) => {
    if (!rawInputs?.length) return;
    const restored: TodoComposerAttachment[] = [];
    rawInputs.forEach((raw, idx) => {
      if (!raw || typeof raw !== "object") return;
      const obj = raw as Record<string, unknown>;
      const fallbackName = fallbackNames?.[idx] || "attachment";
      if (typeof obj.source_id === "string" && typeof obj.attachment_id === "string") {
        const ref: TaskInputRef = {
          kind: "source_attachment",
          source_id: obj.source_id,
          attachment_id: obj.attachment_id,
          source_kind: obj.source_id.startsWith("upload:") ? "upload" : undefined,
          name: fallbackName,
          size: 0,
        };
        restored.push(toComposerAttachment(ref));
      } else if (typeof obj.path === "string" && obj.path) {
        const name = obj.path.split(/[\\/]/).pop() || fallbackName;
        const ref: TaskInputRef = {
          kind: "local_file",
          path: obj.path,
          name,
          size: 0,
        };
        restored.push(toComposerAttachment(ref));
      } else if (typeof obj.session === "string" && typeof obj.id === "string") {
        const ref: TaskInputRef = {
          kind: "chat_attachment",
          session: obj.session,
          id: obj.id,
          name: fallbackName,
          size: 0,
        };
        restored.push(toComposerAttachment(ref));
      }
    });
    if (!restored.length) return;
    setAttachmentsTouched(true);
    updateAttachments((prev) => {
      const merged = [...prev];
      for (const item of restored) {
        removedKeysRef.current.delete(item.key);
        if (!merged.some((m) => m.key === item.key)) {
          merged.push({ ...item, auto: false });
        }
      }
      return merged;
    });
  }, [updateAttachments]);

  return {
    attachments,
    notes,
    picks,
    rechecking,
    dragging,
    uploading,
    hasUserUploads: userUploadedAttachments.length > 0,
    addFiles,
    removeAttachment,
    pickCandidate,
    recheckWechat: () => void syncTodoAttachments(true),
    handlePaste,
    dragHandlers,
    buildPayloadFields,
    clearAfterSend,
    restoreQueuedInputs,
  };
}
