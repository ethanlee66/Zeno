import { useEffect, useRef } from "react";
import { Mail, MessageSquareText, X } from "lucide-react";
import { useDomains } from "../domains";
import { useT } from "../i18n";
import type { DomainId } from "../types";
import { useCopyFeedback } from "../utils/common";
import { Bubble, formatContextTs as formatTs, MailCard, useMessageContext } from "./MessageContext";
import { Badge, Button, CopyIcon, Dialog, DialogDescription, DialogTitle, SheetContent, Skeleton, Tooltip } from "./ui";

export interface MessageContextTarget { domain: DomainId; id: string; }

/** `raised` lifts the panel above a z-50 dialog (the brief modal) that opened it. */
export function MessageContextDrawer({ target, onClose, raised = false }: { target: MessageContextTarget | null; onClose: () => void; raised?: boolean }) {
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

  return (
    <Dialog open={Boolean(target)} onOpenChange={(open) => !open && onClose()}>
      {active && (
        <SheetContent side="right" aria-label={tm.drawerAria(isMail)} className={raised ? "z-[60]" : undefined}>
          <div className="flex items-start justify-between gap-3 border-b border-stone-100 px-4 py-3">
            <div className="min-w-0 space-y-1">
              <div className="flex items-center gap-1.5">
                {isMail ? <Mail className="h-4 w-4 shrink-0 text-stone-400" aria-label={tm.mail} /> : <MessageSquareText className="h-4 w-4 shrink-0 text-stone-400" />}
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
            {state.kind === "ok" && (
              <div className="space-y-3">
                {!state.data.before.length && <div className="text-center text-xs text-stone-300">{tm.noEarlier(isMail)}</div>}
                {isMail ? (
                  <>
                    {state.data.before.map((m) => <MailCard key={m.id} m={m} parentSubject={state.data.message.chat_name} />)}
                    <div ref={targetRef}><MailCard m={state.data.message} highlight parentSubject={state.data.message.chat_name} /></div>
                    {state.data.after.map((m) => <MailCard key={m.id} m={m} parentSubject={state.data.message.chat_name} />)}
                  </>
                ) : (
                  <>
                    {state.data.before.map((m) => <Bubble key={m.id} m={m} />)}
                    <div ref={targetRef}><Bubble m={state.data.message} highlight /></div>
                    {state.data.after.map((m) => <Bubble key={m.id} m={m} />)}
                  </>
                )}
              </div>
            )}
          </div>
          <div className="border-t border-stone-100 px-4 py-2 text-xs text-stone-400">{tm.readOnly(isMail)}</div>
        </SheetContent>
      )}
    </Dialog>
  );
}
