import { Accordion } from "radix-ui";
import { ChevronDown } from "lucide-react";
import { ZenoGlyph } from "../BrandIcons";
import type { SiteCopy } from "../../i18n/copy";
import type { RepoLinks } from "../../utils/repoLinks";

export function FaqSection({ copy }: { copy: SiteCopy["faq"] }) {
  return (
    <section id="faq" className="border-b border-line-subtle">
      <div className="mx-auto max-w-6xl px-4 py-16 sm:px-8 sm:py-24">
        <div className="grid grid-cols-1 gap-10 lg:grid-cols-[280px_minmax(0,1fr)]">
          <div>
            <h2 className="section-heading text-2xl font-bold text-ink sm:text-3xl">
              {copy.heading}
            </h2>
          </div>

          <Accordion.Root
            type="single"
            collapsible
            defaultValue="item-0"
            className="divide-y divide-line border-y border-line"
          >
            {copy.items.map((item, idx) => (
              <Accordion.Item key={item.q} value={`item-${idx}`}>
                <Accordion.Header>
                  <Accordion.Trigger className="group flex w-full items-center justify-between gap-4 py-4 text-left text-base font-medium text-ink transition-colors hover:text-brand-ink">
                    <span>{item.q}</span>
                    <ChevronDown
                      aria-hidden="true"
                      className="h-4 w-4 shrink-0 text-ink-muted transition-transform duration-200 group-data-[state=open]:rotate-180"
                    />
                  </Accordion.Trigger>
                </Accordion.Header>
                <Accordion.Content className="pb-5 text-base leading-relaxed text-ink-secondary">
                  {item.a}
                </Accordion.Content>
              </Accordion.Item>
            ))}
          </Accordion.Root>
        </div>
      </div>
    </section>
  );
}

export function SiteFooter({
  copy,
  repoLinks,
}: {
  copy: SiteCopy["footer"];
  repoLinks: RepoLinks;
}) {
  return (
    <footer>
      {/* Upper CTA + Links Grid */}
      <div className="border-b border-line-subtle">
        <div className="mx-auto grid max-w-6xl grid-cols-1 gap-10 px-4 py-14 sm:px-8 md:grid-cols-[minmax(0,1.2fr)_180px_200px]">
          <div>
            <h2 className="section-heading max-w-md text-2xl font-bold text-ink sm:text-3xl">
              {copy.closingTitle}
            </h2>
            <div className="mt-6">
              <a
                href="#quickstart"
                className="inline-flex h-10 items-center rounded-xl bg-cta px-5 text-sm font-medium text-cta-ink transition-colors hover:bg-cta-hover"
              >
                {copy.closingCta}
              </a>
            </div>
          </div>

          <nav aria-label={copy.colProduct} className="space-y-2.5 text-sm">
            <div className="text-xs font-semibold tracking-wide text-ink-muted">
              {copy.colProduct}
            </div>
            {copy.linksProduct.map((link) => (
              <a
                key={link.label}
                href={link.href}
                className="block text-ink-secondary transition-colors hover:text-ink"
              >
                {link.label}
              </a>
            ))}
          </nav>

          <nav aria-label={copy.colArchitecture} className="space-y-2.5 text-sm">
            <div className="text-xs font-semibold tracking-wide text-ink-muted">
              {copy.colArchitecture}
            </div>
            {copy.linksArch.map((link) => {
              const resolvedHref = link.repoKey
                ? repoLinks[link.repoKey]
                : link.href;
              const isExternal = resolvedHref.startsWith("https://");
              return (
                <a
                  key={link.label}
                  href={resolvedHref}
                  target={isExternal ? "_blank" : undefined}
                  rel={isExternal ? "noopener noreferrer" : undefined}
                  className="block text-ink-secondary transition-colors hover:text-ink"
                >
                  {link.label}
                </a>
              );
            })}
          </nav>
        </div>
      </div>

      {/* Editorial Large Wordmark Band (Dream-Inbox inspired) */}
      <div className="border-b border-line-subtle">
        <div
          aria-label="Zeno"
          className="mx-auto flex max-w-6xl items-center justify-between px-4 py-8 text-ink sm:px-8"
        >
          <div className="flex items-center gap-3">
            <ZenoGlyph className="h-7 w-7 text-brand" />
            <span className="section-heading text-2xl font-bold tracking-tight">
              Zeno
            </span>
          </div>
          <span className="font-mono text-xs text-ink-muted">
            LOCAL-FIRST · HUMAN-IN-THE-LOOP
          </span>
        </div>
      </div>

      {/* Bottom Legal Bar */}
      <div className="mx-auto flex max-w-6xl flex-wrap items-center justify-between gap-3 px-4 py-5 text-xs text-ink-muted sm:px-8">
        <span>{copy.copyright}</span>
        <span>{copy.license}</span>
      </div>
    </footer>
  );
}
