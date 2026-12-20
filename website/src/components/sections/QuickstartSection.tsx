import { useState } from "react";
import { Tabs } from "radix-ui";
import { ArrowUpRight, Check, Copy, Terminal } from "lucide-react";
import type { SiteCopy } from "../../i18n/copy";
import { cn } from "../../utils/cn";

export function QuickstartSection({
  copy,
  releasesUrl,
}: {
  copy: SiteCopy["quickstart"];
  releasesUrl: string;
}) {
  const [copiedId, setCopiedId] = useState<string | null>(null);

  const handleCopy = async (id: string, cmd: string) => {
    try {
      await navigator.clipboard.writeText(cmd);
      setCopiedId(id);
      window.setTimeout(() => setCopiedId((curr) => (curr === id ? null : curr)), 2000);
    } catch {
      setCopiedId(null);
    }
  };

  return (
    <section id="quickstart" className="border-b border-line-subtle">
      <div className="mx-auto max-w-6xl px-4 py-16 sm:px-8 sm:py-24">
        <div className="max-w-2xl">
          <h2 className="section-heading text-2xl font-bold text-ink sm:text-3xl">
            {copy.heading}
          </h2>
          <p className="mt-3 text-base text-ink-secondary">{copy.subheading}</p>
        </div>

        {/* Single unified two-column architectural panel */}
        <div className="mt-10 grid grid-cols-1 overflow-hidden rounded-2xl border border-line bg-panel lg:grid-cols-[minmax(0,0.95fr)_minmax(0,1.05fr)]">
          {/* Left: Open Source Apache 2.0 Promise */}
          <div className="border-b border-line p-6 sm:p-8 lg:border-r lg:border-b-0">
            <span className="inline-flex items-center rounded-md bg-brand-tint px-2.5 py-1 font-mono text-xs font-medium text-brand-ink">
              {copy.badge}
            </span>

            <div className="mt-4 flex flex-wrap items-baseline gap-2.5">
              <span className="section-heading text-3xl font-bold tabular-nums text-ink">
                {copy.priceMain}
              </span>
              <span className="text-sm text-ink-muted">{copy.priceUnit}</span>
            </div>

            <ul className="mt-6 space-y-3">
              {copy.bullets.map((bullet) => (
                <li key={bullet} className="flex items-start gap-2.5 text-sm text-ink-secondary">
                  <Check className="mt-0.5 h-4 w-4 shrink-0 text-ok" aria-hidden="true" />
                  <span>{bullet}</span>
                </li>
              ))}
            </ul>

            {releasesUrl !== "#quickstart" && (
              <div className="mt-6">
                <a
                  href={releasesUrl}
                  target="_blank"
                  rel="noopener noreferrer"
                  className="zeno-logo-btn inline-flex h-10 items-center gap-2 rounded-full px-5 text-sm font-medium"
                >
                  <span>{copy.releasesCta}</span>
                  <ArrowUpRight className="h-4 w-4" aria-hidden="true" />
                </a>
              </div>
            )}
          </div>

          {/* Right: Platform Quickstart Radix Tabs + Terminal Command */}
          <div className="flex flex-col justify-between bg-elevated p-6 sm:p-8">
            <Tabs.Root defaultValue="mac">
              <Tabs.List
                aria-label="Platform install commands"
                className="flex flex-wrap gap-1.5 border-b border-line-subtle pb-3"
              >
                {copy.tabs.map((tab) => (
                  <Tabs.Trigger
                    key={tab.id}
                    value={tab.id}
                    className={cn(
                      "h-8 rounded-lg px-3 text-xs font-medium transition-colors",
                      "text-ink-secondary hover:bg-pill hover:text-ink",
                      "data-[state=active]:bg-cta data-[state=active]:text-cta-ink"
                    )}
                  >
                    {tab.label}
                  </Tabs.Trigger>
                ))}
              </Tabs.List>

              {copy.tabs.map((tab) => {
                const isCopied = copiedId === tab.id;
                return (
                  <Tabs.Content key={tab.id} value={tab.id} className="mt-5 space-y-4">
                    <p className="text-sm text-ink-secondary">{tab.note}</p>

                    <div className="rounded-xl bg-code p-4 text-code-ink">
                      <div className="flex items-center justify-between gap-2 border-b border-line-strong/30 pb-2.5 text-xs text-code-muted">
                        <span className="inline-flex items-center gap-1.5 font-mono">
                          <Terminal className="h-3.5 w-3.5" aria-hidden="true" />
                          shell
                        </span>
                        <button
                          type="button"
                          onClick={() => handleCopy(tab.id, tab.command)}
                          className="inline-flex h-7 items-center gap-1.5 rounded-md bg-pill/15 px-2.5 text-xs font-medium text-code-ink transition-colors hover:bg-pill/25"
                        >
                          {isCopied ? (
                            <Check className="h-3.5 w-3.5 text-ok" aria-hidden="true" />
                          ) : (
                            <Copy className="h-3.5 w-3.5" aria-hidden="true" />
                          )}
                          <span>{isCopied ? copy.copiedBtn : copy.copyBtn}</span>
                        </button>
                      </div>
                      <pre className="mt-3 overflow-x-auto font-mono text-xs leading-relaxed">
                        <code>{tab.command}</code>
                      </pre>
                    </div>
                  </Tabs.Content>
                );
              })}
            </Tabs.Root>
          </div>
        </div>
      </div>
    </section>
  );
}
