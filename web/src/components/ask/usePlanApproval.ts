import { useCallback, useEffect, useState } from "react";
import { ApiError, approveDesign, fetchDesign, reviseDesign } from "../../api";
import { useT } from "../../i18n";
import type { DesignResponse, DomainId } from "../../types";
import { errMsg } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";

/** A session that wrote a plan and waits for the owner. */
export interface PlanTopic { id: string; title: string; domain: DomainId; proposalId: string; }

export interface PlanApproval {
  plan: DesignResponse | null;
  loading: boolean;
  busy: "approve" | "revise" | null;
  error: string | null;
  /** The plan was replaced while the owner was reading it. */
  changed: boolean;
  approve: (note: string) => Promise<boolean>;
  revise: (note: string) => Promise<boolean>;
}

/** Loads the plan of `topic` and answers it. An approval always names the plan that was on screen. */
export function usePlanApproval(topic: PlanTopic | null, onToast?: ToastFn): PlanApproval {
  const t = useT().ask.plan;
  const [plan, setPlan] = useState<DesignResponse | null>(null);
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState<PlanApproval["busy"]>(null);
  const [error, setError] = useState<string | null>(null);
  const [changed, setChanged] = useState(false);
  const [nonce, setNonce] = useState(0);
  const domain = topic?.domain, proposalId = topic?.proposalId;

  useEffect(() => {
    if (!domain || !proposalId) { setPlan(null); return; }
    let cancelled = false;
    setLoading(true); setError(null); setPlan(null);
    fetchDesign(domain, proposalId)
      .then((res) => { if (!cancelled) setPlan(res); })
      .catch((err) => { if (!cancelled) setError(errMsg(err, t.loadFailed)); })
      .finally(() => { if (!cancelled) setLoading(false); });
    return () => { cancelled = true; };
  }, [domain, proposalId, nonce, t]);

  const answer = useCallback(async (kind: "approve" | "revise", note: string): Promise<boolean> => {
    if (!domain || !proposalId || busy) return false;
    const hash = plan?.plan_hash;
    if (kind === "approve" && !hash) return false;
    setBusy(kind); setError(null); setChanged(false);
    try {
      if (kind === "approve") await approveDesign(domain, proposalId, { expected_hash: hash!, ...(note ? { note } : {}) });
      else await reviseDesign(domain, proposalId, note);
      onToast?.(kind === "approve" ? t.approved : t.revised, { tone: "success" });
      return true;
    } catch (err) {
      if (kind === "approve" && err instanceof ApiError && err.status === 409) {
        const code = (err.data as { code?: unknown } | null)?.code;
        if (code === undefined || code === "hash_mismatch") setChanged(true);
        else onToast?.(errMsg(err, t.approveFailed), { tone: "error" });
        setNonce((n) => n + 1);
      } else setError(errMsg(err, kind === "approve" ? t.approveFailed : t.reviseFailed));
      return false;
    } finally {
      setBusy(null);
    }
  }, [busy, domain, onToast, plan, proposalId, t]);

  return {
    plan, loading, busy, error, changed,
    approve: useCallback((note) => answer("approve", note), [answer]),
    revise: useCallback((note) => answer("revise", note), [answer]),
  };
}
