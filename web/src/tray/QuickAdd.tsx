import { useRef, useState, type FormEvent } from "react";
import { SessionDictation } from "../components/voice/VoiceControls";
import { useT } from "../i18n";
import { errMsg } from "../utils/common";
import { quickAdd } from "./actions";
import { notify, todoAdded } from "./store";

export function QuickAdd() {
  const t = useT().tray;
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const input = useRef<HTMLInputElement>(null);

  async function submit(e: FormEvent) {
    e.preventDefault();
    const body = text.trim();
    if (!body || busy) return;
    setBusy(true);
    try {
      const workspace = await quickAdd(body);
      setText("");
      notify(workspace ? t.add.addedTo(workspace) : t.add.added);
      todoAdded();
    } catch (err) { notify(errMsg(err, t.actionFailed), { tone: "error" }); } finally { setBusy(false); }
  }

  return (
    <form onSubmit={submit} className="tray-add beautiful-ui flex h-10 items-center rounded-[11px] pr-1 pl-3">
      <input
        ref={input} value={text} onChange={(e) => setText(e.target.value)} placeholder={t.add.placeholder} aria-label={t.add.aria}
        className="min-w-0 flex-1 bg-transparent text-sm outline-none! placeholder:text-stone-500"
      />
      <SessionDictation setText={setText} onFocusInput={() => input.current?.focus()} onToast={notify} />
    </form>
  );
}
