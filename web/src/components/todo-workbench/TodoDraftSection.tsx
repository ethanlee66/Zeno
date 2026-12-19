import { useCallback, useEffect, useState } from "react";
import { Check, Loader2, PenLine, Trash2 } from "lucide-react";
import { fetchOutbox, updateOutboxDraft } from "../../api";
import { useT } from "../../i18n";
import type { DomainId, Draft } from "../../types";
import { errMsg } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import { CardChip, DecisionCard, StatusPill } from "../ask/DecisionCard";
import { SourceIcon, isKnownSourceIcon } from "../SourceIcon";
import { ZenoLogo } from "../ZenoLogo";
import { Button, CopyIcon, Textarea } from "../ui";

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

export function TodoDraftSection({
  domain,
  todoId,
  todoDone,
  refreshNonce,
  showAvatar = false,
  onHasDraftChange,
  onCompleteTodo,
  onChanged,
  onToast,
}: TodoDraftSectionProps) {
  const t = useT();
  const tw = t.todos.workbench;
  const td = t.ask.draft;
  const [draft, setDraft] = useState<Draft | null>(null);
  const [text, setText] = useState("");
  const [busy, setBusy] = useState<"copy" | "copyDone" | "discard" | "save" | null>(null);

  const load = useCallback(async () => {
    try {
      const res = await fetchOutbox({ domain, todoId });
      const active = (res.items ?? []).find((d) => d.status === "draft")
        ?? (res.items ?? []).find((d) => d.status === "copied")
        ?? null;
      setDraft(active);
      if (active) setText(active.text);
    } catch {
      // Non-blocking: draft card stays hidden if outbox cannot be fetched.
    }
  }, [domain, todoId]);

  useEffect(() => {
    setDraft(null);
    setText("");
  }, [domain, todoId]);

  useEffect(() => {
    void load();
  }, [load, refreshNonce]);

  const visible = Boolean(draft && draft.status !== "discarded");
  useEffect(() => {
    onHasDraftChange?.(visible);
  }, [visible, onHasDraftChange]);

  if (!draft || draft.status === "discarded") return null;

  const channelLabel = td.channel[draft.channel] ?? td.channel.other;
  const recipient = draft.to || td.counterpart;
  const copied = draft.status === "copied";
  const dirty = text !== draft.text;

  async function persistText(): Promise<Draft | null> {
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
  }

  async function copyDraft(andComplete: boolean) {
    if (!draft || !text.trim()) return;
    setBusy(andComplete ? "copyDone" : "copy");
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      setBusy(null);
      onToast?.(td.copyFailed);
      return;
    }
    try {
      const saved = await persistText();
      if (!saved) return;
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
    } catch (err) {
      onToast?.(errMsg(err, td.saveFailed));
    } finally {
      setBusy(null);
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
        copied ? (
          <StatusPill tone="success" icon={Check}>{tw.draftCopied}</StatusPill>
        ) : (
          <StatusPill tone="pending">{tw.draftPending}</StatusPill>
        )
      }
    >
      <div className="mt-2.5 space-y-2.5">
        <Textarea
          value={text}
          onChange={(e) => setText(e.target.value)}
          onBlur={() => void handleBlurSave()}
          rows={rowCount}
          aria-label={td.aria}
          className="resize-none bg-white text-sm leading-relaxed"
        />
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
            <Button
              variant="primary"
              size="xs"
              disabled={busy !== null || !text.trim()}
              onClick={() => void copyDraft(true)}
            >
              {busy === "copyDone" ? <Loader2 className="h-3 w-3 animate-spin" /> : <Check className="h-3 w-3" />}
              <span>{tw.copyAndDone}</span>
            </Button>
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
}
