import { useId, useState, type ReactNode } from "react";
import { motion } from "motion/react";
import { Activity, Bot, Cable, Cpu, GitPullRequestArrow, Settings, SlidersHorizontal, Smartphone, Sparkles, X } from "lucide-react";
import { isSingleSpace, useDomains } from "../domains";
import { useT } from "../i18n";
import { SPRING_SNAPPY } from "../utils/motion";
import { LazyPart } from "./LazyPart";
import { Button, Dialog, DialogContent, DialogDescription, DialogTitle, SegmentedControl, Tooltip } from "./ui";

export type SettingsSection = "general" | "sources" | "brain" | "bot" | "coding" | "evolution" | "remote" | "status";

const SECTION_ICONS: { id: SettingsSection; icon: typeof Activity }[] = [
  { id: "general", icon: SlidersHorizontal },
  { id: "sources", icon: Cable },
  { id: "brain", icon: Cpu },
  { id: "bot", icon: Bot },
  { id: "coding", icon: GitPullRequestArrow },
  { id: "evolution", icon: Sparkles },
  { id: "remote", icon: Smartphone },
  { id: "status", icon: Activity },
];

interface SettingsModalProps {
  open: boolean; section: SettingsSection; onSectionChange: (s: SettingsSection) => void; onClose: () => void;
  generalDirty?: boolean; sourcesDirty?: boolean; brainDirty?: boolean; botDirty?: boolean; codingDirty?: boolean; statusDirty?: boolean;
  attention?: Partial<Record<SettingsSection, boolean>>;
  general: ReactNode; sources: ReactNode; brain: ReactNode; bot: ReactNode; coding: ReactNode; evolution: ReactNode; remote: ReactNode; status: ReactNode;
}

/** Global settings dialog opened from the sidebar settings link. Stays mounted (forceMount) to preserve unsaved drafts. */
export function SettingsModal({
  open, section, onSectionChange, onClose, generalDirty = false, sourcesDirty = false, brainDirty = false, botDirty = false, codingDirty = false, statusDirty = false,
  attention,
  general, sources, brain, bot, coding, evolution, remote, status,
}: SettingsModalProps) {
  const dirty: Partial<Record<SettingsSection, boolean>> = { general: generalDirty, sources: sourcesDirty, brain: brainDirty, bot: botDirty, coding: codingDirty, status: statusDirty };
  const panels: Record<SettingsSection, ReactNode> = { general, sources, brain, bot, coding, evolution, remote, status };
  // Mount each section only on first visit (kept mounted once visited to preserve drafts & scroll position).
  const [visited, setVisited] = useState<ReadonlySet<SettingsSection>>(() => new Set([section]));
  if (!visited.has(section)) {
    const next = new Set(visited);
    next.add(section);
    setVisited(next);
  }
  const navId = useId();
  const t = useT();
  const multi = !isSingleSpace(useDomains().list);
  const SECTIONS = SECTION_ICONS.map((s) => ({ ...s, label: s.id === "sources" && multi ? t.settings.sections.sourcesMulti : t.settings.sections[s.id] }));

  return (
    <Dialog open={open} modal={false} onOpenChange={(next) => !next && onClose()}>
      <DialogContent
        forceMount open={open} onBackdropClick={onClose} aria-label={t.settings.title}
        className="flex h-[calc(100dvh-4.5rem)] max-h-[860px] w-[calc(100vw-2rem)] max-w-6xl bg-subtle sm:h-[calc(100dvh-4.5rem)] sm:w-[calc(100vw-3rem)]"
      >
        <DialogDescription className="sr-only">{t.settings.description}</DialogDescription>
        <aside className="hidden w-52 shrink-0 flex-col border-r border-border-subtle bg-subtle p-3 sm:flex">
          <div className="mb-3 flex items-center gap-2 px-1.5 text-base font-semibold text-stone-900">
            <Settings className="h-4 w-4 text-brand" />{t.settings.title}
          </div>
          <nav className="space-y-1">
            {SECTIONS.map(({ id, label, icon: Icon }) => {
              const active = section === id;
              return (
                <button key={id} type="button" onClick={() => onSectionChange(id)}
                  className={`relative flex w-full items-center gap-2.5 rounded-xl px-2.5 py-2 text-left transition-colors duration-150 ${active ? "text-stone-900" : "text-stone-600 hover:bg-pill hover:text-stone-900"}`}>
                  {active && (
                    <motion.span
                      layoutId={`settings-nav-${navId}`}
                      transition={SPRING_SNAPPY}
                      aria-hidden="true"
                      className="pointer-events-none absolute inset-0 z-[1] rounded-xl bg-white shadow-pill-active"
                    />
                  )}
                  <Icon className={`relative z-10 h-4 w-4 shrink-0 transition-colors duration-150 ${active ? "text-brand" : "text-stone-400"}`} />
                  <span className={`relative z-10 flex min-w-0 flex-1 items-center gap-1.5 truncate text-sm ${active ? "font-semibold" : "font-medium"}`}>
                    <span className="truncate">{label}</span>
                    {dirty[id] ? (
                      <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-brand" aria-label={t.common.unsavedDraft} />
                    ) : attention?.[id] ? (
                      <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-amber-500" />
                    ) : null}
                  </span>
                </button>
              );
            })}
          </nav>
        </aside>

        <div className="flex min-w-0 flex-1 flex-col bg-white">
          <div className="flex shrink-0 items-center gap-2 border-b border-border-subtle bg-white px-4 py-2.5">
            <div className="min-w-0 overflow-x-auto sm:hidden">
              <SegmentedControl value={section} onChange={onSectionChange} options={SECTIONS.map((s) => ({
                value: s.id,
                label: <span className="inline-flex items-center gap-1.5">{s.label}{dirty[s.id] && <span className="h-1.5 w-1.5 rounded-full bg-brand" />}</span>,
              }))} />
            </div>
            <DialogTitle className="hidden text-base font-semibold text-stone-900 sm:block">{SECTIONS.find((s) => s.id === section)?.label}</DialogTitle>
            <div className="flex-1" />
            <Tooltip content={t.common.close} shortcut="Esc"><Button variant="ghost" size="icon-sm" onClick={onClose} aria-label={t.settings.close}><X className="h-4 w-4" /></Button></Tooltip>
          </div>
          {/* One scroller per page, so each keeps its own position. `scroll-pt`: room for the sticky SettingsTabBar. */}
          {SECTIONS.map((s) => (
            <div key={s.id} data-settings-scroller={s.id} className={section === s.id ? "min-h-0 flex-1 scroll-pt-18 overflow-y-auto p-4 sm:p-5" : "hidden"}>
              {visited.has(s.id) && <LazyPart>{panels[s.id]}</LazyPart>}
            </div>
          ))}
        </div>
      </DialogContent>
    </Dialog>
  );
}
