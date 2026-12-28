import { useState } from "react";
import { ArrowRight, Check, ChevronDown, FolderGit2, Loader2 } from "lucide-react";
import { useT } from "../../i18n";
import type { TodoCard } from "../../types";
import { cn } from "../../utils/cn";
import { renderInlineRich } from "../../utils/richText";
import { actionTarget } from "../../utils/todoCard";
import { Collapsible, Tooltip } from "../ui";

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

function ActionIcon({ used, starting }: { used: boolean; starting: boolean }) {
  const tc = useT().todos.card;
  if (used) return <Check className="h-3.5 w-3.5 shrink-0 text-ink-3" role="img" aria-label={tc.actionUsed} />;
  if (starting) return <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin text-ink-3" aria-hidden="true" />;
  return <ArrowRight className="h-3.5 w-3.5 shrink-0 text-ink-3 transition group-enabled:group-hover:translate-x-0.5 group-enabled:group-hover:text-brand" aria-hidden="true" />;
}

function ActionRow({ action, disabled, starting, onStart }: { action: CardAction; disabled: boolean; starting: boolean; onStart: () => void }) {
  const tc = useT().todos.card;
  const [open, setOpen] = useState(false);
  const { repo, files } = actionTarget(action);
  const used = Boolean(action.used_at);
  return (
    <li className={cn("rounded-lg border transition-colors", used ? "border-line" : "zeno-card-action")}>
      <div className="flex">
        <button
          type="button"
          disabled={disabled || used}
          onClick={onStart}
          className="group flex min-w-0 flex-1 items-center gap-4 rounded-l-lg px-3 py-2 text-left focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
        >
          <span className="min-w-0 flex-1 space-y-0.5">
            <span className={cn("block text-xs font-medium break-words", used ? "text-ink-3" : "text-ink")}>{action.text}</span>
            {repo && <RepoFiles repo={repo} files={files} />}
          </span>
          <ActionIcon used={used} starting={starting} />
        </button>
        <Tooltip content={tc.instruction}>
          <button
            type="button"
            aria-label={tc.instruction}
            aria-expanded={open}
            onClick={() => setOpen((v) => !v)}
            className="flex w-8 shrink-0 items-center justify-center rounded-r-lg border-l border-line text-ink-3 transition-colors hover:text-ink focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
          >
            <ChevronDown className={cn("h-3.5 w-3.5 transition-transform", open && "rotate-180")} aria-hidden="true" />
          </button>
        </Tooltip>
      </div>
      {/* As wide as the buttons: a long instruction does not stretch them. */}
      <Collapsible open={open} mountOnFirstOpen className="w-0 min-w-full">
        <p className="border-t border-line px-3 py-2.5 text-xs leading-relaxed break-words whitespace-pre-wrap text-ink-2">{renderInlineRich(action.prompt)}</p>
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
    <ul className="grid w-fit max-w-full min-w-64 grid-cols-1 gap-2">
      {actions.filter((a) => a.text.trim()).map((a) => (
        <ActionRow key={a.id} action={a} disabled={busy} starting={starting === a.id} onStart={() => void start(a.id)} />
      ))}
    </ul>
  );
}
