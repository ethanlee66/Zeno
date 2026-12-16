import { useCallback, useEffect, useRef, useState } from "react";
import { X } from "lucide-react";
import { fetchProposals } from "../../api";
import { useDomains } from "../../domains";
import { tr, useT } from "../../i18n";
import type { ActionProposal, DomainId } from "../../types";
import { errMsg } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import { SessionApprovalCard } from "../SessionApprovalCard";
import { Badge, Button, Dialog, DialogDescription, DialogTitle, SheetContent, Skeleton, Tooltip } from "../ui";

export interface SpawnCardTarget { domain: DomainId; id: string; title: string; }

/** While the card waits in the full-auto queue it is refetched so the drawer switches to the running card by itself. */
const QUEUED_REFRESH_MS = 5000;
const isQueued = (p: ActionProposal) => p.status === "pending_approval" && p.auto_state === "queued";

type LoadState = { kind: "loading" } | { kind: "ok"; proposal: ActionProposal } | { kind: "missing" } | { kind: "error"; message: string };

/**
 * A sub-agent's task session card in a right sheet over Ask Zeno (itself a sheet, so this one is raised to z-[60]).
 * Loads through the domain's proposal list: the session-status endpoint refuses queued cards and can block.
 */
export function SpawnCardDrawer({ target, onClose, onToast, onTodoChanged }: {
  target: SpawnCardTarget | null; onClose: () => void; onToast: ToastFn; onTodoChanged?: () => void;
}) {
  const domains = useDomains();
  const tt = useT(), t = tt.ask.subagents;
  const lastRef = useRef<SpawnCardTarget | null>(null);
  if (target) lastRef.current = target;
  const active = lastRef.current;
  const [state, setState] = useState<LoadState>({ kind: "loading" });
  const reqRef = useRef(0);

  const load = useCallback(async (tg: SpawnCardTarget, quiet: boolean) => {
    const req = ++reqRef.current;
    if (!quiet) setState({ kind: "loading" });
    try {
      const res = await fetchProposals({ domain: tg.domain });
      if (req !== reqRef.current) return;
      const found = (res.proposals ?? []).find((p) => p.id === tg.id);
      setState(found ? { kind: "ok", proposal: found } : { kind: "missing" });
    } catch (err) {
      if (req !== reqRef.current) return;
      // A failed background refresh keeps the card that is already shown.
      if (!quiet) setState({ kind: "error", message: errMsg(err, tr().errors.unavailable(tr().errors.endpoints.proposals)) });
    }
  }, []);

  const targetKey = target ? `${target.domain}/${target.id}` : "";
  useEffect(() => {
    if (!target) { reqRef.current++; return; }
    void load(target, false);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- reload only when the card changes
  }, [targetKey, load]);

  const queued = state.kind === "ok" && isQueued(state.proposal);
  useEffect(() => {
    if (!target || !queued) return;
    const id = window.setInterval(() => { if (document.visibilityState === "visible") void load(target, true); }, QUEUED_REFRESH_MS);
    return () => window.clearInterval(id);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- keyed by the card, not the object identity
  }, [targetKey, queued, load]);

  // The card's own update wins over a quiet refresh still in flight (it would revert e.g. a stop to "queued").
  const onUpdated = useCallback((next: ActionProposal) => { reqRef.current++; setState({ kind: "ok", proposal: next }); }, []);
  const domLabel = active ? domains.byId[active.domain]?.short_label || domains.byId[active.domain]?.label : undefined;

  return (
    <Dialog open={Boolean(target)} onOpenChange={(open) => !open && onClose()}>
      {active && (
        <SheetContent side="right" aria-label={t.drawerAria} className="z-[60] max-w-[520px]" overlayClassName="z-[60]">
          <div className="flex items-start justify-between gap-3 border-b border-stone-100 px-4 py-3">
            <div className="min-w-0 space-y-1">
              <div className="flex min-w-0 items-center gap-1.5">
                <Badge color={domains.colorOf(active.domain)}>{domains.shortOf(active.domain)}</Badge>
                <DialogTitle className="truncate text-sm font-semibold text-stone-900" title={active.title}>{active.title || t.drawerTitle}</DialogTitle>
              </div>
              <DialogDescription className="text-xs text-stone-400">{t.drawerTitle}</DialogDescription>
            </div>
            <Tooltip content={tt.common.close} shortcut="Esc">
              <Button variant="ghost" size="icon-sm" onClick={onClose} aria-label={tt.common.close}><X className="h-4 w-4" /></Button>
            </Tooltip>
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto px-4 py-4">
            {state.kind === "loading" && (
              <div className="space-y-3"><Skeleton className="h-6 w-2/3" /><Skeleton className="h-24 w-full rounded-xl" /><Skeleton className="h-10 w-1/2" /></div>
            )}
            {state.kind === "missing" && <div className="mt-6 rounded-xl bg-stone-50 px-4 py-6 text-center text-xs leading-relaxed text-stone-500">{t.notFound}</div>}
            {state.kind === "error" && <div className="mt-6 rounded-xl bg-stone-50 px-4 py-6 text-center text-xs leading-relaxed text-stone-500">{state.message}</div>}
            {state.kind === "ok" && (
              <SessionApprovalCard
                key={state.proposal.id} proposal={state.proposal} domainLabel={domLabel} compact
                onUpdated={onUpdated} onToast={onToast} onTodoChanged={onTodoChanged}
              />
            )}
          </div>
        </SheetContent>
      )}
    </Dialog>
  );
}
