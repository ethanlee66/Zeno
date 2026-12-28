import { ArrowUpRight } from "lucide-react";
import type { DetailSections, ParsedBackground } from "../../utils/cockpit";
import { renderInlineRich } from "../../utils/richText";
import { Tooltip } from "../ui";

const SINGLE_TIME_PREFIX_RE = /^((?:(?:20\d{2}-)?\d{1,2}-\d{1,2}\s+)?\d{1,2}:\d{2}(?:\s*[–-]\s*\d{1,2}:\d{2})?)\s+(.+)$/;

export function TodoLinks({ links }: { links: DetailSections["links"] }) {
  return (
    <div className="flex flex-wrap gap-1.5">
      {links.map((u) => (
        <Tooltip key={u.url} content={u.url}>
          <a
            href={u.url}
            target="_blank"
            rel="noreferrer"
            className="inline-flex max-w-full items-center gap-1 rounded-lg border border-line bg-inset px-2.5 py-1 text-xs font-medium text-ink-2 transition hover:bg-hover hover:text-ink"
          >
            <span className="truncate">{u.label}</span>
            <ArrowUpRight className="h-3 w-3 shrink-0 text-ink-3" />
          </a>
        </Tooltip>
      ))}
    </div>
  );
}

/** The lines written under a to-do: a timeline when they carry times, otherwise text or a list. */
export function TodoBriefing({ parsed, onMsg }: { parsed: ParsedBackground; onMsg: (id: string) => void }) {
  if (parsed.mode === "timeline") {
    return (
      <ol className="space-y-0">
        {parsed.entries.map((entry, idx) => (
          <li key={idx} className="relative flex gap-3 pb-2.5 last:pb-0">
            {idx < parsed.entries.length - 1 && (
              <span aria-hidden="true" className="absolute top-[13px] bottom-0 left-[5px] w-px bg-line-strong" />
            )}
            <span
              aria-hidden="true"
              className={`relative mt-[7px] h-[11px] w-[11px] shrink-0 rounded-full border-2 border-surface ${
                entry.emphasis ? "bg-brand" : "bg-stone-300"
              }`}
            />
            <div className="min-w-0 flex-1 space-y-0.5">
              {entry.time && (
                <div className={`text-xs tabular-nums leading-none ${entry.emphasis ? "font-semibold text-accent-ink" : "text-ink-3"}`}>
                  {entry.time}
                </div>
              )}
              <p className={`text-sm leading-[1.68] break-words ${entry.emphasis ? "font-medium text-ink" : "text-ink-2"}`}>
                {renderInlineRich(entry.body, onMsg)}
              </p>
            </div>
          </li>
        ))}
      </ol>
    );
  }
  if (parsed.paragraphs.length === 1) {
    const timed = parsed.paragraphs[0].match(SINGLE_TIME_PREFIX_RE);
    return (
      <p className="text-sm leading-[1.7] text-ink break-words">
        {timed && <span className="mr-2 font-mono text-xs tabular-nums text-ink-3">{timed[1]}</span>}
        {renderInlineRich(timed ? timed[2] : parsed.paragraphs[0], onMsg)}
      </p>
    );
  }
  return (
    <ul className="space-y-1.5 text-sm leading-[1.7] text-ink">
      {parsed.paragraphs.map((b, i) => (
        <li key={i} className="flex items-start gap-2.5">
          <span className="mt-[9px] h-1.5 w-1.5 shrink-0 rounded-full bg-stone-300" aria-hidden="true" />
          <span className="min-w-0 break-words">{renderInlineRich(b, onMsg)}</span>
        </li>
      ))}
    </ul>
  );
}
