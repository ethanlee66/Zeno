import { Check, Languages, Monitor, Moon, Palette, RotateCcw, SlidersHorizontal, Sun } from "lucide-react";
import { toast } from "sonner";
import { isSingleSpace, useDomains } from "../../domains";
import { LOCALE_NAMES, LOCALES, useLocale, useT, type Locale } from "../../i18n";
import {
  ACCENT_ORDER, useAppearance, type AccentColor, type ListDensity, type ThemeMode,
} from "../../utils/appearance";
import type { ToastFn } from "../../utils/useTodoActions";
import type { NavView } from "../SidebarParts";
import type { GroupBy } from "../TodayCockpit";
import { Button, SegmentedControl } from "../ui";
import { LogoStudio } from "./LogoStudio";
import { SettingRow, SettingSection } from "./SettingRow";

const SWATCH_CLASS: Record<AccentColor, string> = {
  vermilion: "zeno-swatch-vermilion",
  charcoal: "zeno-swatch-charcoal",
  emerald: "zeno-swatch-emerald",
  cobalt: "zeno-swatch-cobalt",
};

export interface GeneralAppearanceTabProps {
  defaultView: NavView;
  onDefaultViewChange: (v: NavView) => void;
  groupBy: GroupBy;
  onGroupByChange: (g: GroupBy) => void;
  onResetLayout: () => void;
  onToast: ToastFn;
}

export function GeneralAppearanceTab({
  defaultView, onDefaultViewChange, groupBy, onGroupByChange, onResetLayout, onToast,
}: GeneralAppearanceTabProps) {
  const t = useT();
  const tg = t.settings.general;
  const ta = tg.appearance;
  const { locale, setLocale } = useLocale();
  const single = isSingleSpace(useDomains().list);
  const { theme, accent, density, setTheme, setAccent, setDensity } = useAppearance();

  const onLocaleChange = (next: Locale) => {
    void setLocale(next).then((res) => {
      if (!res.ok) toast.error(t.common.language.saveFailed(res.error ?? ""));
    });
  };

  return (
    <div className="space-y-6">
      {/* Appearance & Theme */}
      <SettingSection icon={<Palette className="h-4 w-4" />} title={ta.title}>
        <div className="divide-y divide-border-subtle rounded-xl border border-border-default bg-white px-4 py-3.5">
          <SettingRow label={ta.themeLabel} hint={ta.themeHint}>
            <SegmentedControl<ThemeMode>
              size="md"
              value={theme}
              onChange={setTheme}
              options={[
                { value: "light", label: <span className="inline-flex items-center gap-1.5"><Sun className="h-3.5 w-3.5" />{ta.themes.light}</span> },
                { value: "dark", label: <span className="inline-flex items-center gap-1.5"><Moon className="h-3.5 w-3.5" />{ta.themes.dark}</span> },
                { value: "system", label: <span className="inline-flex items-center gap-1.5"><Monitor className="h-3.5 w-3.5" />{ta.themes.system}</span> },
              ]}
            />
          </SettingRow>

          <div className="space-y-2.5 py-3.5">
            <div className="space-y-0.5">
              <div className="text-sm font-medium text-stone-900">{ta.accentLabel}</div>
              <p className="text-xs leading-relaxed text-stone-500">{ta.accentHint}</p>
            </div>
            <div className="grid grid-cols-2 gap-2 sm:grid-cols-4" role="radiogroup" aria-label={ta.accentLabel}>
              {ACCENT_ORDER.map((item) => {
                const active = accent === item;
                return (
                  <button
                    key={item}
                    type="button"
                    role="radio"
                    aria-checked={active}
                    onClick={() => setAccent(item)}
                    className={`flex items-center gap-2.5 rounded-xl border px-3 py-2 text-left text-sub font-medium transition-colors duration-150 ${
                      active
                        ? "border-brand bg-brand-tint/70 text-stone-900"
                        : "border-border-default bg-subtle/60 text-stone-700 hover:border-border-strong hover:bg-pill/70 hover:text-stone-900"
                    }`}
                  >
                    <span
                      className={`flex h-4 w-4 shrink-0 items-center justify-center rounded-full shadow-xs ${SWATCH_CLASS[item]}`}
                      aria-hidden="true"
                    >
                      {active && <Check className="h-2.5 w-2.5 stroke-[3] text-on-brand" />}
                    </span>
                    <span className="truncate">{ta.accents[item]}</span>
                  </button>
                );
              })}
            </div>
          </div>

          <SettingRow label={ta.densityLabel} hint={ta.densityHint}>
            <SegmentedControl<ListDensity>
              size="md"
              value={density}
              onChange={setDensity}
              options={[
                { value: "comfortable", label: ta.densities.comfortable },
                { value: "compact", label: ta.densities.compact },
              ]}
            />
          </SettingRow>
        </div>
      </SettingSection>

      <LogoStudio />

      {/* Language */}
      <SettingSection icon={<Languages className="h-4 w-4" />} title={tg.languageTitle}>
        <div className="divide-y divide-border-subtle rounded-xl border border-border-default bg-white px-4 py-3.5">
          <SettingRow label={tg.languageLabel} hint={tg.languageHint}>
            <SegmentedControl<Locale>
              size="md"
              value={locale}
              onChange={onLocaleChange}
              options={LOCALES.map((l) => ({ value: l, label: LOCALE_NAMES[l] }))}
            />
          </SettingRow>
        </div>
      </SettingSection>

      {/* Workspace Preferences */}
      <SettingSection icon={<SlidersHorizontal className="h-4 w-4" />} title={tg.workspaceTitle}>
        <div className="divide-y divide-border-subtle rounded-xl border border-border-default bg-white px-4 py-3.5">
          <SettingRow label={tg.defaultViewLabel} hint={tg.defaultViewHint}>
            <SegmentedControl<NavView>
              size="md"
              value={defaultView}
              onChange={onDefaultViewChange}
              options={[
                { value: "today", label: t.shell.views.today },
                { value: "ask", label: t.shell.views.ask },
              ]}
            />
          </SettingRow>

          <SettingRow label={tg.groupByLabel} hint={tg.groupByHint}>
            <SegmentedControl<GroupBy>
              size="md"
              value={groupBy}
              onChange={onGroupByChange}
              options={(single ? (["urgency", "priority"] as const) : (["urgency", "domain", "priority"] as const)).map((g) => ({
                value: g,
                label: t.todos.cockpit.groupBy[g],
              }))}
            />
          </SettingRow>

          <SettingRow label={tg.layoutLabel} hint={tg.layoutHint}>
            <Button
              variant="secondary"
              size="sm"
              onClick={() => {
                onResetLayout();
                onToast(tg.layoutResetDone);
              }}
            >
              <RotateCcw className="h-3.5 w-3.5" />
              {tg.resetLayout}
            </Button>
          </SettingRow>
        </div>
      </SettingSection>
    </div>
  );
}
