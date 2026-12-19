import { useEffect, useRef } from "react";
import { MessageSquareText, X } from "lucide-react";
import { useDomains } from "../domains";
import { useT } from "../i18n";
import type { DomainId } from "../types";
import { sourceChannelFromId } from "../utils/cockpit";
import { useCopyFeedback } from "../utils/common";
import { Bubble, formatContextTs as formatTs, isSameBubbleSpeaker, MailCard, useMessageContext } from "./MessageContext";
import { SourceIcon } from "./SourceIcon";
import { Badge, Button, CopyIcon, Dialog, DialogDescription, DialogTitle, SheetContent, Skeleton, Tooltip } from "./ui";

export interface MessageContextTarget { domain: DomainId; id: string; }

export function MessageContextDrawer({ target, onClose }: { target: MessageContextTarget | null; onClose: () => void }) {
  const domains = useDomains();
  const t = useT();
  const tm = t.todos.message;
  const lastRef = useRef<MessageContextTarget | null>(null);
  if (target) lastRef.current = target;
  const active = lastRef.current;
  const state = useMessageContext(active?.domain ?? null, active?.id ?? null) ?? { kind: "loading" as const };
  const targetRef = useRef<HTMLDivElement>(null);
  const { copied, copy } = useCopyFeedback();

  useEffect(() => { if (target && state.kind === "ok") targetRef.current?.scrollIntoView({ block: "center" }); }, [state.kind, target]);
  const msg = state.kind === "ok" ? state.data.message : null;
  const isMail = Boolean(active?.id.startsWith("mail:"));
  const sourceChannel = sourceChannelFromId(active?.id);

  return (
    <Dialog open={Boolean(target)} onOpenChange={(open) => !open && onClose()}>
      {active && (
        <SheetContent side="right" aria-label={tm.drawerAria(isMail)}>
          <div className="flex items-start justify-between gap-3 border-b border-stone-100 px-4 py-3">
            <div className="min-w-0 space-y-1">
              <div className="flex items-center gap-1.5">
                {sourceChannel ? <SourceIcon source={sourceChannel} size={16} /> : <MessageSquareText className="h-4 w-4 shrink-0 text-stone-400" />}
                <Badge color={domains.colorOf(active.domain)}>{domains.shortOf(active.domain)}</Badge>
                <DialogTitle className="truncate text-sm font-semibold text-stone-900">{msg?.chat_name || tm.drawerTitle(isMail)}</DialogTitle>
              </div>
              <DialogDescription className="flex items-center gap-2 text-xs text-stone-400">
                {msg && <span className="font-mono">{formatTs(msg.timestamp)}</span>}
                <Tooltip content={copied ? tm.copiedKind(isMail) : tm.clickCopyKind(isMail)}>
                  <button type="button" onClick={() => copy(active.id)} className="inline-flex max-w-[240px] items-center gap-1 rounded px-1 py-0.5 font-mono text-xs text-stone-400 transition hover:bg-stone-100 hover:text-stone-700">
                    <span className="truncate">{active.id}</span>
                    <CopyIcon copied={copied} className="h-3 w-3 shrink-0" />
                  </button>
                </Tooltip>
              </DialogDescription>
            </div>
            <Tooltip content={t.common.close} shortcut="Esc">
              <Button variant="ghost" size="icon-sm" onClick={onClose} aria-label={tm.closeAria(isMail)}><X className="h-4 w-4" /></Button>
            </Tooltip>
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto px-4 py-4">
            {state.kind === "loading" && <div className="space-y-4 py-4"><Skeleton className="h-14 w-3/4 rounded-2xl" /><Skeleton className="ml-auto h-12 w-2/3 rounded-2xl" /><Skeleton className="h-16 w-4/5 rounded-2xl" /></div>}
            {state.kind === "error" && <div className="mt-6 rounded-xl bg-stone-50 px-4 py-6 text-center text-xs leading-relaxed text-stone-500">{state.message}</div>}
            {state.kind === "ok" && (() => {
              const all = [
                ...state.data.before.map((m) => ({ m, highlight: false })),
                { m: state.data.message, highlight: true },
                ...state.data.after.map((m) => ({ m, highlight: false })),
              ];
              return (
                <div className="space-y-3">
                  {!state.data.before.length && <div className="text-center text-xs text-stone-300">{tm.noEarlier(isMail)}</div>}
                  {isMail ? (
                    all.map(({ m, highlight }) => (
                      <div key={m.id} ref={highlight ? targetRef : undefined}>
                        <MailCard m={m} highlight={highlight} parentSubject={state.data.message.chat_name} />
                      </div>
                    ))
                  ) : (
                    <div>
                      {all.map(({ m, highlight }, idx) => {
                        const compact = idx > 0 && !highlight && !all[idx - 1].highlight && isSameBubbleSpeaker(all[idx - 1].m, m);
                        return (
                          <div key={m.id} ref={highlight ? targetRef : undefined} className={idx === 0 ? "" : compact ? "mt-1.5" : "mt-3"}>
                            <Bubble m={m} highlight={highlight} compact={compact} />
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>
              );
            })()}
          </div>
          <div className="border-t border-stone-100 px-4 py-2 text-xs text-stone-400">{tm.readOnly(isMail)}</div>
        </SheetContent>
      )}
    </Dialog>
  );
}
