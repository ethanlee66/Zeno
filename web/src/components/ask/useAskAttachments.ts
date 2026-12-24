import { useCallback, useEffect, useRef, useState } from "react";
import { uploadChatAttachment } from "../../api";
import { tr } from "../../i18n";
import { errMsg } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import { MAIN_SESSION_ID, askCtlText } from "./askModelHelpers";
import {
  CHAT_IMAGE_MIMES, admitAttachments, attachmentUrl, checkAttachmentFile, isReadyAttachment, joinDraftText,
  type ComposerAttachment, type ReadyAttachment,
} from "./chatAttachments";
import { ChatImageError, prepareChatImage } from "./chatImages";

export function useAskAttachments({
  sessionIdRef, setInput, onToast,
}: {
  sessionIdRef: React.MutableRefObject<string | undefined>;
  setInput: React.Dispatch<React.SetStateAction<string>>;
  onToast: ToastFn;
}) {
  const [attachments, setAttachments] = useState<ComposerAttachment[]>([]);
  const attachmentsRef = useRef<ComposerAttachment[]>([]);
  attachmentsRef.current = attachments;
  const attachSeqRef = useRef(1);
  const uploadCtrlsRef = useRef(new Map<string, AbortController>());
  const ownedUrlsRef = useRef(new Set<string>());

  const makeUrl = (blob: Blob) => { const url = URL.createObjectURL(blob); ownedUrlsRef.current.add(url); return url; };
  const revokeUrl = (url: string | undefined) => { if (url && ownedUrlsRef.current.delete(url)) URL.revokeObjectURL(url); };

  const abortAllUploads = useCallback(() => {
    for (const c of uploadCtrlsRef.current.values()) c.abort();
    uploadCtrlsRef.current.clear();
  }, []);

  useEffect(() => () => { abortAllUploads(); }, [abortAllUploads]);
  useEffect(() => () => {
    for (const url of ownedUrlsRef.current) URL.revokeObjectURL(url);
    ownedUrlsRef.current.clear();
  }, []);

  const updateAttachments = useCallback((fn: (list: ComposerAttachment[]) => ComposerAttachment[]) => {
    attachmentsRef.current = fn(attachmentsRef.current);
    setAttachments(fn);
  }, []);

  const uploadOne = useCallback(async (key: string, file: File, prepare: boolean, targetSid: string) => {
    const ctrl = new AbortController();
    uploadCtrlsRef.current.set(key, ctrl);
    const alive = () => !ctrl.signal.aborted && sessionIdRef.current === targetSid && attachmentsRef.current.some((a) => a.key === key);
    let name = file.name || tr().ask.attach.file;
    try {
      let blob: Blob = file;
      if (prepare) {
        const img = await prepareChatImage(file);
        if (!alive()) return;
        blob = img.blob; name = img.name;
        updateAttachments((list) => list.map((a) => (a.key === key ? { ...a, name, size: img.size, status: "uploading" } : a)));
      }
      const meta = await uploadChatAttachment(targetSid, name, blob, ctrl.signal);
      if (!alive()) return;
      const localUrl = attachmentsRef.current.find((a) => a.key === key)?.previewUrl;
      const previewUrl = meta.kind === "image" ? attachmentUrl(targetSid, meta.id) : undefined;
      updateAttachments((list) => list.map((a) => (a.key === key ? { ...a, name: meta.name || name, size: meta.size, kind: meta.kind, status: "ready", meta, previewUrl } : a)));
      if (localUrl) setTimeout(() => revokeUrl(localUrl), 2000);
    } catch (err) {
      if (ctrl.signal.aborted || sessionIdRef.current !== targetSid || !attachmentsRef.current.some((a) => a.key === key)) return;
      revokeUrl(attachmentsRef.current.find((a) => a.key === key)?.previewUrl);
      updateAttachments((list) => list.filter((a) => a.key !== key));
      onToast(err instanceof ChatImageError ? err.message : errMsg(err, askCtlText().uploadFailed(name)), { tone: "error" });
    } finally {
      if (uploadCtrlsRef.current.get(key) === ctrl) uploadCtrlsRef.current.delete(key);
    }
  }, [onToast, sessionIdRef, updateAttachments]);

  const addFiles = useCallback((files: File[]) => {
    if (!files.length) return;
    const targetSid = sessionIdRef.current ?? MAIN_SESSION_ID;
    const valid: Array<{ file: File; kind: ComposerAttachment["kind"] }> = [];
    const errors: string[] = [];
    for (const file of files) {
      const check = checkAttachmentFile(file);
      if (check.ok) valid.push({ file, kind: check.kind }); else errors.push(check.error);
    }
    const { accepted, notice } = admitAttachments(attachmentsRef.current, valid.map((v) => v.kind));
    if (errors.length) onToast(errors.length > 1 ? askCtlText().moreErrors(errors[0], errors.length - 1) : errors[0], { tone: "error" });
    if (notice) onToast(notice);
    const batch = accepted.map((i) => {
      const { file, kind } = valid[i];
      const prepare = kind === "image" && CHAT_IMAGE_MIMES.includes(file.type);
      const item: ComposerAttachment = {
        key: `att-${attachSeqRef.current++}`, kind, name: file.name || (kind === "image" ? tr().ask.attach.image : tr().ask.attach.file), size: file.size,
        status: prepare ? "processing" : "uploading", previewUrl: kind === "image" ? makeUrl(file) : undefined, sourceFile: file,
      };
      return { item, file, prepare };
    });
    if (!batch.length) return;
    updateAttachments((list) => [...list, ...batch.map((b) => b.item)]);
    for (const { item, file, prepare } of batch) void uploadOne(item.key, file, prepare, targetSid);
  }, [onToast, sessionIdRef, updateAttachments, uploadOne]);

  const removeAttachment = useCallback((key: string) => {
    uploadCtrlsRef.current.get(key)?.abort();
    revokeUrl(attachmentsRef.current.find((a) => a.key === key)?.previewUrl);
    updateAttachments((list) => list.filter((a) => a.key !== key));
  }, [updateAttachments]);

  const restoreAttachments = useCallback((items: ReadyAttachment[]) => {
    if (!items.length) return;
    updateAttachments((list) => [...items, ...list.filter((a) => !items.some((b) => b.key === a.key))]);
  }, [updateAttachments]);

  const takeAttachments = useCallback((): ReadyAttachment[] => {
    const ready = attachmentsRef.current.filter(isReadyAttachment);
    updateAttachments(() => []);
    return ready;
  }, [updateAttachments]);

  const returnToComposer = useCallback((text: string, items: ReadyAttachment[]) => {
    restoreAttachments(items);
    if (text) setInput((prev) => joinDraftText(text, prev));
  }, [restoreAttachments, setInput]);

  const transferAttachmentsToNewSession = useCallback(async (fromSid: string, newSid: string, items: ReadyAttachment[]): Promise<ReadyAttachment[]> => {
    if (!items.length) return [];
    return Promise.all(items.map(async (item) => {
      let blob: Blob;
      if (item.sourceFile) {
        blob = item.kind === "image" && CHAT_IMAGE_MIMES.includes(item.sourceFile.type)
          ? (await prepareChatImage(item.sourceFile)).blob
          : item.sourceFile;
      } else {
        const resp = await fetch(attachmentUrl(fromSid, item.meta.id));
        if (!resp.ok) throw new Error(`HTTP ${resp.status}`);
        blob = await resp.blob();
      }
      const meta = await uploadChatAttachment(newSid, item.meta.name || item.name, blob);
      const previewUrl = meta.kind === "image" ? attachmentUrl(newSid, meta.id) : undefined;
      return { ...item, key: `att-${attachSeqRef.current++}`, meta, previewUrl };
    }));
  }, []);

  const nextAttachmentKey = useCallback(() => `att-${attachSeqRef.current++}`, []);

  return {
    attachments, attachmentsRef, updateAttachments, abortAllUploads,
    addFiles, removeAttachment, restoreAttachments, takeAttachments, returnToComposer,
    transferAttachmentsToNewSession, nextAttachmentKey,
  };
}
