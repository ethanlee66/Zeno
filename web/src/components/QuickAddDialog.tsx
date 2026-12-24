import { useEffect, useState, type FormEvent } from "react";
import { CalendarClock, X } from "lucide-react";
import { addTodo } from "../api";
import { isSingleSpace, useDomains } from "../domains";
import { useT } from "../i18n";
import type { DomainId, DomainScope } from "../types";
import { errMsg } from "../utils/common";
import type { ToastFn } from "../utils/useTodoActions";
import { Button, Calendar, Dialog, DialogContent, DialogDescription, DialogTitle, Input, Kbd, Popover, PopoverContent, PopoverTrigger, SegmentedControl, Select, TimePicker, type SegmentedOption, type SelectOption } from "./ui";

type PrioVal = "P0" | "P1" | "P2" | "";
type SectionVal = "triage" | "active" | "later";

const dot = (c: string) => <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${c}`} />;
const SECTIONS: SectionVal[] = ["triage", "active", "later"];

export function QuickAddDialog({ open, domainScope, onClose, onChanged, onToast }: {
  open: boolean; domainScope: DomainScope; onClose: () => void; onChanged: () => void; onToast: ToastFn;
}) {
  const domains = useDomains();
  const t = useT();
  const tq = t.todos.quickAdd;
  const PRIO_OPTIONS: SegmentedOption<PrioVal>[] = [
    { value: "P0", label: <>{dot("bg-rose-500")}P0</> }, { value: "P1", label: <>{dot("bg-amber-500")}P1</> },
    { value: "P2", label: <>{dot("bg-stone-400")}P2</> }, { value: "", label: tq.normal },
  ];
  // `value` is the todo section key sent to the backend; only the label is localized.
  const SECTION_OPTIONS: SegmentedOption<SectionVal>[] = SECTIONS.map((s) => ({ value: s, label: tq.section[s] }));
  const [domain, setDomain] = useState<DomainId>(domains.defaultId);
  const [prio, setPrio] = useState<PrioVal>("P1");
  const [section, setSection] = useState<SectionVal>("triage");
  const [text, setText] = useState("");
  const [dueDate, setDueDate] = useState("");
  const [dueTime, setDueTime] = useState("");
  const [dueOpen, setDueOpen] = useState(false);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (!open) return;
    setDomain(domainScope !== "all" && domains.byId[domainScope] ? domainScope : domains.defaultId);
    setPrio("P1"); setSection("triage"); setText(""); setDueDate(""); setDueTime(""); setDueOpen(false); setBusy(false);
  }, [open]);

  // Single-space mode: no domain row; the to-do lands in the default domain.
  const single = isSingleSpace(domains.list);
  const domainOptions: SelectOption<DomainId>[] = domains.list.map((d) => ({ value: d.id, label: d.short_label, dotColor: d.color }));
  const due = dueDate ? (dueTime ? `${dueDate}T${dueTime}` : dueDate) : "";

  async function submit(e: FormEvent) {
    e.preventDefault();
    const body = text.trim();
    if (!body || !domain || busy) return;
    setBusy(true);
    try {
      await addTodo({ domain, section, priority: prio, text: body, ...(due ? { due } : {}) });
      onClose(); onChanged(); onToast(single ? tq.addedPlain : tq.added(domains.shortOf(domain)));
    } catch (err) { onToast(errMsg(err, tq.failed), { tone: "error" }); } finally { setBusy(false); }
  }

  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()}>
      <DialogContent className="max-w-md" aria-label={tq.title}>
        <form onSubmit={submit} className="p-5">
          <DialogTitle className="text-base font-semibold text-stone-900">{tq.title}</DialogTitle>
          <DialogDescription className="sr-only">{single ? tq.descPlain : tq.desc}</DialogDescription>
          <Input autoFocus value={text} onChange={(e) => setText(e.target.value)} placeholder={tq.placeholder} aria-label={tq.contentAria} wrapperClassName="mt-4" />
          <div className="mt-4 grid grid-cols-[3.5rem_1fr] items-center gap-x-3 gap-y-2.5 text-xs">
            {!single && (
              <>
                <span className="font-medium text-stone-500">{tq.domain}</span>
                <div><Select value={domain} onValueChange={setDomain} options={domainOptions} aria-label={tq.pickDomain} /></div>
              </>
            )}
            <span className="font-medium text-stone-500">{tq.priority}</span>
            <div><SegmentedControl options={PRIO_OPTIONS} value={prio} onChange={setPrio} /></div>
            <span className="font-medium text-stone-500">{tq.sectionLabel}</span>
            <div><SegmentedControl options={SECTION_OPTIONS} value={section} onChange={setSection} /></div>
            <span className="font-medium text-stone-500">{tq.due}</span>
            <div className="flex items-center gap-1">
              <Popover open={dueOpen} onOpenChange={setDueOpen}>
                <PopoverTrigger asChild>
                  <Button variant="secondary" size="sm" className={due ? "font-mono" : "text-stone-500"}><CalendarClock className="h-3.5 w-3.5" />{due ? due.replace("T", " ") : tq.optional}</Button>
                </PopoverTrigger>
                <PopoverContent align="start" className="w-[272px] space-y-3">
                  <Calendar value={dueDate} onChange={setDueDate} />
                  <div className="space-y-1 rounded-lg bg-stone-50 p-2">
                    <div className="text-xs font-medium text-stone-500">{tq.timeOptional}</div>
                    <TimePicker value={dueTime} onChange={setDueTime} optional />
                  </div>
                  <div className="flex justify-end"><Button variant="primary" size="xs" onClick={() => setDueOpen(false)}>{tq.done}</Button></div>
                </PopoverContent>
              </Popover>
              {due && <Button variant="ghost" size="icon-xs" aria-label={tq.clearDue} className="text-stone-400" onClick={() => { setDueDate(""); setDueTime(""); }}><X className="h-3.5 w-3.5" /></Button>}
            </div>
          </div>
          <div className="mt-5 flex items-center gap-2">
            <div className="mr-auto flex items-center gap-2 text-xs text-stone-400">
              <span className="inline-flex items-center gap-1"><Kbd>↵</Kbd>{t.common.add}</span>
              <span className="inline-flex items-center gap-1"><Kbd>Esc</Kbd>{t.common.cancel}</span>
            </div>
            <Button variant="secondary" size="md" onClick={onClose}>{t.common.cancel}</Button>
            <Button type="submit" variant="primary" size="md" disabled={!text.trim() || !domain} loading={busy}>{t.common.add}</Button>
          </div>
        </form>
      </DialogContent>
    </Dialog>
  );
}
