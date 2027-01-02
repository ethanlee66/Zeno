import { useState } from "react";
import { sendSessionMessage } from "../../../api";
import type { CrewDelivery as Delivery } from "../../../crewTypes";
import { useT } from "../../../i18n";
import { errMsg } from "../../../utils/common";
import type { ToastFn } from "../../../utils/useTodoActions";
import { openChangesWindow } from "../../changes/changesWindow";
import { Button, type ConfirmOptions } from "../../ui";
import { TopicDot } from "../TopicStatus";

/**
 * Under the lead's last reply once a job is done. "Open PR" is the owner's own message to the member that changed code
 * last: that, and nothing else, unlocks its push.
 */
export function CrewDelivery({ delivery, repo, disabled, title, member, confirm, onSent, onOpenMember, onToast }: {
  delivery: Delivery; title: string;
  /** Named when the crew has several. */
  repo?: string;
  /** Another repository is being pushed: one at a time. */
  disabled?: boolean;
  /** Name of the member that gets the message. */
  member: string;
  confirm: (options: ConfirmOptions) => Promise<boolean>; onSent: () => void; onOpenMember: () => void; onToast: ToastFn;
}) {
  const tt = useT(), t = tt.crews;
  const [sending, setSending] = useState(false);
  const scope = { domain: delivery.domain, proposalId: delivery.proposal_id };
  const openPr = async () => {
    const description = delivery.branch ? t.prDesc(member, delivery.branch) : t.prDescNoBranch(member);
    if (!await confirm({ title: t.prTitle, description, confirmText: t.prConfirm, cancelText: tt.common.cancel })) return;
    setSending(true);
    try {
      await sendSessionMessage({ scope, message: t.prMessage });
      onSent();
    } catch (err) {
      onToast(errMsg(err, t.prFailed), { tone: "error" });
    } finally {
      setSending(false);
    }
  };
  const { sent } = delivery;
  return (
    <div className="flex flex-wrap items-center gap-2 pt-1">
      {repo && <span className="w-36 shrink-0 truncate text-xs text-ink-3" title={repo}>{repo}</span>}
      {!sent && <Button variant="primary" size="sm" loading={sending} disabled={disabled} onClick={() => void openPr()}>{t.openPr}</Button>}
      {sent?.running && <Button variant="secondary" size="sm" onClick={onOpenMember}><TopicDot status="running" />{t.pushing(member)}</Button>}
      {sent && !sent.running && (sent.url
        ? <Button variant="primary" size="sm" onClick={() => window.open(sent.url!, "_blank", "noopener")}>{t.viewPr}</Button>
        : <Button variant="secondary" size="sm" onClick={onOpenMember}>{t.seeReply(member)}</Button>)}
      <Button variant="secondary" size="sm" onClick={() => void openChangesWindow(scope, title).then((ok) => { if (!ok) onToast(tt.changes.windowFailed, { tone: "error" }); })}>{t.seeChanges}</Button>
    </div>
  );
}
