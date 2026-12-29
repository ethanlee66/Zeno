import { useRef } from "react";
import { useT } from "../../i18n";
import { Button } from "../ui";
import type { EditTarget } from "./messageEdit";
import { useOwnEscape } from "./useOwnEscape";

/** Above the input while a message is being changed. A queued one says so itself, in its place in the queue. */
export function EditNotice({ target, onCancel }: { target: EditTarget; onCancel: () => void }) {
  const tt = useT(), t = tt.ask.edit;
  const ref = useRef<HTMLDivElement>(null);
  useOwnEscape(ref, onCancel);
  return (
    <div ref={ref}>
      {target.kind === "sent" && (
        <div role="status" className="flex items-start gap-2 border-b border-line px-4 py-2 text-xs leading-relaxed text-ink-2">
          <span className="min-w-0 flex-1">{t.sentNotice}{target.keepsWork && t.keepsWork}</span>
          <Button variant="ghost" size="xs" onClick={onCancel} className="-my-1">{tt.common.cancel}</Button>
        </div>
      )}
    </div>
  );
}
