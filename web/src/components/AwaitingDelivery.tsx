import { useState } from "react";
import { Check, Undo2 } from "lucide-react";
import { sendBackAutoDelivery } from "../api";
import { useT } from "../i18n";
import type { TodoItem } from "../types";
import { errMsg } from "../utils/common";
import { isMacPlatform, shortcutHint } from "../utils/shortcuts";
import type { ToastFn } from "../utils/useTodoActions";
import { Button, Dialog, DialogContent, DialogTitle, SegmentedControl, Textarea, Tooltip } from "./ui";

type SendBackAction = "rework" | "manual";

/** 「待你确认交付」 actions for a todo whose full-auto task session delivered and passed review (design task-sessions.md
 *  §15.2 step 4): 确认完成 marks it done (clears the marker); 打回 sends a note back for rework or turns the card manual. */
export function AwaitingDeliveryActions({ todo, busy, onConfirm, onToast, onChanged }: {
  todo: TodoItem; busy: boolean; onConfirm: (t: TodoItem) => void; onToast?: ToastFn; onChanged?: () => void;
}) {
  const t = useT();
  const td = t.todos.detail;
  const [open, setOpen] = useState(false);
  const [note, setNote] = useState("");
  const [action, setAction] = useState<SendBackAction>("rework");
  const [sending, setSending] = useState(false);

  async function submit() {
    if (sending) return;
    setSending(true);
    try {
      await sendBackAutoDelivery({ domain: todo.domain, todo_id: todo.id, note: note.trim() || undefined, action });
      setOpen(false);
      onToast?.(action === "rework" ? td.sentBackRework : td.sentBackManual);
      onChanged?.();
    } catch (err) {
      onToast?.(errMsg(err, td.sendBackTitle), { tone: "error" });
    } finally { setSending(false); }
  }

  return (
    <>
      <Tooltip content={td.confirmDeliveryTip} shortcut={shortcutHint("toggleDone", isMacPlatform(window.zenoDesktop?.platform))}>
        <Button variant="primary" size="sm" disabled={busy} onClick={() => onConfirm(todo)}><Check className="h-3.5 w-3.5" />{td.confirmDelivery}</Button>
      </Tooltip>
      <Button variant="secondary" size="sm" disabled={busy} onClick={() => { setNote(""); setAction("rework"); setOpen(true); }}>
        <Undo2 className="h-3.5 w-3.5" />{td.sendBack}
      </Button>
      <Dialog open={open} onOpenChange={(v) => { if (!v && !sending) setOpen(false); }}>
        <DialogContent className="max-w-md p-5" aria-label={td.sendBackTitle}>
          <DialogTitle className="text-base font-semibold text-stone-900">{td.sendBackTitle}</DialogTitle>
          <p className="mt-1.5 text-xs leading-relaxed text-stone-500">{td.sendBackDesc}</p>
          <div className="mt-3 space-y-3">
            <SegmentedControl<SendBackAction> value={action} onChange={setAction}
              options={[{ value: "rework", label: td.sendBackRework }, { value: "manual", label: td.sendBackManual }]} />
            <Textarea value={note} onChange={(e) => setNote(e.target.value)} placeholder={td.sendBackPlaceholder} rows={3} maxLength={500} disabled={sending} />
          </div>
          <div className="mt-4 flex justify-end gap-2">
            <Button variant="secondary" size="md" disabled={sending} onClick={() => setOpen(false)}>{t.common.cancel}</Button>
            <Button variant="primary" size="md" loading={sending} onClick={() => void submit()}>{td.sendBackConfirm}</Button>
          </div>
        </DialogContent>
      </Dialog>
    </>
  );
}
