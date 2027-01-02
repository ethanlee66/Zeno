import { useState } from "react";
import { X } from "lucide-react";
import { fetchNotes, forgetNote } from "../../../crewsApi";
import type { MemberNote } from "../../../crewTypes";
import { useT } from "../../../i18n";
import { errMsg } from "../../../utils/common";
import { usePolling } from "../../../utils/usePolling";
import type { ToastFn } from "../../../utils/useTodoActions";
import { Button, Tooltip } from "../../ui";
import { ProfileField } from "./ProfileField";

/** What a member learned in earlier jobs. Deleting one works at once; it is no part of the profile's unsaved changes. */
export function MemberNotes({ crewId, memberId, onToast }: { crewId: string; memberId: string; onToast: ToastFn }) {
  const t = useT().crews;
  const [notes, setNotes] = useState<MemberNote[]>([]);
  const [forgetting, setForgetting] = useState<string | null>(null);

  usePolling(async (signal) => {
    const res = await fetchNotes(crewId, memberId, signal);
    if (!signal.aborted) setNotes(res.notes);
  }, "focus");

  const forget = async (id: string) => {
    setForgetting(id);
    try {
      setNotes((await forgetNote(crewId, memberId, id)).notes);
    } catch (err) {
      onToast(errMsg(err, t.forgetFailed), { tone: "error" });
    } finally {
      setForgetting(null);
    }
  };

  if (!notes.length) return null;
  return (
    <ProfileField label={t.notes}>
      <ul>
        {notes.map((note) => (
          <li key={note.id} className="flex items-start gap-1">
            <p className="min-w-0 flex-1 break-words py-1.5 text-sm text-ink">{note.text}</p>
            <Tooltip content={t.forgetNote}>
              <Button variant="danger-ghost" size="icon-xs" className="mt-1" aria-label={t.forgetNote} disabled={forgetting !== null} onClick={() => void forget(note.id)}>
                <X className="h-3.5 w-3.5" aria-hidden="true" />
              </Button>
            </Tooltip>
          </li>
        ))}
      </ul>
    </ProfileField>
  );
}
