import { useCallback, useEffect, useMemo, useState, type ReactNode } from "react";
import { BookMarked, BookOpen, ChartColumn, Check, ChevronDown, Inbox, MoonStar, Settings2, SlidersHorizontal, Sparkles, Stethoscope, UserRound, X } from "lucide-react";
import {
  approveEvolutionProposal, fetchLocalSkills,
  fetchPersonasConfig, rejectEvolutionProposal, savePersonasConfig,
} from "../api";
import { useDomains } from "../domains";
import { useT } from "../i18n";
import { fetchLearnedHabits, fetchMemoryProposals } from "../memoryApi";
import type { LearnedHabitsResponse, MemoryProposal } from "../memoryTypes";
import type { LocalSkillDoc, PersonasConfig } from "../types";
import { errMsg } from "../utils/common";
import type { ToastFn } from "../utils/useTodoActions";
import { MarkdownBody } from "./MarkdownBody";
import { DreamRunsLog } from "./memory/DreamRunsLog";
import { MemoryCheckupCard } from "./memory/MemoryCheckupCard";
import { MemoryEvalCard } from "./memory/MemoryEvalCard";
import { MemoryPanel } from "./memory/MemoryPanel";
import { MemoryProposalCard } from "./memory/MemoryProposalCard";
import { MemorySettingsCard } from "./memory/MemorySettingsCard";
import { NoteEditProposalCard } from "./notes/NoteEditProposalCard";
import { SettingsTabBar } from "./settings/SettingsTabBar";
import { Badge, Button, Popover, PopoverContent, PopoverTrigger, SegmentedControl, Select, Skeleton, Textarea } from "./ui";

type MainSection = "memory" | "proposals" | "skills";
type MaintSection = "checkup" | "dreams" | "eval" | "settings";
type Section = MainSection | MaintSection;

const MAINT_ITEMS: { value: MaintSection; icon: typeof Stethoscope }[] = [
  { value: "checkup", icon: Stethoscope },
  { value: "dreams", icon: MoonStar },
  { value: "eval", icon: ChartColumn },
  { value: "settings", icon: Settings2 },
];

const isMaintSection = (s: Section): s is MaintSection => MAINT_ITEMS.some((m) => m.value === s);

function PanelSection({ icon: Icon, title, badge, desc, right, children }: {
  icon: typeof Sparkles; title: ReactNode; badge?: ReactNode; desc?: string; right?: ReactNode; children: ReactNode;
}) {
  return (
    <section className="space-y-3 rounded-xl border border-stone-200/90 bg-white p-4">
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div>
          <div className="flex items-center gap-2"><Icon className="h-4 w-4 text-stone-700" /><h3 className="text-sm font-semibold text-stone-900">{title}</h3>{badge}</div>
          {desc && <p className="mt-0.5 text-xs text-stone-500">{desc}</p>}
        </div>
        {right}
      </div>
      {children}
    </section>
  );
}

/** Settings → Memory & skills: memory browser (with integrated search), proposals, skills & personas, and maintenance tools. */
export function EvolutionPanel({ onToast, onChanged }: { onToast: ToastFn; onChanged?: () => void }) {
  const domains = useDomains();
  const t = useT();
  const te = t.evolution;
  const [section, setSection] = useState<Section>("memory");
  const [maintOpen, setMaintOpen] = useState(false);
  const [focusProposal, setFocusProposal] = useState<string | null>(null);
  const [loaded, setLoaded] = useState(false);
  const [proposals, setProposals] = useState<MemoryProposal[]>([]);
  const [habits, setHabits] = useState<LearnedHabitsResponse["domains"]>([]);
  const [skills, setSkills] = useState<LocalSkillDoc[]>([]);
  const [tab, setTab] = useState<"pending" | "history">("pending");
  const [busyId, setBusyId] = useState<string | null>(null);
  const [personasSaved, setPersonasSaved] = useState<PersonasConfig | null>(null), [personasDraft, setPersonasDraft] = useState<PersonasConfig | null>(null);
  const [savingPersonas, setSavingPersonas] = useState(false);

  const load = useCallback(async () => {
    try {
      const [pRes, sRes, perRes, hRes] = await Promise.all([fetchMemoryProposals(), fetchLocalSkills(), fetchPersonasConfig(), fetchLearnedHabits()]);
      setHabits(hRes.domains ?? []);
      setProposals(pRes.proposals ?? []); setSkills(sRes.skills ?? []);
      setPersonasSaved(perRes.config); setPersonasDraft(perRes.config);
    } catch (err) { onToast(errMsg(err, te.loadFailed), { tone: "error" }); }
    finally { setLoaded(true); }
  }, [onToast, te]);

  useEffect(() => { void load(); }, [load]);
  // The settings dialog stays mounted; refresh proposals whenever their tab is opened.
  useEffect(() => { if (section === "proposals") void load(); }, [section, load]);

  const personasDirty = useMemo(() => Boolean(personasSaved && personasDraft && JSON.stringify(personasSaved) !== JSON.stringify(personasDraft)), [personasSaved, personasDraft]);
  const memoryProposals = useMemo(() => proposals.filter((p) => p.kind === "memory_update"), [proposals]);
  const noteProposals = useMemo(() => proposals.filter((p) => p.kind === "note_edit"), [proposals]);
  const pendingNotes = useMemo(() => noteProposals.filter((p) => p.status === "pending_approval"), [noteProposals]);
  const resolvedNotes = useMemo(() => noteProposals.filter((p) => p.status !== "pending_approval"), [noteProposals]);
  const skillProposals = useMemo(() => proposals.filter((p) => p.kind === "skill_evolution"), [proposals]);
  const pendingProposals = useMemo(() => skillProposals.filter((p) => p.status === "pending_approval"), [skillProposals]);
  const resolvedProposals = useMemo(() => skillProposals.filter((p) => p.status !== "pending_approval"), [skillProposals]);
  const pendingMemory = memoryProposals.filter((p) => p.status === "pending_approval").length;
  const reloadAfterMemoryChange = useCallback(async () => { await load(); onChanged?.(); }, [load, onChanged]);

  async function actProposal(p: MemoryProposal, approve: boolean) {
    if (busyId) return;
    setBusyId(p.id);
    try {
      if (approve) {
        const res = await approveEvolutionProposal(p.id, p.content_hash);
        onToast(te.approved(res.applied_path || p.title)); await load(); onChanged?.();
      } else { await rejectEvolutionProposal(p.id); onToast(te.rejected); await load(); }
    } catch (err) { onToast(errMsg(err, approve ? te.approveFailed : te.rejectFailed), { tone: "error" }); }
    finally { setBusyId(null); }
  }

  async function handleSavePersonas() {
    if (!personasDraft) return;
    setSavingPersonas(true);
    try {
      const res = await savePersonasConfig(personasDraft);
      setPersonasSaved(res.config); setPersonasDraft(res.config); onToast(te.personasSaved);
    } catch (err) { onToast(errMsg(err, te.personasSaveFailed), { tone: "error" }); }
    finally { setSavingPersonas(false); }
  }

  if (!loaded) return <div className="space-y-4"><Skeleton className="h-28 w-full rounded-xl" /><Skeleton className="h-36 w-full rounded-xl" /></div>;

  const shownProposals = tab === "pending" ? pendingProposals : resolvedProposals;
  const shownNotes = tab === "pending" ? pendingNotes : resolvedNotes;
  const pendingTotal = pendingMemory + pendingNotes.length + pendingProposals.length;
  const mainSections: { value: Section; label: string; count?: number }[] = [
    { value: "memory", label: te.sections.memory },
    { value: "proposals", label: te.sections.proposals, count: pendingTotal || undefined },
    { value: "skills", label: te.sections.skills },
  ];
  const activeMaint = MAINT_ITEMS.find((m) => m.value === section);
  const openProposal = (id: string) => { setFocusProposal(id); setSection("proposals"); };

  return (
    <div className="space-y-4">
      <SettingsTabBar tab={section}>
        <SegmentedControl value={section} onChange={(v) => { setSection(v); setFocusProposal(null); }} size="md"
          options={mainSections.map((s) => ({ value: s.value, label: s.label, count: s.count }))} />

        <Popover open={maintOpen} onOpenChange={setMaintOpen}>
          <PopoverTrigger asChild>
            <button
              type="button"
              className={`inline-flex h-8 items-center gap-1.5 rounded-lg border px-2.5 text-xs font-medium transition ${
                activeMaint
                  ? "border-stone-900 bg-stone-900 text-white shadow-2xs"
                  : "border-stone-200 bg-white text-stone-600 hover:border-stone-300 hover:bg-stone-50 hover:text-stone-900"
              }`}
            >
              <SlidersHorizontal className="h-3.5 w-3.5" />
              <span>{activeMaint ? te.maintActive(te.maint[activeMaint.value].short) : te.maintMenu}</span>
              <ChevronDown className="h-3.5 w-3.5 opacity-70" />
            </button>
          </PopoverTrigger>
          <PopoverContent align="end" className="w-64 p-1.5">
            <div className="space-y-0.5">
              {MAINT_ITEMS.map(({ value, icon: Icon }) => {
                const { label, hint } = te.maint[value];
                const active = section === value;
                return (
                  <button
                    key={value}
                    type="button"
                    onClick={() => { setSection(value); setFocusProposal(null); setMaintOpen(false); }}
                    className={`flex w-full items-start gap-2.5 rounded-lg px-2.5 py-2 text-left transition ${
                      active ? "bg-stone-100 text-stone-900" : "text-stone-700 hover:bg-stone-50 hover:text-stone-900"
                    }`}
                  >
                    <Icon className={`mt-0.5 h-3.5 w-3.5 shrink-0 ${active ? "text-stone-900" : "text-stone-400"}`} />
                    <span className="min-w-0 flex-1">
                      <span className={`block text-xs ${active ? "font-semibold" : "font-medium"}`}>{label}</span>
                      <span className="mt-0.5 block text-2xs text-stone-400">{hint}</span>
                    </span>
                  </button>
                );
              })}
            </div>
          </PopoverContent>
        </Popover>
      </SettingsTabBar>

      {section === "memory" && <MemoryPanel habits={habits} onHabitsChanged={load} onToast={onToast} />}

      {section === "proposals" && (
        <PanelSection icon={Inbox} title={te.memoryProposals} badge={pendingMemory > 0 && <Badge tone="indigo">{te.pendingCount(pendingMemory)}</Badge>}>
          <MemoryProposalCard proposals={memoryProposals} onToast={onToast} onChanged={reloadAfterMemoryChange} focusId={focusProposal} />
        </PanelSection>
      )}

      {section === "proposals" && noteProposals.length > 0 && (
        <PanelSection
          icon={BookMarked}
          title={t.notes.proposal.sectionTitle}
          badge={pendingNotes.length > 0 && <Badge tone="indigo">{te.pendingCount(pendingNotes.length)}</Badge>}
          right={<SegmentedControl value={tab} onChange={(v) => setTab(v as "pending" | "history")} options={[{ value: "pending", label: te.tabPending(pendingNotes.length) }, { value: "history", label: te.tabHistory(resolvedNotes.length) }]} />}
        >
          {shownNotes.length === 0 ? (
            <div className="rounded-lg border border-dashed border-stone-200 bg-stone-50/60 px-4 py-6 text-center text-xs text-stone-500">
              {tab === "pending" ? t.notes.proposal.emptyPending : t.notes.proposal.emptyHistory}
            </div>
          ) : (
            <div className="space-y-2.5">
              {shownNotes.map((p) => (
                <NoteEditProposalCard
                  key={p.id}
                  proposal={p}
                  busy={busyId === p.id}
                  onApprove={() => void actProposal(p, true)}
                  onReject={() => void actProposal(p, false)}
                />
              ))}
            </div>
          )}
        </PanelSection>
      )}

      {isMaintSection(section) && (
        <div className="space-y-3">
          <div className="flex items-center justify-between gap-2">
            <SegmentedControl
              value={section}
              onChange={(v) => setSection(v as MaintSection)}
              options={MAINT_ITEMS.map((m) => ({ value: m.value, label: te.maint[m.value].short }))}
            />
          </div>

          {section === "checkup" && (
            <PanelSection icon={Stethoscope} title={te.maint.checkup.label}>
              <MemoryCheckupCard onToast={onToast} onOpenProposal={openProposal} onChanged={load} />
            </PanelSection>
          )}

          {section === "dreams" && (
            <PanelSection icon={MoonStar} title={te.maint.dreams.label}>
              <DreamRunsLog onToast={onToast} onOpenProposal={openProposal} />
            </PanelSection>
          )}

          {section === "eval" && (
            <PanelSection icon={ChartColumn} title={te.maint.eval.label}>
              <MemoryEvalCard onToast={onToast} />
            </PanelSection>
          )}

          {section === "settings" && (
            <PanelSection icon={Settings2} title={te.maint.settings.label}>
              <MemorySettingsCard onToast={onToast} />
            </PanelSection>
          )}
        </div>
      )}

      {section === "proposals" && <PanelSection
        icon={Sparkles} title={te.skillProposals}
        badge={pendingProposals.length > 0 && <Badge tone="indigo">{te.pendingCount(pendingProposals.length)}</Badge>}
        right={<SegmentedControl value={tab} onChange={(v) => setTab(v as "pending" | "history")} options={[{ value: "pending", label: te.tabPending(pendingProposals.length) }, { value: "history", label: te.tabHistory(resolvedProposals.length) }]} />}
      >
        {shownProposals.length === 0 ? (
          <div className="rounded-lg border border-dashed border-stone-200 bg-stone-50/60 px-4 py-6 text-center text-xs text-stone-500">
            {tab === "pending" ? te.emptyPending : te.emptyHistory}
          </div>
        ) : (
          <div className="space-y-2.5">
            {shownProposals.map((p) => (
              <div key={p.id} className="space-y-2 rounded-xl border border-stone-200/90 bg-stone-50/40 p-3.5">
                <div className="flex flex-wrap items-center gap-2">
                  <Badge tone="violet">{te.skillEvolution}</Badge>
                  <Badge tone="neutral">{p.scope === "global" ? te.global : (domains.byId[p.scope]?.label ?? p.scope)}</Badge>
                  <span className="text-sm font-medium text-stone-900">{p.title}</span>
                  {p.status !== "pending_approval" && <Badge tone={p.status === "approved" ? "success" : "neutral"}>{p.status === "approved" ? te.applied : te.rejectedBadge}</Badge>}
                </div>
                {p.reason && <p className="text-xs text-stone-500">{p.reason}</p>}
                <div className="rounded-lg border border-stone-200/80 bg-white px-3 py-2 text-xs text-stone-700"><MarkdownBody markdown={p.content} /></div>
                <div className="flex flex-wrap items-center justify-between gap-2 pt-0.5">
                  <span className="text-xs text-stone-500">{te.target(p.target, p.section_or_skill, p.applied_path)}</span>
                  {p.status === "pending_approval" && (
                    <div className="flex items-center gap-1.5">
                      <Button variant="ghost" size="sm" disabled={busyId !== null} onClick={() => void actProposal(p, false)}><X className="h-3.5 w-3.5" />{te.reject}</Button>
                      <Button variant="primary" size="sm" loading={busyId === p.id} disabled={busyId !== null && busyId !== p.id} onClick={() => void actProposal(p, true)}><Check className="h-3.5 w-3.5" />{te.approve}</Button>
                    </div>
                  )}
                </div>
              </div>
            ))}
          </div>
        )}
      </PanelSection>}

      {section === "skills" && <PanelSection icon={BookOpen} title={te.localSkills(skills.length)}>
        {skills.length === 0 ? (
          <p className="text-xs text-stone-500">{te.noSkills}</p>
        ) : (
          <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
            {skills.map((sk) => (
              <div key={sk.id} className="space-y-1.5 rounded-lg border border-stone-200/80 bg-stone-50/40 p-3">
                <div className="flex items-center gap-1.5">
                  <span className="text-sm font-medium text-stone-900">{sk.title}</span>{sk.mode === "session" ? <Badge tone="violet">{te.sessionMode}</Badge> : <Badge tone="neutral">{sk.mode}</Badge>}{sk.local && <Badge tone="indigo">{te.local}</Badge>}
                </div>
                {sk.description && <p className="text-xs text-stone-600">{sk.description}</p>}
                <div className="flex flex-wrap gap-1 pt-0.5">
                  {sk.domains.map((d) => <Badge key={`d-${d}`} tone="neutral">{te.domainBadge(d === "*" ? te.all : (domains.byId[d]?.short_label ?? d))}</Badge>)}
                  {sk.triggers.slice(0, 4).map((tr) => <Badge key={`t-${tr}`} tone="neutral">#{tr}</Badge>)}
                </div>
              </div>
            ))}
          </div>
        )}
      </PanelSection>}

      {section === "skills" && personasDraft && (
        <PanelSection
          icon={UserRound} title={te.personas}
          desc={te.personasDesc}
          right={<div className="w-40"><Select value={personasDraft.default_persona} onValueChange={(default_persona) => setPersonasDraft({ ...personasDraft, default_persona })} options={personasDraft.personas.map((p) => ({ value: p.id, label: te.defaultPersona(p.label) }))} /></div>}
        >
          <div className="space-y-2.5">
            {personasDraft.personas.map((p, idx) => (
              <div key={p.id} className="space-y-2 rounded-lg border border-stone-200/80 bg-stone-50/40 p-3">
                <div className="flex flex-wrap items-center gap-2">
                  <Badge tone="indigo">/{p.id}</Badge><span className="text-sm font-medium text-stone-900">{p.label}</span>
                  {p.domains.map((d) => <Badge key={`${p.id}-${d}`} tone="neutral">{d === "all" ? te.allDomains : (domains.byId[d]?.short_label ?? d)}</Badge>)}
                </div>
                <Textarea rows={2} value={p.prompt_fragment} placeholder={te.promptPlaceholder}
                  onChange={(e) => setPersonasDraft({ ...personasDraft, personas: personasDraft.personas.map((r, i) => (i === idx ? { ...r, prompt_fragment: e.target.value } : r)) })} />
              </div>
            ))}
          </div>
          {personasDirty && <div className="flex justify-end"><Button variant="primary" size="sm" loading={savingPersonas} onClick={() => void handleSavePersonas()}>{te.savePersonas}</Button></div>}
        </PanelSection>
      )}
    </div>
  );
}
