import { useState } from "react";
import { Calendar, X } from "lucide-react";
import { Button, Calendar as DateCalendar, Popover, PopoverContent, PopoverTrigger } from "../ui";

export function ExpiryDatePicker({ value, label, clearLabel, onChange }: {
  value: string; label: string; clearLabel: string; onChange: (v: string) => void;
}) {
  const [open, setOpen] = useState(false);
  return (
    <div className="flex items-center gap-1">
      <Popover open={open} onOpenChange={setOpen}>
        <PopoverTrigger asChild>
          <Button variant={value ? "secondary" : "ghost"} size="sm" className={value ? "font-mono tabular-nums" : "text-stone-500"} aria-label={label}>
            <Calendar className="h-3.5 w-3.5" />{value || label}
          </Button>
        </PopoverTrigger>
        <PopoverContent align="start" className="w-[272px]">
          <DateCalendar value={value} onChange={(d) => { onChange(d); setOpen(false); }} />
        </PopoverContent>
      </Popover>
      {value && (
        <Button variant="ghost" size="icon-xs" aria-label={clearLabel} onClick={() => onChange("")}>
          <X className="h-3.5 w-3.5" />
        </Button>
      )}
    </div>
  );
}
