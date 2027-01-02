import { ArrowUpRight } from "lucide-react";
import { useT } from "../../i18n";
import { Button, Tooltip } from "../ui";
import { LineCounts } from "./LineCounts";
import type { CodeChanges } from "./useCodeChanges";

/** Top-bar button that opens the changes; nothing while there are none. */
export function ChangesButton({ changes }: { changes: CodeChanges }) {
  const t = useT().changes;
  if (!changes.available) return null;
  return (
    <Tooltip content={t.openTip} side="bottom">
      <Button variant="secondary" size="xs" onClick={changes.show}>
        {t.changes}
        {changes.totals.files > 0 && <span className="tabular-nums text-stone-500">{changes.totals.files}</span>}
        <ArrowUpRight className="h-3.5 w-3.5 text-stone-400" aria-hidden="true" />
      </Button>
    </Tooltip>
  );
}

/** Last line of a session that changed code and is not running. */
export function ChangesRow({ changes, onBranch, onShown }: { changes: CodeChanges; /** Others work on the same branch. */ onBranch?: boolean; onShown?: (el: HTMLElement | null) => void }) {
  const t = useT().changes;
  if (changes.totals.files === 0 || changes.running) return null;
  return (
    <button
      ref={onShown}
      type="button"
      onClick={changes.show}
      className="flex w-full items-center gap-2.5 rounded-xl border border-line px-3 py-2 text-left text-sm text-ink transition hover:bg-hover-2 focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
    >
      <span className="min-w-0 flex-1">{(onBranch ? t.changedOnBranch : t.changed)(changes.totals.files)} <LineCounts {...changes.totals} /></span>
      <span className="inline-flex shrink-0 items-center gap-0.5 text-xs text-ink-3">{t.view}<ArrowUpRight className="h-3.5 w-3.5" aria-hidden="true" /></span>
    </button>
  );
}
