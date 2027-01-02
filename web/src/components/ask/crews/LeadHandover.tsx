import { useState } from "react";
import { fetchHandover } from "../../../crewsApi";
import type { LeadHandover as Handover } from "../../../crewTypes";
import { useT } from "../../../i18n";
import { formatRelative } from "../../../i18n/format";
import { usePolling } from "../../../utils/usePolling";
import { MarkdownBody } from "../../MarkdownBody";
import { FOCUS } from "../ChildTopicRows";
import { ProfileField } from "./ProfileField";

/** What the lead wrote down before its engine session was replaced. */
export function LeadHandover({ crewId }: { crewId: string }) {
  const t = useT().crews;
  const [handover, setHandover] = useState<Handover | null>(null);

  usePolling(async (signal) => {
    const res = await fetchHandover(crewId, signal);
    if (!signal.aborted) setHandover(res.handover);
  }, "focus");

  if (!handover) return null;
  return (
    <ProfileField label={t.handover}>
      <div tabIndex={0} role="region" aria-label={t.handover} className={`max-h-72 overflow-y-auto rounded-lg py-1.5 ${FOCUS}`}>
        <MarkdownBody markdown={handover.text} compact className="text-sm text-ink" />
      </div>
      <p className="mt-1.5 text-xs tabular-nums text-ink-3">{formatRelative(handover.at)}</p>
    </ProfileField>
  );
}
