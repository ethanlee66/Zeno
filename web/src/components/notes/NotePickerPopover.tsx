import { useEffect, useState } from "react";
import { BookMarked, Check, FileText, Search } from "lucide-react";
import { useT } from "../../i18n";
import { listDomainNotes, type NoteListItem } from "../../notesApi";
import { errMsg } from "../../utils/common";
import { formatBytes } from "../ask/chatAttachments";
import { Button, Input, Popover, PopoverContent, PopoverTrigger, Skeleton } from "../ui";

interface NotePickerPopoverProps {
  domain: string;
  disabled?: boolean;
  selectedPaths: Set<string>;
  onSelect: (note: NoteListItem) => void;
}

/** Domain-scoped Obsidian note picker for attaching local notes to a task session's `inputs/`. */
export function NotePickerPopover({ domain, disabled, selectedPaths, onSelect }: NotePickerPopoverProps) {
  const tp = useT().notes.picker;
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [notes, setNotes] = useState<NoteListItem[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open || !domain) return;
    let cancelled = false;
    const timer = window.setTimeout(() => {
      setLoading(true);
      setError(null);
      listDomainNotes(domain, query.trim(), 40)
        .then((res) => { if (!cancelled) setNotes(res.notes ?? []); })
        .catch((err) => { if (!cancelled) setError(errMsg(err, tp.loadFailed)); })
        .finally(() => { if (!cancelled) setLoading(false); });
    }, query ? 180 : 0);
    return () => { cancelled = true; window.clearTimeout(timer); };
  }, [open, domain, query, tp.loadFailed]);

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button variant="secondary" size="sm" disabled={disabled}>
          <BookMarked className="h-3.5 w-3.5" aria-hidden="true" />
          {tp.button}
        </Button>
      </PopoverTrigger>
      <PopoverContent align="end" side="top" className="w-80 space-y-2 p-2.5">
        <div className="text-xs font-semibold text-stone-800">{tp.title}</div>
        <div className="relative">
          <Search className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-stone-400" aria-hidden="true" />
          <Input
            size="sm"
            value={query}
            placeholder={tp.searchPlaceholder}
            aria-label={tp.searchPlaceholder}
            className="pl-8"
            onChange={(e) => setQuery(e.target.value)}
          />
        </div>
        {error && <p className="text-xs text-rose-600">{error}</p>}
        <div className="max-h-56 overflow-y-auto">
          {loading ? (
            <div className="space-y-1.5 py-1">
              <Skeleton className="h-7 w-full" />
              <Skeleton className="h-7 w-full" />
            </div>
          ) : notes.length === 0 ? (
            <p className="py-4 text-center text-xs text-stone-400">{tp.empty}</p>
          ) : (
            <ul className="space-y-0.5">
              {notes.map((n) => {
                const picked = selectedPaths.has(n.abs_path);
                return (
                  <li key={n.rel_path}>
                    <button
                      type="button"
                      disabled={picked}
                      onClick={() => onSelect(n)}
                      className="flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left transition hover:bg-stone-100 disabled:opacity-55"
                    >
                      <FileText className="h-3.5 w-3.5 shrink-0 text-stone-400" aria-hidden="true" />
                      <div className="min-w-0 flex-1">
                        <div className="truncate text-xs font-medium text-stone-800">{n.title}</div>
                        <div className="truncate font-mono text-2xs text-stone-400">{n.rel_path}</div>
                      </div>
                      {picked ? (
                        <span className="inline-flex shrink-0 items-center gap-0.5 text-2xs text-emerald-700">
                          <Check className="h-3 w-3" aria-hidden="true" />{tp.added}
                        </span>
                      ) : (
                        <span className="shrink-0 text-2xs tabular-nums text-stone-400">{formatBytes(n.size)}</span>
                      )}
                    </button>
                  </li>
                );
              })}
            </ul>
          )}
        </div>
      </PopoverContent>
    </Popover>
  );
}
