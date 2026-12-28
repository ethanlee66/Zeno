import {
  forwardRef, useCallback, useEffect, useImperativeHandle, useRef, useState,
  type KeyboardEvent,
} from "react";
import { Check, Loader2, PenLine, Trash2 } from "lucide-react";
import { fetchOutbox, updateOutboxDraft } from "../../api";
import { useT } from "../../i18n";
import type { DomainId, Draft } from "../../types";
import { errMsg } from "../../utils/common";
import { isMacPlatform, shortcutHint } from "../../utils/shortcuts";
import type { ToastFn } from "../../utils/useTodoActions";
import { CardChip, DecisionCard, StatusPill } from "../ask/DecisionCard";
import { DraftVoiceNote } from "../ask/DraftVoiceNote";
import { SourceIcon, isKnownSourceIcon } from "../SourceIcon";
import { Button, CopyIcon, Kbd, Textarea, Tooltip } from "../ui";

export interface TodoDraftSectionHandle {
  focusDraft: () => boolean;
  /** Closes the panel the draft sits in; false when it was not open. */
  closePanel: () => boolean;
  copyAndComplete: () => Promise<boolean>;
  copy: () => Promise<boolean>;
  /** Text of the draft still to be sent, with unsaved typing, once a running save has finished. */
  settledOpenText: () => Promise<string>;
  /** Shows a draft that was just written on the owner's request, replacing whatever is in the box. */
  adopt: (draft: Draft) => void;
}

export interface TodoDraftSectionProps {
  domain: DomainId;
  todoId: string;
  todoDone: boolean;
  refreshNonce: string;
  onDraftChange?: (draft: Draft | null) => void;
  /** Brings the section on screen before it takes the focus. */
  onReveal?: () => void;
  /** Closes that panel; false when it was not open. */
  onClosePanel?: () => boolean;
  onCompleteTodo?: () => void;
  onChanged?: () => void;
  onToast?: ToastFn;
}

export const TodoDraftSection = forwardRef<TodoDraftSectionHandle, TodoDraftSectionProps>(function TodoDraftSection({
  domain,
  todoId,
  todoDone,
  refreshNonce,
  onDraftChange,
  onReveal,
  onClosePanel,
  onCompleteTodo,
  onChanged,
  onToast,
}, ref) {
  const t = useT();
  const tw = t.todos.workbench;
  const td = t.ask.draft;
  const isMac = isMacPlatform(window.zenoDesktop?.platform);
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [text, setText] = useState("");
  const [busy, setBusy] = useState<"copy" | "copyDone" | "discard" | null>(null);
  const [saving, setSaving] = useState(false);
  const [reloadNonce, setReloadNonce] = useState(0);
  const savingRef = useRef<Promise<Draft> | null>(null);
  /** Counts local writes: a list fetched before one of them is outdated. */
  const writesRef = useRef(0);
  /** A refresh was skipped because of unsaved typing; it is made up for after the save. */
  const skippedRefreshRef = useRef(false);
  const scopeKeyRef = useRef(`${domain}::${todoId}`);
  scopeKeyRef.current = `${domain}::${todoId}`;
  const dirty = Boolean(draft && draft.status !== "discarded" && text !== draft.text);
  const latestRef = useRef({ draft, text, dirty });
  latestRef.current = { draft, text, dirty };

  const saveText = useCallback((id: string, value: string): Promise<Draft> => {
    const scopeKey = scopeKeyRef.current;
    setSaving(true);
    // One save after the other, so an older text never lands last.
    const run = (savingRef.current ?? Promise.resolve(null)).catch(() => null)
      .then(() => updateOutboxDraft({ id, text: value }))
      .then((res) => {
        if (scopeKeyRef.current === scopeKey) {
          writesRef.current += 1;
          setDraft((prev) => (prev?.id === id ? res.draft : prev));
        }
        return res.draft;
      })
      .finally(() => {
        if (savingRef.current !== run) return;
        savingRef.current = null;
        setSaving(false);
        if (skippedRefreshRef.current) {
          skippedRefreshRef.current = false;
          setReloadNonce((n) => n + 1);
        }
      });
    savingRef.current = run;
    return run;
  }, []);

  const saveFailedRef = useRef<(err: unknown) => void>(() => {});
  saveFailedRef.current = (err) => onToast?.(errMsg(err, td.saveFailed), { tone: "error" });

  useEffect(() => {
    setDraft(null);
    setText("");
    setBusy(null);
    skippedRefreshRef.current = false;
    return () => {
      // Leaving with the box still focused fires no blur.
      const left = latestRef.current;
      if (left.draft && left.dirty && left.text.trim() && !savingRef.current) {
        updateOutboxDraft({ id: left.draft.id, text: left.text }).catch((err) => saveFailedRef.current(err));
      }
    };
  }, [domain, todoId]);

  useEffect(() => {
    let cancelled = false;
    const scopeKey = `${domain}::${todoId}`;
    const writes = writesRef.current;
    void fetchOutbox({ domain, todoId })
      .then((res) => {
        if (cancelled || scopeKeyRef.current !== scopeKey || writesRef.current !== writes) return;
        if (latestRef.current.dirty) {
          skippedRefreshRef.current = true;
          return;
        }
        const active = (res.items ?? []).find((d) => d.status === "draft")
          ?? (res.items ?? []).find((d) => d.status === "copied")
          ?? null;
        setDraft(active);
        setText(active?.text ?? "");
      })
      .catch(() => {
        // Non-blocking: draft card stays hidden if outbox cannot be fetched.
      });
    return () => { cancelled = true; };
  }, [domain, todoId, refreshNonce, reloadNonce]);

  const visible = Boolean(draft && draft.status !== "discarded");
  useEffect(() => {
    onDraftChange?.(visible ? draft : null);
  }, [visible, draft, onDraftChange]);

  const persistText = useCallback(async (): Promise<Draft | null> => {
    if (!draft) return null;
    if (!dirty) return draft;
    if (!text.trim()) {
      onToast?.(td.emptyText, { tone: "error" });
      return null;
    }
    const saved = await saveText(draft.id, text);
    onChanged?.();
    return saved;
  }, [dirty, draft, onChanged, onToast, saveText, td.emptyText, text]);

  const copyDraft = useCallback(async (andComplete: boolean): Promise<boolean> => {
    if (!draft || draft.status === "discarded" || !text.trim() || busy !== null) return false;
    const channelLabel = td.channel[draft.channel] ?? td.channel.other;
    const recipient = draft.to || td.counterpart;
    setBusy(andComplete ? "copyDone" : "copy");
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      setBusy(null);
      onToast?.(td.copyFailed, { tone: "error" });
      return false;
    }
    try {
      const saved = await persistText();
      if (!saved) return false;
      if (saved.status !== "copied") {
        const res = await updateOutboxDraft({ id: draft.id, status: "copied" });
        writesRef.current += 1;
        setDraft((prev) => (prev?.id === draft.id ? res.draft : prev));
      }
      if (andComplete && !todoDone && onCompleteTodo) {
        onCompleteTodo();
        onToast?.(tw.copiedAndDoneToast(channelLabel, recipient));
      } else {
        onChanged?.();
        onToast?.(td.copiedSend(channelLabel, recipient));
      }
      return true;
    } catch (err) {
      onToast?.(errMsg(err, td.saveFailed), { tone: "error" });
      return false;
    } finally {
      setBusy(null);
    }
  }, [busy, draft, onChanged, onCompleteTodo, onToast, persistText, td, text, todoDone, tw]);

  useImperativeHandle(ref, () => ({
    focusDraft: () => {
      if (!visible) return false;
      onReveal?.();
      requestAnimationFrame(() => {
        const el = textareaRef.current;
        if (el) {
          el.focus();
          el.setSelectionRange(el.value.length, el.value.length);
          el.scrollIntoView({ behavior: "smooth", block: "nearest" });
        }
      });
      return true;
    },
    closePanel: () => onClosePanel?.() ?? false,
    copyAndComplete: async () => {
      if (!visible) return false;
      return copyDraft(!todoDone && Boolean(onCompleteTodo));
    },
    copy: () => copyDraft(false),
    settledOpenText: async () => {
      await savingRef.current?.catch(() => null);
      const cur = latestRef.current;
      return cur.draft?.status === "draft" ? cur.text : "";
    },
    adopt: (next) => {
      writesRef.current += 1;
      setDraft(next);
      setText(next.text);
    },
  }), [copyDraft, onClosePanel, onCompleteTodo, onReveal, todoDone, visible]);

  if (!draft || draft.status === "discarded") return null;

  const channelLabel = td.channel[draft.channel] ?? td.channel.other;
  const recipient = draft.to || td.counterpart;
  const copied = draft.status === "copied";

  function handleDraftKeyDown(e: KeyboardEvent<HTMLTextAreaElement>) {
    if (e.nativeEvent.isComposing || e.keyCode === 229) return;
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      e.currentTarget.blur();
      return;
    }
    if ((e.metaKey || e.ctrlKey) && !e.altKey && (e.key === "Enter" || (e.shiftKey && e.code === "KeyC"))) {
      e.preventDefault();
      e.stopPropagation();
      void copyDraft(!todoDone && Boolean(onCompleteTodo));
    }
  }

  async function handleDiscard() {
    if (!draft) return;
    setBusy("discard");
    try {
      await savingRef.current?.catch(() => null);
      const res = await updateOutboxDraft({ id: draft.id, status: "discarded" });
      writesRef.current += 1;
      setDraft((prev) => (prev?.id === draft.id ? res.draft : prev));
      if (skippedRefreshRef.current) {
        skippedRefreshRef.current = false;
        setReloadNonce((n) => n + 1);
      }
      onChanged?.();
    } catch (err) {
      onToast?.(errMsg(err, td.discardFailed), { tone: "error" });
    } finally {
      setBusy(null);
    }
  }

  async function handleBlurSave() {
    if (!dirty || busy !== null) return;
    try {
      await persistText();
    } catch (err) {
      saveFailedRef.current(err);
    }
  }

  const rowCount = Math.min(8, Math.max(2, text.split("\n").length));
  return (
    <DecisionCard
      state={copied ? "done" : "pending"}
      accent="amber"
      icon={PenLine}
      compact
      title={td.title}
      chips={
        <>
          <CardChip>
            <span className="inline-flex items-center gap-1">
              {isKnownSourceIcon(draft.channel) && <SourceIcon source={draft.channel} size={12} />}
              <span>{channelLabel}</span>
            </span>
          </CardChip>
          <CardChip>{recipient}</CardChip>
        </>
      }
      status={
        <span className="inline-flex items-center gap-1.5">
          <Tooltip content={tw.editDraftShortcutTip}>
            <span className="hidden sm:inline-flex">
              <Kbd>{shortcutHint("editDraft", isMac)}</Kbd>
            </span>
          </Tooltip>
          {copied ? (
            <StatusPill tone="success" icon={Check}>{tw.draftCopied}</StatusPill>
          ) : (
            <StatusPill tone="pending">{tw.draftPending}</StatusPill>
          )}
        </span>
      }
    >
      <div className="mt-2.5 space-y-2.5">
        <Textarea
          ref={textareaRef}
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={handleDraftKeyDown}
          onBlur={() => void handleBlurSave()}
          rows={rowCount}
          aria-label={td.aria}
          className="resize-none bg-white text-sm leading-relaxed"
        />
        <DraftVoiceNote draft={draft} />
        <div className="flex flex-wrap items-center justify-end gap-1.5">
          {saving && <Loader2 className="h-3.5 w-3.5 animate-spin text-stone-400" aria-hidden="true" />}
          <Button variant="ghost" size="xs" disabled={busy !== null} onClick={() => void handleDiscard()}>
            {busy === "discard" ? <Loader2 className="h-3 w-3 animate-spin" /> : <Trash2 className="h-3 w-3" />}
            <span>{tw.discard}</span>
          </Button>
          <Button
            variant="secondary"
            size="xs"
            disabled={busy !== null || !text.trim()}
            onClick={() => void copyDraft(false)}
          >
            {busy === "copy" ? <Loader2 className="h-3 w-3 animate-spin" /> : <CopyIcon copied={copied} className="h-3 w-3" />}
            <span>{tw.copyOnly}</span>
          </Button>
          {!todoDone && onCompleteTodo && (
            <Tooltip content={tw.copyAndDone} shortcut={shortcutHint("copyDraftDone", isMac)}>
              <Button
                variant="primary"
                size="xs"
                disabled={busy !== null || !text.trim()}
                onClick={() => void copyDraft(true)}
              >
                {busy === "copyDone" ? <Loader2 className="h-3 w-3 animate-spin" /> : <Check className="h-3 w-3" />}
                <span>{tw.copyAndDone}</span>
              </Button>
            </Tooltip>
          )}
        </div>
      </div>
    </DecisionCard>
  );
});
