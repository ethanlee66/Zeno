import { useState } from "react";
import { Archive, Ellipsis, History, Scissors } from "lucide-react";
import { useT } from "../../i18n";
import { Button, Popover, PopoverContent, PopoverTrigger, Switch } from "../ui";

/** "⋯" menu of the memory toolbar: the less frequent actions. `onSplit` is absent when no line of the scope can be split. */
export function MemoryMoreMenu({ showArchived, onShowArchived, onHistory, onSplit }: {
  showArchived: boolean; onShowArchived: (on: boolean) => void; onHistory: () => void; onSplit?: () => void;
}) {
  const tp = useT().memory.panel;
  const [open, setOpen] = useState(false);
  const item = (Icon: typeof History, label: string, hint: string, act: () => void) => (
    <button
      type="button"
      onClick={() => { setOpen(false); act(); }}
      className="flex w-full items-start gap-2.5 rounded-lg px-2.5 py-2 text-left text-stone-700 transition hover:bg-stone-50 hover:text-stone-900"
    >
      <Icon className="mt-0.5 h-3.5 w-3.5 shrink-0 text-stone-400" />
      <span className="min-w-0 flex-1">
        <span className="block text-xs font-medium">{label}</span>
        <span className="mt-0.5 block text-2xs text-stone-400">{hint}</span>
      </span>
    </button>
  );
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button size="md" aria-label={tp.more} className={`relative w-8 px-0 ${showArchived ? "border-brand-border bg-brand-tint text-brand-ink" : ""}`}>
          <Ellipsis className="h-4 w-4" />
          {showArchived && <span aria-hidden="true" className="absolute -right-0.5 -top-0.5 h-2 w-2 rounded-full bg-brand" />}
        </Button>
      </PopoverTrigger>
      <PopoverContent align="end" className="w-64 p-1.5">
        <div className="space-y-0.5">
          {item(History, tp.history, tp.historyTip, onHistory)}
          <div className="flex items-center gap-2.5 rounded-lg px-2.5 py-2 hover:bg-stone-50">
            <Archive className="h-3.5 w-3.5 shrink-0 text-stone-400" />
            <Switch
              checked={showArchived} onCheckedChange={onShowArchived} label={tp.showArchived}
              className="flex-1 flex-row-reverse [&_label]:flex-1 [&_label]:font-medium [&_label]:text-stone-700"
            />
          </div>
          {onSplit && item(Scissors, tp.splitMenu, tp.splitMenuHint, onSplit)}
        </div>
        <p className="mt-1.5 border-t border-stone-100 px-2.5 pb-1 pt-2 text-2xs text-stone-400">{tp.helpTip}</p>
      </PopoverContent>
    </Popover>
  );
}
