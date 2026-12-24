import { useEffect, useState } from "react";
import { Check, Loader2, PenLine, Trash2 } from "lucide-react";
import { updateOutboxDraft } from "../../api";
import { useDomains } from "../../domains";
import { useT } from "../../i18n";
import type { Draft } from "../../types";
import { errMsg } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import { Button, CopyIcon, Textarea } from "../ui";
import { SourceIcon, isKnownSourceIcon } from "../SourceIcon";
import { CardChip, DecisionCard, StatusPill } from "./DecisionCard";
import { DraftVoiceNote } from "./DraftVoiceNote";

export interface DraftCardProps { draft: Draft; onUpdated: (next: Draft) => void; onToast: ToastFn; }

export function DraftCard({ draft, onUpdated, onToast }: DraftCardProps) {
  const domains = useDomains();
  const t = useT().ask.draft, ta = useT().ask;
  const [text, setText] = useState(draft.text);
  const [busy, setBusy] = useState<"copy" | "discard" | "save" | null>(null);
  useEffect(() => { setText(draft.text); }, [draft.text]);

  const channelLabel = t.channel[draft.channel] ?? t.channel.other;
  const domainLabel = domains.byId[draft.domain]?.short_label ?? draft.domain;
  const dirty = text !== draft.text;

  async function saveText(): Promise<Draft | null> {
    if (!dirty) return draft;
    if (!text.trim()) { onToast(t.emptyText, { tone: "error" }); return null; }
    const res = await updateOutboxDraft({ id: draft.id, text });
    onUpdated(res.draft);
    return res.draft;
  }

  async function runBusy(kind: "copy" | "discard" | "save", fn: () => Promise<void>, fallback: string) {
    setBusy(kind);
    try { await fn(); } catch (err) { onToast(errMsg(err, fallback), { tone: "error" }); } finally { setBusy(null); }
  }

  async function handleCopy() {
    setBusy("copy");
    try { await navigator.clipboard.writeText(text); } catch { setBusy(null); onToast(t.copyFailed, { tone: "error" }); return; }
    try {
      const saved = await saveText();
      if (!saved) return;
      if (saved.status !== "copied") onUpdated((await updateOutboxDraft({ id: draft.id, status: "copied" })).draft);
      onToast(t.copiedSend(channelLabel, draft.to || t.counterpart));
    } catch (err) {
      onToast(err instanceof Error ? t.statusNotUpdated(err.message) : t.statusNotUpdatedPlain, { tone: "error" });
    } finally { setBusy(null); }
  }

  const chips = (
    <>
      <CardChip>
        <span className="inline-flex items-center gap-1">
          {isKnownSourceIcon(draft.channel) && <SourceIcon source={draft.channel} size={12} />}
          <span>{channelLabel}</span>
        </span>
      </CardChip>
      {domainLabel && <CardChip>{domainLabel}</CardChip>}
    </>
  );
  if (draft.status === "discarded") {
    return (
      <DecisionCard state="muted" accent="amber" icon={PenLine} compact className="py-2.5" title={t.title} chips={chips} status={<StatusPill tone="muted" icon={Trash2}>{t.discarded}</StatusPill>}>
        <div className="mt-1.5 truncate text-2xs text-stone-500" title={draft.text}>{t.toPrefix(draft.to || t.counterpart)}{draft.text}</div>
      </DecisionCard>
    );
  }

  const copied = draft.status === "copied";
  return (
    <DecisionCard state={copied ? "done" : "pending"} accent="amber" icon={PenLine} compact title={t.title} chips={chips} status={copied ? <StatusPill tone="success" icon={Check}>{ta.copied}</StatusPill> : <StatusPill tone="pending">{t.needsSend}</StatusPill>}>
      <div className="mt-2.5 space-y-2">
        <div className="text-xs text-ink-2"><span className="text-ink-3">{t.recipient}</span><span className="font-medium text-ink">{draft.to || t.unspecified}</span></div>
        <Textarea value={text} onChange={(e) => setText(e.target.value)} onBlur={() => { if (dirty && draft.status === "draft") void runBusy("save", async () => { await saveText(); }, t.saveFailed); }} rows={Math.min(8, Math.max(2, text.split("\n").length))} aria-label={t.aria} className="text-sm" />
        <DraftVoiceNote draft={draft} />
        {draft.intent?.trim() && <div className="line-clamp-2 text-2xs text-ink-3" title={draft.intent}>{t.intent}{draft.intent}</div>}
        {draft.source_ids.length > 0 && <div className="truncate font-mono text-2xs text-ink-3" title={draft.source_ids.join(" ")}>{t.source(draft.source_ids.join(" · "))}</div>}
        <div className="flex items-center justify-end gap-1.5">
          {busy === "save" && <Loader2 className="h-3.5 w-3.5 animate-spin text-ink-3" />}
          <Button variant="ghost" size="xs" disabled={busy !== null} onClick={() => void runBusy("discard", async () => { onUpdated((await updateOutboxDraft({ id: draft.id, status: "discarded" })).draft); }, t.discardFailed)}>
            {busy === "discard" ? <Loader2 className="h-3 w-3 animate-spin" /> : <Trash2 className="h-3 w-3" />}{t.discard}
          </Button>
          <Button variant="primary" size="xs" disabled={busy !== null || !text.trim()} onClick={() => void handleCopy()}>
            {busy === "copy" ? <Loader2 className="h-3 w-3 animate-spin" /> : <CopyIcon copied={copied} className="h-3 w-3" checkClassName="text-emerald-300" />}{copied ? ta.copied : ta.copy}
          </Button>
        </div>
      </div>
    </DecisionCard>
  );
}
