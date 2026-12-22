import type { ReactNode } from "react";
import { Check } from "lucide-react";
import type { SiteCopy } from "../../i18n/copy";
import { cn } from "../../utils/cn";
import { ChannelIcon } from "../BrandIcons";

export type DeliverableCard = SiteCopy["deliverables"]["cards"][number];

/** Trace lines, then the artifact, then the actions; the inbound message is always visible. */
export const countReveals = (card: DeliverableCard) => card.trace.length + 2;

function Reveal({
  shown,
  className,
  children,
}: {
  shown: boolean;
  className?: string;
  children: ReactNode;
}) {
  return (
    <div
      className={cn(
        "transition duration-300 ease-out motion-reduce:transition-none",
        !shown && "translate-y-2 opacity-0",
        className
      )}
    >
      {children}
    </div>
  );
}

/** Hidden parts keep their space, so revealing them never moves the rest. */
export function DeliverablePreview({
  card,
  revealed,
}: {
  card: DeliverableCard;
  revealed: number;
}) {
  const artifactShown = revealed > card.trace.length;
  const actionsShown = revealed > card.trace.length + 1;

  return (
    <div className="flex h-full flex-col">
      <div className="animate-step-enter pb-4 lg:pb-5">
        <div className="flex flex-wrap items-center gap-x-2 text-xs text-ink-muted">
          <ChannelIcon kind={card.source} size={15} />
          <span className="font-semibold text-ink">{card.sender}</span>
          <span aria-hidden="true">·</span>
          <span>{card.channel}</span>
        </div>
        <p className="mt-2 text-sm text-ink lg:text-base">{card.inbound}</p>
      </div>

      <Reveal shown={revealed > 0} className="border-t border-line-subtle py-4 lg:py-5">
        <div className="text-xs font-medium text-ink-muted">Zeno Trace</div>
        <ul className="mt-2 space-y-1.5 lg:space-y-2">
          {card.trace.map((line, i) => (
            <li key={line}>
              <Reveal
                shown={revealed > i}
                className="flex items-start gap-2.5 font-mono text-xs text-ink-secondary"
              >
                <Check className="mt-0.5 h-3.5 w-3.5 shrink-0 text-ok" aria-hidden="true" />
                <span className="min-w-0 break-words">{line}</span>
              </Reveal>
            </li>
          ))}
        </ul>
      </Reveal>

      <Reveal shown={artifactShown} className="border-t border-line-subtle py-4 lg:py-5">
        <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
          <span className="font-semibold text-ink">{card.artifactLabel}</span>
          <span className="rounded bg-pill px-2 py-0.5 font-mono text-ink-secondary">
            {card.artifactMeta}
          </span>
        </div>
        <p className="mt-2 text-sm leading-relaxed text-ink">{card.artifactBody}</p>
      </Reveal>

      <Reveal
        shown={actionsShown}
        className="mt-auto flex flex-wrap items-center gap-2.5 border-t border-line-subtle pt-4"
      >
        <a
          href="#quickstart"
          tabIndex={actionsShown ? undefined : -1}
          className="inline-flex h-8 items-center gap-1.5 rounded-lg bg-brand px-3.5 text-xs font-medium text-on-brand transition-colors hover:bg-brand-hover"
        >
          <kbd className="rounded bg-on-brand/20 px-1 font-mono text-xs">1</kbd>
          <span>{card.actionPrimary}</span>
        </a>
        <span className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-line bg-elevated px-3 text-xs font-medium text-ink-secondary">
          <kbd className="font-mono text-xs text-ink-muted">2</kbd>
          <span>{card.actionSecondary}</span>
        </span>
      </Reveal>
    </div>
  );
}
