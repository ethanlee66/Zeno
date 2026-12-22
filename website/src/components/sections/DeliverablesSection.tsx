import { useLayoutEffect, useRef, useState } from "react";
import { scrollToTrackProgress, usePinnable, useTrackProgress } from "../../hooks/useScrollStage";
import { useStageFits } from "../../hooks/useStageFits";
import type { SiteCopy } from "../../i18n/copy";
import { clamp01 } from "../../utils/ease";
import { cn } from "../../utils/cn";
import { countReveals, DeliverablePreview } from "./DeliverablePreview";

/** Share of a card's scroll range at which its first and last parts appear. */
const FIRST_REVEAL = 0.14;
const LAST_REVEAL = 0.7;
/** Where a click lands: everything shown, next card still some way off. */
const COMPLETE_AT = 0.85;

function revealedAt(local: number, total: number): number {
  const slot = (LAST_REVEAL - FIRST_REVEAL) / (total - 1);
  return Math.min(total, Math.max(0, Math.floor((local - FIRST_REVEAL) / slot) + 1));
}

export function DeliverablesSection({ copy }: { copy: SiteCopy["deliverables"] }) {
  const fits = useStageFits(830, 640);
  const pinned = usePinnable() && fits;
  const trackRef = useRef<HTMLDivElement>(null);
  const stageRef = useRef<HTMLDivElement>(null);
  const lineRef = useRef<HTMLDivElement>(null);
  const itemRefs = useRef<Array<HTMLLIElement | null>>([]);
  const itemTops = useRef<number[]>([]);

  const [activeIndex, setActiveIndex] = useState(0);
  const [revealed, setRevealed] = useState(0);
  const cardCount = copy.cards.length;
  const active = copy.cards[activeIndex] ?? copy.cards[0];

  useTrackProgress(trackRef, stageRef, pinned, (progress) => {
    const index = Math.min(cardCount - 1, Math.floor(progress * cardCount));
    const local = clamp01(progress * cardCount - index);
    setActiveIndex(index);
    setRevealed(revealedAt(local, countReveals(copy.cards[index])));
    if (lineRef.current) lineRef.current.style.transform = `scaleY(${progress})`;
  });

  // Moving the description reflows the list; slide the titles from where they were.
  useLayoutEffect(() => {
    const previous = itemTops.current;
    itemTops.current = itemRefs.current.map((item) => item?.offsetTop ?? 0);
    if (!pinned) return;
    itemRefs.current.forEach((item, i) => {
      const delta = (previous[i] ?? 0) - itemTops.current[i];
      if (!item || previous.length === 0 || delta === 0) return;
      item.animate([{ transform: `translateY(${delta}px)` }, { transform: "none" }], {
        duration: 280,
        easing: "cubic-bezier(0.16, 1, 0.3, 1)",
      });
    });
  }, [activeIndex, pinned]);

  const selectCard = (index: number) => {
    const track = trackRef.current;
    const stage = stageRef.current;
    if (pinned && track && stage) {
      scrollToTrackProgress(track, stage, (index + COMPLETE_AT) / cardCount);
    } else {
      setActiveIndex(index);
    }
  };

  return (
    <section id="deliverables" className="border-b border-line-subtle">
      <div ref={trackRef} className={pinned ? "h-[370svh]" : undefined}>
        <div
          ref={stageRef}
          className={pinned ? "sticky top-14 h-[calc(100svh-3.5rem)] overflow-clip" : undefined}
        >
          <div
            className={cn(
              "mx-auto flex max-w-6xl flex-col justify-center gap-4 px-4 sm:px-8 lg:gap-8",
              pinned ? "h-full py-4 lg:py-8" : "py-16 sm:py-24"
            )}
          >
            <div className="max-w-3xl">
              <h2 className="section-heading text-2xl font-bold text-ink sm:text-3xl">
                {copy.heading}
              </h2>
              <p
                className={cn(
                  "mt-3 text-base text-ink-secondary",
                  pinned && "max-lg:hidden [@media(max-height:700px)]:hidden"
                )}
              >
                {copy.subheading}
              </p>
            </div>

            <div
              className={cn(
                "flex flex-col border-y border-line lg:grid lg:grid-cols-[minmax(0,2fr)_minmax(0,3fr)]",
                pinned && "min-h-0 flex-1 max-lg:max-h-[40rem] lg:max-h-[31rem]"
              )}
            >
              <div className="relative flex flex-col border-line max-lg:border-b lg:border-r">
                <ul
                  aria-label={copy.heading}
                  className="relative flex flex-1 flex-col divide-y divide-line"
                >
                  {copy.cards.map((card, i) => {
                    const selected = i === activeIndex;
                    return (
                      <li
                        key={card.title}
                        ref={(el) => {
                          itemRefs.current[i] = el;
                        }}
                        className={cn("flex", (selected || !pinned) && "lg:flex-1")}
                      >
                        <button
                          type="button"
                          aria-current={selected ? "true" : undefined}
                          onClick={() => selectCard(i)}
                          className="flex w-full flex-col items-start gap-1 py-2.5 pr-2 pl-4 text-left lg:gap-1.5 lg:py-5 lg:pr-8 lg:pl-6"
                        >
                          <span
                            className={cn(
                              "text-xs font-medium transition-colors",
                              pinned && "max-lg:hidden",
                              selected ? "text-brand-ink" : "text-ink-muted"
                            )}
                          >
                            {card.tag}
                          </span>
                          <span
                            className={cn(
                              "text-sm font-semibold transition-colors lg:text-lg",
                              selected ? "text-ink" : "text-ink-muted hover:text-ink"
                            )}
                          >
                            {card.title}
                          </span>
                          {(selected || !pinned) && (
                            <span
                              className={cn(
                                "text-sm leading-relaxed text-ink-secondary",
                                pinned && "animate-step-enter max-lg:hidden"
                              )}
                            >
                              {card.description}
                            </span>
                          )}
                        </button>
                      </li>
                    );
                  })}
                </ul>
                {pinned && (
                  <div aria-hidden="true" className="absolute inset-y-0 left-0 w-0.5 bg-line">
                    <div ref={lineRef} className="h-full origin-top [transform:scaleY(0)] bg-brand" />
                  </div>
                )}
              </div>

              <div className="min-h-0 flex-1 bg-panel p-4 sm:p-6 lg:px-8">
                <DeliverablePreview
                  key={activeIndex}
                  card={active}
                  revealed={pinned ? revealed : countReveals(active)}
                />
              </div>
            </div>
          </div>
        </div>
      </div>
    </section>
  );
}
