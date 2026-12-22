import { useState } from "react";
import { ZenoHero } from "./components/hero/ZenoHero";
import { ControlSection } from "./components/sections/ControlSection";
import { DeliverablesSection } from "./components/sections/DeliverablesSection";
import { EcosystemSection } from "./components/sections/EcosystemSection";
import { FaqSection, SiteFooter } from "./components/sections/FaqAndFooter";
import { QuickstartSection } from "./components/sections/QuickstartSection";
import { SignalFunnelSection } from "./components/sections/SignalFunnelSection";
import { Topbar } from "./components/sections/Topbar";
import { usePreferences } from "./hooks/usePreferences";
import { SITE_COPY } from "./i18n/copy";
import { getRepoLinks } from "./utils/repoLinks";

export function App() {
  const { locale, toggleLocale, theme, toggleTheme } = usePreferences();
  const [immersed, setImmersed] = useState(true);
  const copy = SITE_COPY[locale];
  const repoLinks = getRepoLinks(locale);

  return (
    <div id="top" className="min-h-[100dvh] bg-page text-ink">
      <Topbar
        copy={copy.nav}
        locale={locale}
        theme={theme}
        immersed={immersed}
        repoUrl={repoLinks.repoUrl}
        onToggleLocale={toggleLocale}
        onToggleTheme={toggleTheme}
      />

      <main>
        <ZenoHero
          copy={copy.hero}
          signals={copy.funnel.signals}
          locale={locale}
          releasesUrl={repoLinks.releasesUrl}
          onImmersedChange={setImmersed}
        />

        <SignalFunnelSection copy={copy.funnel} />
        <DeliverablesSection copy={copy.deliverables} />
        <EcosystemSection copy={copy.ecosystem} />
        <ControlSection copy={copy.control} />
        <QuickstartSection
          copy={copy.quickstart}
          releasesUrl={repoLinks.releasesUrl}
        />
        <FaqSection copy={copy.faq} />
      </main>

      <SiteFooter copy={copy.footer} repoLinks={repoLinks} />
    </div>
  );
}
