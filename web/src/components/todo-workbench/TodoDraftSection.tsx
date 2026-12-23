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
import { ZenoLogo } from "../ZenoLogo";
import { Button, CopyIcon, Kbd, Textarea, Tooltip } from "../ui";

export interface TodoDraftSectionHandle {
  focusDraft: () => boolean;
  copyAndComplete: () => Promise<boolean>;
}

export interface TodoDraftSectionProps {
  domain: DomainId;
  todoId: string;
  todoDone: boolean;
  refreshNonce: number;
  showAvatar?: boolean;
  onHasDraftChange?: (hasDraft: boolean) => void;
  onCompleteTodo?: () => void;
  onChanged?: () => void;
  onToast?: ToastFn;
}

export const TodoDraftSection = forwardRef<TodoDraftSectionHandle, TodoDraftSectionProps>(function TodoDraftSection({
  domain,
  todoId,
  todoDone,
  refreshNonce,
  showAvatar = false,
  onHasDraftChange,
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
  const [busy, setBusy] = useState<"copy" | "copyDone" | "discard" | "save" | null>(null);
  const dirtyRef = useRef(false);
  const activeIdRef = useRef<string | null>(null);
  const scopeKeyRef = useRef(`${domain}::${todoId}`);
  scopeKeyRef.current = `${domain}::${todoId}`;

  useEffect(() => {
    setDraft(null);
    setText("");
    setBusy(null);
    dirtyRef.current = false;
    activeIdRef.current = null;
  }, [domain, todoId]);

  useEffect(() => {
    let cancelled = false;
    const scopeKey = `${domain}::${todoId}`;
    void fetchOutbox({ domain, todoId })
      .then((res) => {
        if (cancelled || scopeKeyRef.current !== scopeKey) return;
        const active = (res.items ?? []).find((d) => d.status === "draft")
          ?? (res.items ?? []).find((d) => d.status === "copied")
          ?? null;
        setDraft(active);
        if (!active) {
          activeIdRef.current = null;
          dirtyRef.current = false;
          setText("");
        } else if (!dirtyRef.current || active.id !== activeIdRef.current || refreshNonce > 0) {
          activeIdRef.current = active.id;
          dirtyRef.current = false;
          setText(active.text);
        }
      })
      .catch(() => {
        // Non-blocking: draft card stays hidden if outbox cannot be fetched.
      });
    return () => { cancelled = true; };
  }, [domain, todoId, refreshNonce]);

  const visible = Boolean(draft && draft.status !== "discarded");
  useEffect(() => {
    onHasDraftChange?.(visible);
  }, [visible, onHasDraftChange]);

  const dirty = Boolean(draft && text !== draft.text);
  dirtyRef.current = dirty;

  const persistText = useCallback(async (): Promise<Draft | null> => {
    if (!draft) return null;
    if (!dirty) return draft;
    if (!text.trim()) {
      onToast?.(td.emptyText);
      return null;
    }
    const res = await updateOutboxDraft({ id: draft.id, text });
    setDraft(res.draft);
    onChanged?.();
    return res.draft;
  }, [dirty, draft, onChanged, onToast, td.emptyText, text]);

  const copyDraft = useCallback(async (andComplete: boolean): Promise<boolean> => {
    if (!draft || draft.status === "discarded" || !text.trim() || busy !== null) return false;
    const channelLabel = td.channel[draft.channel] ?? td.channel.other;
    const recipient = draft.to || td.counterpart;
    setBusy(andComplete ? "copyDone" : "copy");
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      setBusy(null);
      onToast?.(td.copyFailed);
      return false;
    }
    try {
      const saved = await persistText();
      if (!saved) return false;
      if (saved.status !== "copied") {
        const res = await updateOutboxDraft({ id: draft.id, status: "copied" });
        setDraft(res.draft);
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
      onToast?.(errMsg(err, td.saveFailed));
      return false;
    } finally {
      setBusy(null);
    }
  }, [busy, draft, onChanged, onCompleteTodo, onToast, persistText, td, text, todoDone, tw]);

  useImperativeHandle(ref, () => ({
    focusDraft: () => {
      if (!visible) return false;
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
    copyAndComplete: async () => {
      if (!visible) return false;
      return copyDraft(!todoDone && Boolean(onCompleteTodo));
    },
  }), [copyDraft, onCompleteTodo, todoDone, visible]);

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
      const res = await updateOutboxDraft({ id: draft.id, status: "discarded" });
      setDraft(res.draft);
      onChanged?.();
    } catch (err) {
      onToast?.(errMsg(err, td.discardFailed));
    } finally {
      setBusy(null);
    }
  }

  async function handleBlurSave() {
    if (!dirty || draft?.status !== "draft" || busy !== null) return;
    setBusy("save");
    try {
      await persistText();
    } catch (err) {
      onToast?.(errMsg(err, td.saveFailed));
    } finally {
      setBusy(null);
    }
  }

  const rowCount = Math.min(8, Math.max(2, text.split("\n").length));
  const card = (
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
          {busy === "save" && <Loader2 className="h-3.5 w-3.5 animate-spin text-stone-400" aria-hidden="true" />}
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

  if (showAvatar) {
    return (
      <article className="flex items-start gap-2.5 sm:gap-3">
        <div className="shrink-0 pt-0.5">
          <ZenoLogo size={28} trackCursor={false} />
        </div>
        <div className="min-w-0 flex-1">{card}</div>
      </article>
    );
  }

  return <div className="sm:pl-10">{card}</div>;
});
