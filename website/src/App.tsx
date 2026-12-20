import { useState } from "react";
import { Download } from "lucide-react";
import { InteractiveZenoLogo } from "./components/InteractiveZenoLogo";
import { HeroWorkbenchDemo } from "./components/demo/HeroWorkbenchDemo";
import { LivingOrbitCanvas } from "./components/demo/LivingOrbitCanvas";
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
  const [mascotHovered, setMascotHovered] = useState(false);
  const [mascotPoke, setMascotPoke] = useState(0);
  const copy = SITE_COPY[locale];
  const repoLinks = getRepoLinks(locale);
  const isExternalRelease = repoLinks.releasesUrl.startsWith("https://");

  return (
    <div id="top" className="min-h-[100dvh] bg-page text-ink">
      <Topbar
        copy={copy.nav}
        locale={locale}
        theme={theme}
        repoUrl={repoLinks.repoUrl}
        onToggleLocale={toggleLocale}
        onToggleTheme={toggleTheme}
      />

      <main>
        {/* ==================== LOGO-THEMED LIVING SOLAR ORBIT HERO ==================== */}
        <section className="relative overflow-hidden border-b border-line-subtle">
          {/* 60fps Animated Dawn Corona + 3D Crescent Orbits + Glowing Signal Comets */}
          <LivingOrbitCanvas theme={theme} />

          <div className="relative z-10 mx-auto max-w-6xl px-4 pt-10 pb-16 sm:px-8 sm:pt-13 sm:pb-24">
            <div className="mx-auto max-w-2xl text-center">
              {/* Interactive 3D Eye-Tracking Zeno Mascot Centerpiece */}
              <div className="flex flex-col items-center">
                <button
                  type="button"
                  onClick={() => setMascotPoke((n) => n + 1)}
                  onPointerEnter={() => setMascotHovered(true)}
                  onPointerLeave={() => setMascotHovered(false)}
                  aria-label="Zeno Interactive Mascot"
                  className="group relative rounded-2xl p-1.5 transition-transform duration-200 hover:scale-105"
                >
                  <InteractiveZenoLogo
                    size={54}
                    hovered={mascotHovered}
                    pokeSignal={mascotPoke}
                  />
                </button>

                <span className="mt-3 inline-flex items-center rounded-full border border-brand-border bg-brand-tint px-3.5 py-1 font-mono text-xs font-medium text-brand-ink">
                  {copy.hero.eyebrow}
                </span>
              </div>

              <h1 className="hero-display-title mt-5 text-balance text-ink">
                <span className="block">{copy.hero.titleLine1}</span>
                <span className="block">{copy.hero.titleLine2}</span>
              </h1>

              <p className="mx-auto mt-4 max-w-lg text-base leading-relaxed text-ink-secondary">
                {copy.hero.subtitle}
              </p>

              {/* Logo-Matched Vermilion Gradient Primary CTA + Warm Porcelain Secondary */}
              <div className="mt-7 flex flex-wrap items-center justify-center gap-3">
                <a
                  href={repoLinks.releasesUrl}
                  target={isExternalRelease ? "_blank" : undefined}
                  rel={isExternalRelease ? "noopener noreferrer" : undefined}
                  className="zeno-logo-btn inline-flex h-10 items-center gap-2 rounded-full px-6 text-sm font-medium"
                >
                  <Download className="h-4 w-4" aria-hidden="true" />
                  <span>{copy.hero.ctaMac}</span>
                </a>

                <a
                  href="#quickstart"
                  className="inline-flex h-10 items-center gap-2 rounded-full border border-line-strong bg-elevated px-5 text-sm font-medium text-ink transition-colors hover:bg-pill"
                >
                  <span>{copy.hero.ctaWin}</span>
                </a>
              </div>
            </div>

            {/* Warm Translucent Sunset-Glass Framed Zeno Workbench */}
            <div className="mt-10 sm:mt-12">
              <HeroWorkbenchDemo locale={locale} />
            </div>
          </div>
        </section>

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
