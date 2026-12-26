import type { ReactNode } from "react";
import { ChevronRight } from "lucide-react";
import { useT } from "../../i18n";
import { cn } from "../../utils/cn";
import type { ToastFn } from "../../utils/useTodoActions";
import { SegmentedControl } from "../ui";
import { ChangesView } from "./ChangesView";
import { LineCounts } from "./LineCounts";
import type { CodeChanges } from "./useCodeChanges";

/** Top-bar switch between the conversation and the changes; nothing while there are no changes. */
export function ChangesSwitch({ changes }: { changes: CodeChanges }) {
  const t = useT().changes;
  if (!changes.available) return null;
  return (
    <SegmentedControl
      value={changes.open ? "changes" : "session"}
      onChange={(v) => { if (v === "changes") changes.show(); else changes.hide(); }}
      options={[{ value: "session", label: t.session }, { value: "changes", label: t.changes, count: changes.totals.files || undefined }]}
    />
  );
}

/**
 * The message area of a session, with the changes in its place while they are open. The conversation keeps its size
 * under them, so it goes on streaming, stays at its latest message and keeps the reading place.
 */
export function ChangesStage({ changes, onToast, children }: { changes: CodeChanges; onToast?: ToastFn; children: ReactNode }) {
  return (
    <div className="relative flex min-h-0 flex-1 flex-col">
      <div inert={changes.open} className={cn("flex min-h-0 flex-1 flex-col", changes.open && "invisible")}>{children}</div>
      {changes.open && <ChangesView key={changes.key} changes={changes} onToast={onToast} />}
    </div>
  );
}

/** Last line of a session that changed code and is not running. */
export function ChangesRow({ changes, onShown }: { changes: CodeChanges; onShown?: (el: HTMLElement | null) => void }) {
  const t = useT().changes;
  if (changes.totals.files === 0 || changes.running) return null;
  return (
    <button
      ref={onShown}
      type="button"
      onClick={changes.show}
      className="flex w-full items-center gap-2.5 rounded-xl border border-line px-3 py-2 text-left text-sm text-ink transition hover:bg-hover-2 focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
    >
      <span className="min-w-0 flex-1">{t.changed(changes.totals.files)} <LineCounts {...changes.totals} /></span>
      <span className="inline-flex shrink-0 items-center gap-0.5 text-xs text-ink-3">{t.view}<ChevronRight className="h-3.5 w-3.5" aria-hidden="true" /></span>
    </button>
  );
}
