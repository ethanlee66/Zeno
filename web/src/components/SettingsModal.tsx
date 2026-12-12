import { useId, type ReactNode } from "react";
import { motion } from "motion/react";
import { Activity, Bot, Boxes, Cpu, GitPullRequestArrow, Languages, Settings, Sparkles, X } from "lucide-react";
import { toast } from "sonner";
import { LOCALE_NAMES, LOCALES, useLocale, useT, type Locale } from "../i18n";
import { SPRING_SNAPPY } from "../utils/motion";
import { Button, Dialog, DialogContent, DialogDescription, DialogTitle, SegmentedControl, Select, Tooltip } from "./ui";

export type SettingsSection = "domains" | "brain" | "bot" | "coding" | "evolution" | "status";
export type SettingsSectionRequest = SettingsSection | "rules";

export const normalizeSettingsSection = (s: SettingsSectionRequest | undefined | null): SettingsSection =>
  s === "rules" || !s ? "domains" : s;

const SECTION_ICONS: { id: SettingsSection; icon: typeof Activity }[] = [
  { id: "domains", icon: Boxes },
  { id: "brain", icon: Cpu },
  { id: "bot", icon: Bot },
  { id: "coding", icon: GitPullRequestArrow },
  { id: "evolution", icon: Sparkles },
  { id: "status", icon: Activity },
];

/** Console language switcher: switches instantly, persists via PUT /api/settings/locale (local-only on older backends). */
export function LanguageSwitcher({ className }: { className?: string }) {
  const t = useT();
  const { locale, setLocale } = useLocale();
  const onChange = (next: Locale) => {
    void setLocale(next).then((res) => { if (!res.ok) toast.error(t.common.language.saveFailed(res.error ?? "")); });
  };
  return (
    <Tooltip content={t.common.language.hint}>
      <div className={`flex items-center gap-1.5 ${className ?? ""}`}>
        <Languages className="h-3.5 w-3.5 shrink-0 text-stone-500" aria-hidden="true" />
        <Select<Locale> value={locale} onValueChange={onChange} aria-label={t.common.language.label} triggerClassName="flex-1"
          options={LOCALES.map((l) => ({ value: l, label: LOCALE_NAMES[l] }))} />
      </div>
    </Tooltip>
  );
}

interface SettingsModalProps {
  open: boolean; section: SettingsSection; onSectionChange: (s: SettingsSection) => void; onClose: () => void;
  domainsDirty?: boolean; brainDirty?: boolean; botDirty?: boolean; codingDirty?: boolean; statusDirty?: boolean;
  domains: ReactNode; brain: ReactNode; bot: ReactNode; coding: ReactNode; evolution: ReactNode; status: ReactNode;
}

/** Global settings dialog opened from the header gear icon. Stays mounted (forceMount) to preserve unsaved drafts. */
export function SettingsModal({
  open, section, onSectionChange, onClose, domainsDirty = false, brainDirty = false, botDirty = false, codingDirty = false, statusDirty = false,
  domains, brain, bot, coding, evolution, status,
}: SettingsModalProps) {
  const dirty: Partial<Record<SettingsSection, boolean>> = { domains: domainsDirty, brain: brainDirty, bot: botDirty, coding: codingDirty, status: statusDirty };
  const panels: Record<SettingsSection, ReactNode> = { domains, brain, bot, coding, evolution, status };
  const navId = useId();
  const t = useT();
  const SECTIONS = SECTION_ICONS.map((s) => ({ ...s, label: t.settings.sections[s.id] }));

  return (
    <Dialog open={open} modal={false} onOpenChange={(next) => !next && onClose()}>
      <DialogContent
        forceMount open={open} onBackdropClick={onClose} aria-label={t.settings.title}
        className="flex h-[calc(100vh-4.5rem)] max-h-[860px] w-[calc(100vw-2rem)] max-w-6xl bg-[#f6f6f4] sm:h-[calc(100vh-4.5rem)] sm:w-[calc(100vw-3rem)]"
      >
        <DialogDescription className="sr-only">{t.settings.description}</DialogDescription>
        <aside className="hidden w-52 shrink-0 flex-col border-r border-stone-200/80 bg-[#f6f6f4] p-3 sm:flex">
          <div className="mb-3 flex items-center gap-2 px-1.5 text-base font-semibold text-stone-900">
            <Settings className="h-4 w-4 text-stone-500" />{t.settings.title}
          </div>
          <nav className="space-y-1">
            {SECTIONS.map(({ id, label, icon: Icon }) => {
              const active = section === id;
              return (
                <button key={id} type="button" onClick={() => onSectionChange(id)}
                  className={`relative flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left transition-colors duration-150 ${active ? "text-stone-900" : "text-stone-700 hover:bg-stone-200/50 hover:text-stone-900"}`}>
                  {active && (
                    <motion.span
                      layoutId={`settings-nav-${navId}`}
                      transition={SPRING_SNAPPY}
                      aria-hidden="true"
                      className="pointer-events-none absolute inset-0 z-[1] rounded-lg bg-white shadow-2xs ring-1 ring-stone-200/70"
                    />
                  )}
                  <Icon className={`relative z-10 h-4 w-4 shrink-0 transition-colors duration-150 ${active ? "text-stone-900" : "text-stone-500"}`} />
                  <span className={`relative z-10 flex min-w-0 flex-1 items-center gap-1.5 truncate text-sm ${active ? "font-semibold" : "font-medium"}`}>
                    <span className="truncate">{label}</span>
                    {dirty[id] && <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-amber-400" aria-label={t.common.unsavedDraft} />}
                  </span>
                </button>
              );
            })}
          </nav>
          <div className="mt-auto border-t border-stone-200/80 px-1 pt-3"><LanguageSwitcher /></div>
        </aside>

        <div className="flex min-w-0 flex-1 flex-col bg-white">
          <div className="flex shrink-0 items-center gap-2 border-b border-stone-200/80 bg-white px-4 py-2.5">
            <div className="sm:hidden">
              <SegmentedControl value={section} onChange={onSectionChange} options={SECTIONS.map((s) => ({
                value: s.id,
                label: <span className="inline-flex items-center gap-1.5">{s.label}{dirty[s.id] && <span className="h-1.5 w-1.5 rounded-full bg-amber-500" />}</span>,
              }))} />
            </div>
            <DialogTitle className="hidden text-base font-semibold text-stone-900 sm:block">{SECTIONS.find((s) => s.id === section)?.label}</DialogTitle>
            <div className="flex-1" />
            <LanguageSwitcher className="w-36 sm:hidden" />
            <Tooltip content={t.common.close} shortcut="Esc"><Button variant="ghost" size="icon-sm" onClick={onClose} aria-label={t.settings.close}><X className="h-4 w-4" /></Button></Tooltip>
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto p-4 sm:p-5">
            {SECTIONS.map((s) => <div key={s.id} className={section === s.id ? "" : "hidden"}>{panels[s.id]}</div>)}
          </div>
        </div>
      </DialogContent>
    </Dialog>
  );
}
