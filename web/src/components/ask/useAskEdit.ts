import { useCallback, useRef, useState } from "react";
import { tr } from "../../i18n";
import type { ToastFn } from "../../utils/useTodoActions";
import { beginEdit, contentWithoutTarget, isQueuedEditGone, type ComposerContent, type EditTarget, type MessageEdit } from "../composer/messageEdit";
import { leavesWork, queuedToComposer, type AskMessage, type SendOptions, type SendOutcome } from "./askModelHelpers";
import { isReadyAttachment, resendAttachments, type ComposerAttachment, type ReadyAttachment } from "./chatAttachments";
import type { ChatQueue } from "../../types";

export type AskEdit = MessageEdit<ReadyAttachment>;

/** The queued or sent message of the open chat that is being changed in the message box. */
export function useAskEdit({ inputRef, attachmentsRef, setInput, updateAttachments, abortAllUploads, onToast }: {
  inputRef: React.MutableRefObject<string>;
  attachmentsRef: React.MutableRefObject<ComposerAttachment[]>;
  setInput: (text: string) => void;
  updateAttachments: (fn: (list: ComposerAttachment[]) => ComposerAttachment[]) => void;
  abortAllUploads: () => void;
  onToast: ToastFn;
}, editRef: React.MutableRefObject<AskEdit | undefined>) {
  const [edit, setEditState] = useState<AskEdit>();
  const savingRef = useRef(false);

  const setEdit = useCallback((next: AskEdit | undefined) => { editRef.current = next; setEditState(next); }, [editRef]);
  const shown = useCallback((): ComposerContent<ReadyAttachment> => (
    { text: inputRef.current, attachments: attachmentsRef.current.filter(isReadyAttachment) }
  ), [attachmentsRef, inputRef]);
  const show = useCallback(({ text, attachments }: ComposerContent<ReadyAttachment>) => {
    setInput(text);
    updateAttachments(() => attachments);
  }, [setInput, updateAttachments]);

  const open = useCallback((target: EditTarget, original: ComposerContent<ReadyAttachment>): boolean => {
    if (attachmentsRef.current.some((a) => !isReadyAttachment(a))) { onToast(tr().ask.composer.uploading, { tone: "warning" }); return false; }
    setEdit(beginEdit(shown(), editRef.current, target, original));
    show(original);
    return true;
  }, [attachmentsRef, editRef, onToast, setEdit, show, shown]);

  /** Ends the edit; the earlier draft is back. */
  const cancelEdit = useCallback(() => {
    const cur = editRef.current;
    if (!cur) return;
    abortAllUploads();
    setEdit(undefined);
    show(cur.aside);
  }, [abortAllUploads, editRef, setEdit, show]);

  const targetSent = useCallback(() => {
    const cur = editRef.current;
    if (!cur) return;
    const { content, kept } = contentWithoutTarget(shown(), cur);
    setEdit(undefined);
    show(content);
    onToast(kept ? tr().ask.edit.sentMeanwhileKept : tr().ask.edit.sentMeanwhile, { tone: "warning" });
  }, [editRef, onToast, setEdit, show, shown]);

  const onQueueShown = useCallback((ids: string[]) => {
    if (!savingRef.current && isQueuedEditGone(editRef.current, ids)) targetSent();
  }, [editRef, targetSent]);

  const editQueued = (queue: ChatQueue | null, sid: string, id: string, nextKey: () => string): boolean => {
    const item = queue?.items.find((x) => x.id === id);
    return Boolean(item) && open({ kind: "queued", id }, { text: item!.text, attachments: (item!.attachments ?? []).map((a) => queuedToComposer(sid, a, nextKey())) });
  };

  const editSent = (messages: AskMessage[], id: string): boolean => {
    const m = messages.find((x) => x.id === id);
    if (!m?.editable || m.seq === undefined) return false;
    return open({ kind: "sent", id, place: m.seq, at: m.at, keepsWork: leavesWork(messages, id) }, { text: m.content, attachments: resendAttachments(m.attachments) });
  };

  /** Saves a queued message in its place, or sends a changed message again in place of the old one. */
  const submitEdit = async ({ running, saveQueued, sendMessage, returnToComposer }: {
    running: boolean;
    saveQueued: (id: string, text: string, items: ReadyAttachment[]) => Promise<"saved" | "gone" | "failed">;
    sendMessage: (text: string, opts: SendOptions) => Promise<SendOutcome>;
    returnToComposer: (text: string, items: ReadyAttachment[]) => void;
  }): Promise<void> => {
    const cur = editRef.current;
    if (!cur || savingRef.current) return;
    const { target } = cur, content = shown();
    if (target.kind === "queued") {
      savingRef.current = true;
      const result = await saveQueued(target.id, content.text.trim(), content.attachments);
      savingRef.current = false;
      if (editRef.current !== cur) return;
      if (result === "gone") targetSent();
      // Typed on while it was being saved: the next Enter saves that too.
      else if (result === "saved" && inputRef.current === content.text) cancelEdit();
      return;
    }
    if (running) { onToast(tr().ask.edit.waitsForReply, { tone: "warning" }); return; }
    cancelEdit();
    await sendMessage(content.text, {
      attachments: content.attachments,
      rewind: { id: target.id, seq: target.place, at: target.at },
      onRewindFailed: (stale) => {
        if (stale) { returnToComposer(content.text, content.attachments); return; }
        setEdit({ ...cur, aside: shown() });
        show(content);
      },
    });
  };

  return { edit, setEdit, cancelEdit, onQueueShown, editQueued, editSent, submitEdit };
}
