import { useState, type ReactNode } from "react";
import { ChevronRight, Plus, X } from "lucide-react";
import type { CrewMember } from "../../../crewTypes";
import { useT } from "../../../i18n";
import { cn } from "../../../utils/cn";
import type { ToastFn } from "../../../utils/useTodoActions";
import { encodeBot, type BotLook } from "../../../logo/botLook";
import { FieldError } from "../../FormBits";
import { Button, Dialog, DialogContent, DialogTitle, Input, SegmentedControl, Textarea, Tooltip } from "../../ui";
import { BotFigure } from "../../BotFigure";
import { FOCUS } from "../ChildTopicRows";
import type { MemberPage } from "../ChildTopicPage";
import { leadLook, memberLook } from "./crewLooks";
import { DUTY_MAX, isComplete, MEMBERS_MAX, NAME_MAX, type CrewRow, type MemberPatch } from "./crewRows";
import { CrewRepos } from "./CrewRepos";
import { LeadHandover } from "./LeadHandover";
import { LOOK_DIALOG, LookPicker } from "./LookPicker";
import { MemberNotes } from "./MemberNotes";
import { FirstTalk, TalkBox, TalkLines } from "./MemberTalk";
import { ProfileField } from "./ProfileField";
import type { Crews, CrewTab } from "./useCrews";

/** As the server checks them. */
const BRIEF_MAX = 2000;

export function CrewTabs({ tab, onTab }: { tab: CrewTab; onTab: (tab: CrewTab) => void }) {
  const t = useT().crews.tabs;
  return <SegmentedControl<CrewTab> value={tab} onChange={onTab} options={[{ value: "talk", label: t.talk }, { value: "profile", label: t.profile }]} />;
}

/** A bot in the title bar of its page; a click changes its look. */
export function EditableBot({ look, name, onEdit }: { look: BotLook; name: string; onEdit: () => void }) {
  const t = useT().crews;
  return (
    <Tooltip content={t.edit}>
      <button type="button" aria-label={t.editOf(name)} onClick={onEdit} className={cn("rounded-[28%] transition-transform hover:scale-110", FOCUS)}><BotFigure size={32} look={look} /></button>
    </Tooltip>
  );
}

/** The title bar of a lead's topic where the topic list is beside it; elsewhere the bar with the switcher has the tabs. */
export function LeadHeader({ row, crews }: { row: CrewRow; crews: Crews }) {
  return (
    <header className="hidden shrink-0 items-center gap-2.5 border-b border-line bg-surface px-4 py-2 sm:px-6 md:flex">
      <EditableBot look={leadLook(row.id, row.logo)} name={row.name} onEdit={() => crews.list.onEdit(row)} />
      <h2 className="min-w-0 flex-1 truncate text-base font-semibold text-ink" title={row.name}>{row.name}</h2>
      <CrewTabs tab={crews.tab} onTab={crews.setTab} />
    </header>
  );
}

function NameField({ value, onChange }: { value: string; onChange: (next: string) => void }) {
  const t = useT().crews;
  return (
    <ProfileField label={t.name}>
      <Input value={value} maxLength={NAME_MAX} aria-label={t.name} error={!value.trim()} onChange={(e) => onChange(e.target.value)} className="max-w-64" />
      <FieldError message={value.trim() ? null : t.nameRequired} className="mt-1" />
    </ProfileField>
  );
}

function LogoField({ look, onChange }: { look: BotLook; onChange: (logo: string) => void }) {
  const t = useT().crews;
  const [open, setOpen] = useState(false);
  return (
    <ProfileField label={t.logo}>
      <div className="flex items-center gap-3">
        <BotFigure size={56} look={look} />
        <Button variant="secondary" size="sm" onClick={() => setOpen(true)}>{t.changeLogo}</Button>
      </div>
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent className={cn("max-h-[90vh] overflow-y-auto p-6", LOOK_DIALOG)} aria-label={t.logo}>
          <DialogTitle className="mb-5 text-base font-semibold text-stone-900">{t.logo}</DialogTitle>
          <LookPicker look={look} onLook={(next) => onChange(encodeBot(next))} />
          <div className="mt-5 flex justify-end"><Button variant="primary" size="md" onClick={() => setOpen(false)}>{t.done}</Button></div>
        </DialogContent>
      </Dialog>
    </ProfileField>
  );
}

/** The page with its fields; what was changed is saved for the whole crew, from whichever of its pages. */
function Page({ row, crews, children }: { row: CrewRow; crews: Crews; children: ReactNode }) {
  const t = useT().crews;
  const crew = crews.drafted(row);
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="min-h-0 flex-1 overflow-y-auto px-4 py-3 sm:px-6"><div className="mx-auto max-w-[680px] divide-y divide-line">{children}</div></div>
      {crews.isDirty(row) && (
        <div className="shrink-0 border-t border-line px-4 py-2.5 sm:px-6">
          <div className="mx-auto flex max-w-[680px] justify-end gap-1.5">
            <Button variant="secondary" size="sm" disabled={crews.saving} onClick={() => crews.discard(row)}>{t.discard}</Button>
            <Button variant="primary" size="sm" loading={crews.saving} disabled={!crew || !isComplete(crew)} onClick={() => void crews.save(row)}>{t.save}</Button>
          </div>
        </div>
      )}
    </div>
  );
}

export function LeadProfile({ row, crews }: { row: CrewRow; crews: Crews }) {
  const t = useT().crews;
  const crew = crews.drafted(row);
  if (!crew) return null;
  const memberRow = (m: CrewMember) => (
    <li key={m.id} className="flex items-center gap-1">
      <button
        type="button" onClick={() => crews.openMember(row, { id: m.id, childId: row.members.find((x) => x.id === m.id)?.childId ?? null }, "profile")}
        className={`group flex min-w-0 flex-1 items-center gap-2.5 rounded-lg py-2 text-left ${FOCUS}`}
      >
        <BotFigure size={26} look={memberLook(m.id, m.logo)} />
        <span className="max-w-32 shrink-0 truncate text-sm text-ink" title={m.name}>{m.name || t.newMember}</span>
        <span className="min-w-0 flex-1 truncate text-xs text-ink-3" title={m.duty}>{m.duty}</span>
        <ChevronRight className="h-3.5 w-3.5 shrink-0 text-ink-3 opacity-0 transition group-hover:opacity-100" aria-hidden="true" />
      </button>
      <Tooltip content={t.removeMember(m.name)}>
        <Button
          variant="danger-ghost" size="icon-xs" aria-label={t.removeMember(m.name)}
          onClick={() => crews.editMember(row, m.id, null)}
        >
          <X className="h-3.5 w-3.5" aria-hidden="true" />
        </Button>
      </Tooltip>
    </li>
  );
  return (
    <Page row={row} crews={crews}>
      <LogoField look={leadLook(row.id, crew.logo)} onChange={(logo) => crews.edit(row, { logo })} />
      <NameField value={crew.name} onChange={(name) => crews.edit(row, { name })} />
      <ProfileField label={t.repo}><CrewRepos key={row.id} crew={crew} onChange={(other_repos) => crews.edit(row, { other_repos })} /></ProfileField>
      <ProfileField label={t.brief}>
        <Textarea value={crew.brief} maxLength={BRIEF_MAX} rows={4} aria-label={t.brief} onChange={(e) => crews.edit(row, { brief: e.target.value })} />
      </ProfileField>
      <ProfileField label={t.members}>
        <ul>{crew.members.map(memberRow)}</ul>
        {crew.members.length < MEMBERS_MAX && (
          <Button variant="ghost" size="sm" onClick={() => crews.list.onAddMember(row)} className="-ml-2.5 mt-1"><Plus className="h-3.5 w-3.5" aria-hidden="true" />{t.addMember}</Button>
        )}
      </ProfileField>
      <LeadHandover key={row.id} crewId={row.id} />
    </Page>
  );
}

export function MemberProfile({ row, memberId, crews, onToast }: { row: CrewRow; memberId: string; crews: Crews; onToast: ToastFn }) {
  const t = useT().crews;
  const member = crews.drafted(row)?.members.find((m) => m.id === memberId);
  if (!member) return null;
  const edit = (change: MemberPatch) => crews.editMember(row, memberId, change);
  return (
    <Page row={row} crews={crews}>
      <LogoField look={memberLook(member.id, member.logo)} onChange={(logo) => edit({ logo })} />
      <NameField value={member.name} onChange={(name) => edit({ name })} />
      <ProfileField label={t.duty}>
        <Textarea value={member.duty} maxLength={DUTY_MAX} rows={6} aria-label={t.duty} onChange={(e) => edit({ duty: e.target.value })} />
        {/* Said in its chat, and only there. */}
        {member.kind !== "build" && <p className="mt-1.5 text-xs text-ink-3">{member.kind === "check" ? t.checksOnly : t.looksOnly}</p>}
      </ProfileField>
      <MemberNotes key={`${row.id}/${memberId}`} crewId={row.id} memberId={memberId} onToast={onToast} />
    </Page>
  );
}

/** What the page of the member that is open shows around its thread. */
export function memberPage(crews: Crews, onToast: ToastFn): MemberPage | undefined {
  const { page, member, talk } = crews;
  if (!page || !member) return undefined;
  const since = Date.parse(member.child?.created_at ?? ""), isEarlier = (at: string) => !(Date.parse(at) > since);
  const lines = talk.lines ?? [], later = lines.filter((l) => !isEarlier(l.at));
  return {
    name: member.name, kind: member.kind, look: memberLook(member.id, member.logo), leadChat: page.row.lead.id, tab: crews.tab, onTab: crews.setTab, onEdit: () => crews.list.onEdit(page.row, member),
    profile: <MemberProfile row={page.row} memberId={member.id} crews={crews} onToast={onToast} />,
    firstTalk: <FirstTalk talk={talk} name={member.name} duty={member.duty} onToast={onToast} />,
    before: <TalkLines lines={lines.filter((l) => isEarlier(l.at))} />,
    after: <TalkLines lines={later} sending={talk.sending} />,
    box: <TalkBox talk={talk} placeholder={crews.toMember(member.name)} onToast={onToast} />,
  };
}
