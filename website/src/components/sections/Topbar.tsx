import { useState } from "react";
import { Moon, Sun } from "lucide-react";
import { ChannelIcon } from "../BrandIcons";
import { InteractiveZenoLogo } from "../InteractiveZenoLogo";
import type { Locale, ThemeMode } from "../../hooks/usePreferences";
import type { SiteCopy } from "../../i18n/copy";
import { cn } from "../../utils/cn";

interface TopbarProps {
  copy: SiteCopy["nav"];
  locale: Locale;
  theme: ThemeMode;
  /** True while the bar floats over the vermilion hero stage. */
  immersed: boolean;
  repoUrl: string | null;
  onToggleLocale: () => void;
  onToggleTheme: () => void;
}

export function Topbar({
  copy,
  locale,
  theme,
  immersed,
  repoUrl,
  onToggleLocale,
  onToggleTheme,
}: TopbarProps) {
  const [logoHovered, setLogoHovered] = useState(false);
  const [poke, setPoke] = useState(0);

  return (
    <header
      className={cn(
        "sticky top-0 z-40 border-b transition-colors duration-200",
        immersed ? "topbar-immersed border-transparent" : "topbar-glass border-line-subtle/80"
      )}
    >
      <div className="mx-auto flex h-14 max-w-6xl items-center justify-between px-5 sm:px-8">
        <a
          href="#top"
          onPointerEnter={() => setLogoHovered(true)}
          onPointerLeave={() => setLogoHovered(false)}
          onClick={() => setPoke((n) => n + 1)}
          className="inline-flex items-center gap-2.5 rounded-lg py-1 text-base font-semibold tracking-tight text-ink"
        >
          <InteractiveZenoLogo
            size={26}
            hovered={logoHovered}
            pokeSignal={poke}
          />
          <span>Zeno</span>
        </a>

        <nav
          aria-label="Primary"
          className="hidden items-center gap-7 text-sub text-ink-secondary md:flex"
        >
          <a href="#funnel" className="transition-colors hover:text-ink">
            {copy.workflow}
          </a>
          <a href="#deliverables" className="transition-colors hover:text-ink">
            {copy.deliverables}
          </a>
          <a href="#security" className="transition-colors hover:text-ink">
            {copy.security}
          </a>
          <a href="#faq" className="transition-colors hover:text-ink">
            {copy.faq}
          </a>
        </nav>

        <div className="flex items-center gap-1.5">
          {repoUrl && (
            <a
              href={repoUrl}
              target="_blank"
              rel="noopener noreferrer"
              aria-label="GitHub Repository"
              className="flex h-8 w-8 items-center justify-center rounded-full text-ink-muted transition-colors hover:bg-pill hover:text-ink"
            >
              <ChannelIcon kind="github" size={16} />
            </a>
          )}

          <button
            type="button"
            onClick={onToggleLocale}
            aria-label={copy.langLabel}
            className="inline-flex h-8 items-center rounded-full px-2.5 text-xs font-medium text-ink-muted transition-colors hover:bg-pill hover:text-ink"
          >
            {locale === "zh-CN" ? "EN" : "中文"}
          </button>

          <button
            type="button"
            onClick={onToggleTheme}
            aria-label={copy.themeLabel}
            className="flex h-8 w-8 items-center justify-center rounded-full text-ink-muted transition-colors hover:bg-pill hover:text-ink"
          >
            {theme === "light" ? (
              <Moon className="h-3.5 w-3.5" aria-hidden="true" />
            ) : (
              <Sun className="h-3.5 w-3.5" aria-hidden="true" />
            )}
          </button>

          <a
            href="#quickstart"
            className="zeno-logo-btn ml-1 inline-flex h-8 items-center rounded-full px-4 text-xs font-medium"
          >
            {copy.download}
          </a>
        </div>
      </div>
    </header>
  );
}
