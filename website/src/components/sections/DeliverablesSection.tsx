import { useState } from "react";
import { Check, ChevronRight } from "lucide-react";
import { ChannelIcon } from "../BrandIcons";
import type { SiteCopy } from "../../i18n/copy";
import { cn } from "../../utils/cn";

export function DeliverablesSection({
  copy,
}: {
  copy: SiteCopy["deliverables"];
}) {
  const [activeIndex, setActiveIndex] = useState<number>(0);
  const active = copy.cards[activeIndex] ?? copy.cards[0];

  return (
    <section id="deliverables" className="border-b border-line-subtle">
      <div className="mx-auto max-w-6xl px-4 py-16 sm:px-8 sm:py-24">
        <div className="max-w-2xl">
          <h2 className="section-heading text-2xl font-bold text-ink sm:text-3xl">
            {copy.heading}
          </h2>
          <p className="mt-3 text-base text-ink-secondary">{copy.subheading}</p>
        </div>

        {/* Hairline split layout: Left scenario selector, Right live before/trace/after workbench */}
        <div className="mt-10 grid grid-cols-1 border-t border-line lg:grid-cols-[360px_minmax(0,1fr)]">
          {/* Left selector list (borderless on canvas, separated by hairlines) */}
          <div
            role="tablist"
            aria-label={copy.heading}
            className="divide-y divide-line border-b border-line lg:border-r lg:border-b-0"
          >
            {copy.cards.map((card, idx) => {
              const selected = idx === activeIndex;
              return (
                <button
                  key={card.title}
                  type="button"
                  role="tab"
                  aria-selected={selected}
                  onClick={() => setActiveIndex(idx)}
                  className={cn(
                    "flex w-full flex-col items-start gap-1.5 px-4 py-5 text-left transition-colors sm:px-5",
                    selected ? "bg-panel" : "hover:bg-page-subtle"
                  )}
                >
                  <span
                    className={cn(
                      "font-mono text-xs font-medium",
                      selected ? "text-brand-ink" : "text-ink-muted"
                    )}
                  >
                    {card.tag}
                  </span>
                  <span className="flex w-full items-center justify-between gap-2 text-base font-semibold text-ink">
                    <span>{card.title}</span>
                    <ChevronRight
                      aria-hidden="true"
                      className={cn(
                        "h-4 w-4 shrink-0 transition-transform",
                        selected ? "translate-x-0.5 text-brand" : "text-ink-subtle"
                      )}
                    />
                  </span>
                  <p className="text-sm leading-relaxed text-ink-secondary">
                    {card.description}
                  </p>
                </button>
              );
            })}
          </div>

          {/* Right deliverable preview stage (single clean container, no nested box-in-box) */}
          <div className="flex flex-col justify-between bg-panel p-5 sm:p-8">
            <div className="space-y-6">
              {/* 1. Inbound signal */}
              <div className="border-b border-line-subtle pb-5">
                <div className="flex items-center gap-2 text-xs text-ink-muted">
                  <ChannelIcon kind={active.source} size={15} />
                  <span className="font-semibold text-ink">{active.sender}</span>
                  <span aria-hidden="true">·</span>
                  <span>{active.channel}</span>
                </div>
                <p className="mt-2 text-base text-ink">{active.inbound}</p>
              </div>

              {/* 2. Compact execution trace */}
              <div className="border-b border-line-subtle pb-5">
                <div className="text-xs font-medium text-ink-muted">
                  Zeno Trace
                </div>
                <ul className="mt-2.5 space-y-2">
                  {active.trace.map((line) => (
                    <li
                      key={line}
                      className="flex items-center gap-2.5 font-mono text-xs text-ink-secondary"
                    >
                      <Check className="h-3.5 w-3.5 shrink-0 text-ok" aria-hidden="true" />
                      <span>{line}</span>
                    </li>
                  ))}
                </ul>
              </div>

              {/* 3. Deliverable draft / proposal */}
              <div>
                <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                  <span className="font-semibold text-ink">{active.artifactLabel}</span>
                  <span className="rounded bg-pill px-2 py-0.5 font-mono text-ink-secondary">
                    {active.artifactMeta}
                  </span>
                </div>
                <p className="mt-2.5 text-sm leading-relaxed text-ink">
                  {active.artifactBody}
                </p>
              </div>
            </div>

            {/* Single primary action + neutral secondary action */}
            <div className="mt-8 flex flex-wrap items-center gap-2.5 border-t border-line-subtle pt-4">
              <a
                href="#quickstart"
                className="inline-flex h-8 items-center gap-1.5 rounded-lg bg-brand px-3.5 text-xs font-medium text-on-brand transition-colors hover:bg-brand-hover"
              >
                <kbd className="rounded bg-on-brand/20 px-1 font-mono text-xs">1</kbd>
                <span>{active.actionPrimary}</span>
              </a>
              <span className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-line bg-elevated px-3 text-xs font-medium text-ink-secondary">
                <kbd className="font-mono text-xs text-ink-muted">2</kbd>
                <span>{active.actionSecondary}</span>
              </span>
            </div>
          </div>
        </div>
      </div>
    </section>
  );
}
