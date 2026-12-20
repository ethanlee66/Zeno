import { Dialog } from "radix-ui";
import { ArrowRight, X } from "lucide-react";
import { ChannelIcon } from "../BrandIcons";
import type { SiteCopy } from "../../i18n/copy";

/**
 * Zeno 3-Stage Local Architecture Ecosystem Matrix
 * Replaces centered floating icon clusters with a structured 3-column local pipeline matrix.
 */
export function EcosystemSection({ copy }: { copy: SiteCopy["ecosystem"] }) {
  return (
    <section
      id="ecosystem"
      aria-labelledby="ecosystem-heading"
      className="border-b border-line-subtle"
    >
      <div className="mx-auto max-w-6xl px-4 py-16 sm:px-8 sm:py-24">
        <div className="flex flex-col items-start justify-between gap-6 md:flex-row md:items-end">
          <div className="max-w-2xl">
            <h2
              id="ecosystem-heading"
              className="section-heading text-2xl font-bold text-ink sm:text-3xl"
            >
              {copy.heading}
            </h2>
            <p className="mt-3 text-base text-ink-secondary">{copy.subheading}</p>
          </div>

          <Dialog.Root>
            <Dialog.Trigger asChild>
              <button
                type="button"
                className="inline-flex h-10 shrink-0 items-center gap-2 rounded-xl border border-line-strong bg-elevated px-4 text-sm font-medium text-ink transition-colors hover:bg-pill"
              >
                <span>{copy.viewAll}</span>
                <ArrowRight className="h-4 w-4 text-brand" aria-hidden="true" />
              </button>
            </Dialog.Trigger>

            <Dialog.Portal>
              <Dialog.Overlay className="fixed inset-0 z-50 bg-scrim" />
              <Dialog.Content className="fixed top-1/2 left-1/2 z-50 max-h-[85dvh] w-[min(92vw,600px)] -translate-x-1/2 -translate-y-1/2 overflow-y-auto rounded-2xl border border-line bg-elevated p-6 shadow-dialog">
                <div className="flex items-center justify-between border-b border-line-subtle pb-4">
                  <Dialog.Title className="text-base font-semibold text-ink">
                    {copy.dialogTitle}
                  </Dialog.Title>
                  <Dialog.Close asChild>
                    <button
                      type="button"
                      aria-label={copy.closeLabel}
                      className="flex h-8 w-8 items-center justify-center rounded-lg text-ink-muted transition-colors hover:bg-pill hover:text-ink"
                    >
                      <X className="h-4 w-4" aria-hidden="true" />
                    </button>
                  </Dialog.Close>
                </div>

                <div className="mt-5 space-y-6">
                  {copy.groups.map((group) => (
                    <section key={group.title}>
                      <h3 className="text-xs font-semibold tracking-wide text-ink-muted">
                        {group.title}
                      </h3>
                      <ul className="mt-2.5 grid grid-cols-1 gap-2 sm:grid-cols-2">
                        {group.items.map((item) => (
                          <li
                            key={item.name}
                            className="flex items-center justify-between gap-2 rounded-lg border border-line-subtle bg-panel px-3 py-2 text-sub text-ink"
                          >
                            <span className="inline-flex items-center gap-2.5">
                              <ChannelIcon kind={item.id} size={16} />
                              <span className="font-medium">{item.name}</span>
                            </span>
                            {item.badge && (
                              <span className="rounded bg-pill px-1.5 py-0.5 text-xs text-ink-muted">
                                {item.badge}
                              </span>
                            )}
                          </li>
                        ))}
                      </ul>
                      {group.note && (
                        <p className="mt-2.5 text-xs leading-relaxed text-ink-muted">
                          {group.note}
                        </p>
                      )}
                    </section>
                  ))}
                </div>
              </Dialog.Content>
            </Dialog.Portal>
          </Dialog.Root>
        </div>

        {/* 3-Column Hairline Pipeline Matrix (De-carded directly on canvas) */}
        <div className="mt-10 grid grid-cols-1 divide-y divide-line border-y border-line lg:grid-cols-3 lg:divide-x lg:divide-y-0">
          {copy.groups.map((group, idx) => (
            <div
              key={group.title}
              className={
                idx === 0
                  ? "py-6 lg:pr-7"
                  : idx === 1
                    ? "py-6 lg:px-7"
                    : "py-6 lg:pl-7"
              }
            >
              <div className="flex items-center gap-2 font-mono text-xs font-semibold text-brand">
                <span>0{idx + 1}</span>
                <span className="text-ink-muted">·</span>
                <h3 className="font-sans text-sm font-semibold text-ink">
                  {group.title}
                </h3>
              </div>

              <div className="mt-4 flex flex-wrap gap-2">
                {group.items.map((item) => (
                  <span
                    key={item.name}
                    className="inline-flex items-center gap-2 rounded-lg border border-line bg-elevated px-2.5 py-1.5 text-xs font-medium text-ink"
                  >
                    <ChannelIcon kind={item.id} size={15} />
                    <span>{item.name}</span>
                  </span>
                ))}
              </div>
            </div>
          ))}
        </div>
      </div>
    </section>
  );
}
