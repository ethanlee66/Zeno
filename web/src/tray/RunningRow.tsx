import { useState } from "react";
import { fetchActiveChatRun, fetchSessionProposalEvents } from "../api";
import { compactPath, formatElapsedClock, resolveToolMeta } from "../components/sessionDetailHelpers";
import { RunningSpinner } from "../components/ui";
import { tr, useT } from "../i18n";
import { usePolling } from "../utils/usePolling";
import type { RunningItem } from "./types";

const POLL_MS = 5_000;
/** Only the present step is wanted, none of the events. */
const NO_EVENTS = Number.MAX_SAFE_INTEGER;

async function currentStep({ action, domain, proposalId }: RunningItem): Promise<string> {
  const t = tr().tray.running;
  if (typeof action === "object" && action.open === "chat") {
    const { run } = await fetchActiveChatRun(action.id);
    return run ? t.steps(run.steps, formatElapsedClock(run.elapsed_seconds)) : "";
  }
  if (!proposalId) return "";
  const progress = (await fetchSessionProposalEvents(domain, proposalId, NO_EVENTS, 1)).snapshot.progress;
  const label = progress?.current_label;
  if (!label) return "";
  if (label === "thinking" || label === "responding") return t[label];
  return [resolveToolMeta(label).label, compactPath(progress.current_detail ?? "")].filter(Boolean).join(" ");
}

export function RunningRow({ item }: { item: RunningItem }) {
  const t = useT().tray.running;
  const [step, setStep] = useState("");
  usePolling(async (signal) => {
    const next = await currentStep(item);
    if (!signal.aborted) setStep(next);
  }, POLL_MS);
  return (
    <button type="button" className="tray-row items-start! py-[7px]" title={item.title} onClick={() => window.zenoDesktop?.panel?.open(item.action)}>
      <RunningSpinner label={t.label} className="mt-0.5" />
      <span className="min-w-0 flex-1">
        <span className="block truncate text-sm">{item.title}</span>
        {step && <span className="block truncate text-xs text-stone-500 tabular-nums">{step}</span>}
      </span>
    </button>
  );
}
