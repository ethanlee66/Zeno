import { useState } from "react";
import { ArrowRight, Check, ChevronDown, FolderGit2, Loader2 } from "lucide-react";
import { useT } from "../../i18n";
import type { TodoCard } from "../../types";
import { cn } from "../../utils/cn";
import { renderInlineRich } from "../../utils/richText";
import { actionTarget } from "../../utils/todoCard";
import { Button, Collapsible, Tooltip } from "../ui";

type CardAction = TodoCard["actions"][number];

/** The repository and the files in it, on one line. */
export function RepoFiles({ repo, files, more = 0 }: { repo: string; files: string[]; more?: number }) {
  const tc = useT().todos.card;
  return (
    <span className="flex min-w-0 items-center gap-1.5 text-xs text-ink-3">
      <FolderGit2 className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
      <span className="shrink-0">{repo}</span>
      {files.length > 0 && <span className="min-w-0 truncate" title={files.join("\n")}>{files.join(" · ")}</span>}
      {more > 0 && <span className="shrink-0 tabular-nums">{tc.moreFiles(more)}</span>}
    </span>
  );
}

function ActionRow({ action, disabled, starting, onStart }: { action: CardAction; disabled: boolean; starting: boolean; onStart: () => void }) {
  const tc = useT().todos.card;
  const [open, setOpen] = useState(false);
  const { repo, files } = actionTarget(action);
  const used = Boolean(action.used_at);
  return (
    <li>
      <div className="flex items-center gap-1">
        <button
          type="button"
          disabled={disabled || used}
          onClick={onStart}
          className={cn(
            "group inline-flex max-w-full min-w-0 items-center gap-3 rounded-lg border px-3.5 py-2 text-left transition focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none",
            used ? "border-line" : "border-line-strong bg-surface enabled:hover:bg-hover enabled:active:scale-[0.99]",
          )}
        >
          <span className="min-w-0 space-y-0.5">
            <span className={cn("block text-sm break-words", used ? "text-ink-3" : "text-ink")}>{action.text}</span>
            {repo && <RepoFiles repo={repo} files={files} />}
          </span>
          {used ? <Check className="h-4 w-4 shrink-0 text-ink-3" role="img" aria-label={tc.actionUsed} />
            : starting ? <Loader2 className="h-4 w-4 shrink-0 animate-spin text-ink-3" aria-hidden="true" />
              : <ArrowRight className="h-4 w-4 shrink-0 text-ink-3 transition-transform group-enabled:group-hover:translate-x-0.5" aria-hidden="true" />}
        </button>
        <Tooltip content={tc.instruction}>
          <Button variant="ghost" size="icon-sm" aria-label={tc.instruction} aria-expanded={open} onClick={() => setOpen((v) => !v)} className="text-ink-3">
            <ChevronDown className={cn("h-3.5 w-3.5 transition-transform", open && "rotate-180")} />
          </Button>
        </Tooltip>
      </div>
      <Collapsible open={open} mountOnFirstOpen>
        <p className="pt-2 pb-1 text-sm leading-[1.7] break-words whitespace-pre-wrap text-ink-2">{renderInlineRich(action.prompt)}</p>
      </Collapsible>
    </li>
  );
}

/** What Zeno can take over. A click sends the complete instruction, which can be read first. */
export function TodoCardActions({ actions, busy, onAction }: { actions: CardAction[]; busy: boolean; onAction: (id: string) => Promise<void> }) {
  const [starting, setStarting] = useState<string | null>(null);

  async function start(id: string) {
    setStarting(id);
    try { await onAction(id); } finally { setStarting(null); }
  }

  return (
    <ul className="space-y-2">
      {actions.filter((a) => a.text.trim()).map((a) => (
        <ActionRow key={a.id} action={a} disabled={busy} starting={starting === a.id} onStart={() => void start(a.id)} />
      ))}
    </ul>
  );
}
