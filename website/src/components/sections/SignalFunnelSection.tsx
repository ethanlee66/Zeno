import { ChannelIcon, ZenoMark } from "../BrandIcons";
import type { SiteCopy } from "../../i18n/copy";
import { cn } from "../../utils/cn";

export function SignalFunnelSection({ copy }: { copy: SiteCopy["funnel"] }) {
  return (
    <section id="funnel" className="border-b border-line-subtle">
      <div className="mx-auto max-w-6xl px-4 py-16 sm:px-8 sm:py-24">
        <div className="max-w-2xl">
          <h2 className="section-heading text-2xl font-bold text-ink sm:text-3xl">
            {copy.heading}
          </h2>
          <p className="mt-3 text-base text-ink-secondary">{copy.subheading}</p>
        </div>

        {/* Balanced 3-Column Funnel Diagram */}
        <div className="mt-10 grid grid-cols-1 items-stretch rounded-2xl border border-line bg-panel p-5 sm:p-8 lg:grid-cols-[minmax(0,1fr)_232px_minmax(0,1fr)] lg:gap-0">
          {/* Left: 2x5 Compact Multi-Channel Stream Grid (matched height with right column) */}
          <div className="flex flex-col justify-between">
            <div className="mb-3 flex items-center justify-between text-xs text-ink-muted">
              <span className="font-medium">{copy.rawLabel}</span>
              <span className="font-mono tabular-nums text-ink-subtle">10 -&gt; 3</span>
            </div>

            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2" aria-hidden="true">
              {copy.signals.map((sig) => (
                <div
                  key={sig.text}
                  className={cn(
                    "flex h-10 items-center gap-2 rounded-xl border px-3 text-xs transition-colors",
                    sig.muted
                      ? "border-dashed border-line bg-page/70 text-ink-subtle"
                      : "border-line bg-elevated font-medium text-ink"
                  )}
                >
                  <ChannelIcon
                    kind={sig.source}
                    size={14}
                    className={sig.muted ? "opacity-45 grayscale" : ""}
                  />
                  <span className="truncate">{sig.text}</span>
                </div>
              ))}
            </div>
          </div>

          {/* Middle: Wide Bezier Convergence Connector (232px) + Compact Centered Zeno Hub */}
          <div
            className="relative my-6 flex items-center justify-center lg:my-0 lg:pt-6"
            aria-hidden="true"
          >
            {/* Desktop horizontal funnel curves spanning left-edge (x=0) -> center (x=116) -> right-edge (x=232) */}
            <svg
              viewBox="0 0 232 240"
              preserveAspectRatio="none"
              className="pointer-events-none absolute inset-x-0 top-6 bottom-0 hidden h-[calc(100%-1.5rem)] w-full lg:block"
              fill="none"
            >
              {/* 5 incoming channel streams converging smoothly to center hub (116, 120) */}
              <path
                d="M 4 24 C 66 24, 56 120, 116 120
                   M 4 72 C 62 72, 60 120, 116 120
                   M 4 120 L 116 120
                   M 4 168 C 62 168, 60 120, 116 120
                   M 4 216 C 66 216, 56 120, 116 120"
                stroke="var(--line-strong)"
                strokeWidth="1.3"
                strokeDasharray="3 3"
              />
              {/* 3 filtered actionable streams fanning into the 3 Today Focus decisions */}
              <path
                d="M 116 120 C 174 120, 168 56, 228 56
                   M 116 120 L 228 120
                   M 116 120 C 174 120, 168 188, 228 188"
                stroke="var(--brand)"
                strokeOpacity="0.55"
                strokeWidth="1.6"
              />
            </svg>

            {/* Mobile/Tablet vertical connector line */}
            <div className="absolute inset-y-0 left-1/2 w-px -translate-x-1/2 bg-line lg:hidden" />

            {/* Compact Centered Zeno 0-Token Filter Hub */}
            <div className="relative z-10 flex w-36 flex-col items-center gap-1 rounded-2xl border border-line-strong bg-elevated px-3 py-2.5 text-center shadow-xs">
              <ZenoMark size={26} />
              <span className="text-xs font-semibold whitespace-nowrap text-ink">
                {copy.filterBadge}
              </span>
              <span className="font-mono text-xs text-ink-muted">~/ZenoData</span>
            </div>
          </div>

          {/* Right: Clean Prioritized Today Focus Decisions */}
          <div className="flex flex-col justify-between rounded-xl border border-line bg-elevated p-4 sm:p-5">
            <div className="flex items-center justify-between border-b border-line-subtle pb-2.5">
              <h3 className="text-sub font-semibold text-ink">{copy.inboxTitle}</h3>
              <span className="rounded-full bg-pill px-2 py-0.5 font-mono text-xs font-semibold tabular-nums text-ink-secondary">
                3
              </span>
            </div>

            <ol className="divide-y divide-line-subtle">
              {copy.decisions.map((item) => {
                const domCls =
                  item.domainTone === "work"
                    ? "bg-dom-work-bg text-dom-work"
                    : item.domainTone === "side"
                      ? "bg-dom-side-bg text-dom-side"
                      : "bg-dom-personal-bg text-dom-personal";
                return (
                  <li key={item.summary} className="py-3 first:pt-3 last:pb-0">
                    <div className="flex items-center justify-between gap-2 text-xs">
                      <span className="inline-flex items-center gap-1.5 font-semibold text-ink">
                        <ChannelIcon kind={item.source} size={13} />
                        {item.sender}
                      </span>
                      <div className="flex items-center gap-1.5">
                        <span className={cn("rounded px-1.5 py-0.5 font-medium", domCls)}>
                          {item.domain}
                        </span>
                        <span className="rounded bg-warn-bg px-1.5 py-0.5 font-mono font-medium text-warn">
                          {item.priority}
                        </span>
                        <span className="tabular-nums text-ink-subtle">{item.age}</span>
                      </div>
                    </div>
                    <p className="mt-1 text-sub text-ink-secondary">{item.summary}</p>
                  </li>
                );
              })}
            </ol>
          </div>
        </div>
      </div>
    </section>
  );
}
