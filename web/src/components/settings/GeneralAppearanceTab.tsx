import { Languages, Monitor, Moon, Palette, RotateCcw, SlidersHorizontal, Sun } from "lucide-react";
import { toast } from "sonner";
import { isSingleSpace, useDomains } from "../../domains";
import { LOCALE_NAMES, LOCALES, useLocale, useT, type Locale } from "../../i18n";
import { useAppearance, type ListDensity, type ThemeMode } from "../../utils/appearance";
import type { ToastFn } from "../../utils/useTodoActions";
import type { NavView } from "../SidebarParts";
import type { GroupBy } from "../TodayCockpit";
import { Button, SegmentedControl } from "../ui";
import { LogoStudio } from "./LogoStudio";
import { SettingRow, SettingSection } from "./SettingRow";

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
  const { theme, density, setTheme, setDensity } = useAppearance();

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
          <SettingRow label={ta.themeLabel}>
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

          <SettingRow label={ta.densityLabel}>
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
