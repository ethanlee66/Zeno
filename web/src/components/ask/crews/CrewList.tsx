import { useState, type ReactNode } from "react";
import { Mail, MailOpen, Pencil, Plus, Trash2, UserRoundPlus, UsersRound } from "lucide-react";
import { useT } from "../../../i18n";
import type { ChatSessionSummary, ChildView } from "../../../types";
import { cn } from "../../../utils/cn";
import { ZenoLogo } from "../../ZenoLogo";
import { Button, ContextMenu, Tooltip } from "../../ui";
import { FOCUS } from "../ChildTopicRows";
import { RenameInput } from "../RenameInput";
import { END_CLS, sessionMark, topicRowCls } from "../TopicRowParts";
import { TopicDot, TopicStateText } from "../TopicStatus";
import { leadLook, memberLook } from "./crewLooks";
import { leadMark, memberMark, MEMBERS_MAX, type CrewRow, type MemberRow } from "./crewRows";

/** What the topic list needs of `useCrews`. */
export interface CrewListActions {
  rows: CrewRow[];
  /** The member whose page is shown, as `crew/member`. */
  openKey: string | null;
  onAdd: () => void;
  onAddMember: (row: CrewRow) => void;
  onOpenLead: (row: CrewRow) => void;
  onOpenMember: (row: CrewRow, member: MemberRow) => void;
  onRename: (id: string, name: string) => Promise<boolean>;
  onDelete: (row: CrewRow) => void;
}

const PLUS = cn("inline-flex size-6 shrink-0 items-center justify-center rounded-md text-stone-400 transition hover:bg-stone-200/60 hover:text-stone-800", FOCUS);

/** Next to "New thread", while there is no crew whose heading has the button. */
export function FirstCrewButton({ crews, className }: { crews: CrewListActions; className?: string }) {
  const t = useT().crews;
  if (crews.rows.length > 0) return null;
  return (
    <Tooltip content={t.add} side="bottom">
      <Button variant="ghost" size="icon-sm" onClick={crews.onAdd} aria-label={t.add} className={cn("text-stone-500 hover:text-stone-900", className)}>
        <UsersRound className="h-4 w-4" aria-hidden="true" />
      </Button>
    </Tooltip>
  );
}

function MemberItem({ member, selected, compact, onOpen }: { member: MemberRow; selected: boolean; compact?: boolean; onOpen: () => void }) {
  const t = useT().ask.topics;
  const mark = memberMark(member.child);
  // The turning arc says enough on its own.
  const text = mark && (mark.text ?? (mark.status === "running" ? null : t.state[mark.status]));
  return (
    <li className={cn(topicRowCls(selected, compact), "pr-1")}>
      <button
        type="button" aria-current={selected ? "page" : undefined} onClick={onOpen}
        className={cn("flex h-8 min-w-0 flex-1 items-center gap-2 rounded-lg pr-1.5 pl-6 text-left", FOCUS)}
      >
        <ZenoLogo size={22} look={memberLook(member.id, member.logo)} animated={false} trackCursor={false} />
        <span className="min-w-0 flex-1 truncate text-sm" title={member.child?.reason ? `${member.name}\n${member.child.reason}` : member.name}>{member.name}</span>
        {mark && text && <TopicStateText status={mark.status} text={text} />}
      </button>
      <span className={cn(END_CLS, "w-5")}>{mark && <TopicDot status={mark.status} label={text ? undefined : t.state[mark.status]} />}</span>
    </li>
  );
}

/** The crews above the other topics. They never fold away: a crew at rest is still there to be talked to. */
export function CrewList({ crews, activeId, isNewDraft, streaming, unreadIds, topicOpen, compact, onSetUnread, othersOf }: {
  crews: CrewListActions;
  activeId: string; isNewDraft: boolean; streaming: boolean; unreadIds: Set<string>;
  /** Some child topic or member covers the chat. */
  topicOpen: boolean;
  compact?: boolean;
  onSetUnread: (session: ChatSessionSummary, unread: boolean) => void;
  /** The rows of ordinary child topics, as under any topic. */
  othersOf: (lead: ChatSessionSummary, title: string, others: ChildView[]) => { toggle: ReactNode; list: ReactNode };
}) {
  const tt = useT(), t = tt.crews, ts = tt.ask.sessions;
  const [renamingId, setRenamingId] = useState<string | null>(null);
  if (!crews.rows.length) return null;

  const leadRow = (row: CrewRow) => {
    if (renamingId === row.id) return <RenameInput title={row.name} label={t.rename} onSave={(next) => crews.onRename(row.id, next)} onClose={() => setRenamingId(null)} />;
    const { lead } = row, current = activeId === lead.id && !isNewDraft, selected = current && !topicOpen;
    const working = Boolean(lead.running || (current && streaming)), mark = leadMark(row, working), unread = unreadIds.has(lead.id);
    const others = othersOf(lead, row.name, row.others);
    const canAdd = row.crew !== null && row.members.length < MEMBERS_MAX;
    const menu = [
      { icon: UserRoundPlus, label: t.addMember, disabled: !canAdd, takesFocus: true, onSelect: () => crews.onAddMember(row) },
      { icon: unread ? MailOpen : Mail, label: unread ? ts.markRead : ts.markUnread, disabled: selected, onSelect: () => onSetUnread(lead, !unread) },
      { icon: Pencil, label: t.rename, disabled: working, takesFocus: true, onSelect: () => setRenamingId(row.id) },
      { icon: Trash2, label: t.remove, danger: true, separated: true, onSelect: () => crews.onDelete(row) },
    ];
    return (
      <>
        <ContextMenu items={menu} label={t.menuOf(row.name)}>
          <div className={cn(topicRowCls(selected, compact), "pr-1")}>
            <button
              type="button" aria-current={selected ? "page" : undefined} onClick={() => crews.onOpenLead(row)}
              className={cn("flex h-8 min-w-0 flex-1 items-center gap-2 rounded-lg pr-1.5 pl-2 text-left", FOCUS)}
            >
              <ZenoLogo size={22} look={leadLook(row.id, row.logo)} animated={false} trackCursor={false} />
              <span className="min-w-0 flex-1 truncate text-sm" title={row.name}>{row.name}</span>
              {lead.pending_permission ? <span className="shrink-0 text-xs font-medium text-amber-800">{ts.waitingPermission}</span>
                : mark === "needs_owner" ? <TopicStateText status={mark} />
                : !!lead.queue_count && <span className="shrink-0 text-xs font-normal text-stone-500">{ts.queued(lead.queue_count)}</span>}
            </button>
            {canAdd && row.members.length > 0 && (
              <Tooltip content={t.addMember} side="bottom">
                <button type="button" onClick={() => crews.onAddMember(row)} aria-label={t.addMemberTo(row.name)} className={cn(PLUS, "opacity-0 group-hover:opacity-100 focus-visible:opacity-100")}><Plus className="h-3.5 w-3.5" aria-hidden="true" /></button>
              </Tooltip>
            )}
            {others.toggle}
            <span className={cn(END_CLS, "w-5")}>
              {mark === "needs_owner" && !lead.pending_permission ? <TopicDot status={mark} /> : sessionMark(ts, { running: mark === "running", pendingPermission: lead.pending_permission, unread })}
            </span>
          </div>
        </ContextMenu>
        <ul aria-label={t.membersOf(row.name)} className="space-y-px">
          {row.members.map((m) => (
            <MemberItem key={m.id} member={m} compact={compact} selected={crews.openKey === `${row.id}/${m.id}`} onOpen={() => crews.onOpenMember(row, m)} />
          ))}
          {row.crew && row.members.length === 0 && (
            <li className={topicRowCls(false, compact)}>
              <button type="button" onClick={() => crews.onAddMember(row)} className={cn("flex h-8 min-w-0 flex-1 items-center gap-2 rounded-lg pl-6 text-left text-sm text-stone-500", FOCUS)}>
                <span className="flex size-[22px] shrink-0 items-center justify-center rounded-md border border-dashed border-stone-300"><Plus className="h-3 w-3" aria-hidden="true" /></span>{t.addMember}
              </button>
            </li>
          )}
        </ul>
        {others.list}
      </>
    );
  };

  return (
    <section aria-label={t.group}>
      <div className="mb-1 flex h-5 items-center justify-between pr-1 pl-2.5">
        <h3 className="text-xs font-medium text-stone-400">{t.group}</h3>
        <Tooltip content={t.add} side="bottom">
          <button type="button" onClick={crews.onAdd} aria-label={t.add} className={PLUS}>
            <Plus className="h-3.5 w-3.5" aria-hidden="true" />
          </button>
        </Tooltip>
      </div>
      <div className="space-y-2">{crews.rows.map((row) => <div key={row.id} className="space-y-px">{leadRow(row)}</div>)}</div>
    </section>
  );
}
