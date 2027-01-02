import { useState, type ReactNode } from "react";
import { ChevronDown, Mail, MailOpen, Pencil, Plus, Trash2, UserRoundPlus } from "lucide-react";
import { useT } from "../../../i18n";
import type { ChatSessionSummary, ChildView } from "../../../types";
import { cn } from "../../../utils/cn";
import { readJsonStorage, writeJsonStorage } from "../../../utils/common";
import { BotFigure } from "../../BotFigure";
import { ContextMenu, Tooltip, type ContextMenuItem } from "../../ui";
import { FOCUS } from "../ChildTopicRows";
import { END_CLS, sessionMark, topicRowCls } from "../TopicRowParts";
import { TopicDot, TopicStateText } from "../TopicStatus";
import { childrenSummary } from "../childTopics";
import { CrewLineup } from "./CrewLineup";
import { leadLook, memberLook } from "./crewLooks";
import { crewNews, leadMark, memberMark, MEMBERS_MAX, type CrewRow, type MemberRow } from "./crewRows";

/** What the topic list needs of `useCrews`. */
export interface CrewListActions {
  rows: CrewRow[];
  /** The member whose page is shown, as `crew/member`. */
  openKey: string | null;
  onAdd: () => void;
  onAddMember: (row: CrewRow) => void;
  onOpenLead: (row: CrewRow) => void;
  onOpenMember: (row: CrewRow, member: MemberRow) => void;
  /** Opens the dialog for the look and the name of a lead, or of a member. */
  onEdit: (row: CrewRow, member?: MemberRow) => void;
  onDelete: (row: CrewRow) => void;
}

const EXPANDED_KEY = "zeno.ask.expandedCrews";
const PLUS = cn("inline-flex size-6 shrink-0 items-center justify-center rounded-md text-stone-400 transition hover:bg-stone-200/60 hover:text-stone-800", FOCUS);

function MemberItem({ member, selected, compact, menu, onOpen }: { member: MemberRow; selected: boolean; compact?: boolean; menu: ContextMenuItem[]; onOpen: () => void }) {
  const tt = useT(), t = tt.ask.topics;
  const mark = memberMark(member.child);
  // The turning arc says enough on its own.
  const text = mark && (mark.text ?? (mark.status === "running" ? null : t.state[mark.status]));
  return (
    <ContextMenu items={menu} label={tt.crews.menuOf(member.name)}>
      <li className={cn(topicRowCls(selected, compact), "pr-1")}>
        <button
          type="button" aria-current={selected ? "page" : undefined} onClick={onOpen}
          className={cn("flex h-10 min-w-0 flex-1 items-center gap-2.5 rounded-lg pr-1.5 pl-3.5 text-left", FOCUS)}
        >
          <BotFigure size={32} look={memberLook(member.id, member.logo)} />
          <span className="min-w-0 flex-1 truncate text-sm" title={member.child?.reason ? `${member.name}\n${member.child.reason}` : member.name}>{member.name}</span>
          {mark && text && <TopicStateText status={mark.status} text={text} />}
        </button>
        <span className={cn(END_CLS, "w-5")}>{mark && <TopicDot status={mark.status} label={text ? undefined : t.state[mark.status]} />}</span>
      </li>
    </ContextMenu>
  );
}

/** The crews of the tab "Bot". Folded, a crew stands in one line (`CrewLineup`); unfolded, each member has a row with its name. */
export function CrewList({ crews, activeId, isNewDraft, streaming, unreadIds, openTopicId, topicOpen, compact, onSetUnread, othersOf }: {
  crews: CrewListActions;
  activeId: string; isNewDraft: boolean; streaming: boolean; unreadIds: Set<string>;
  /** Some child topic or member covers the chat. */
  topicOpen: boolean;
  openTopicId?: string;
  compact?: boolean;
  onSetUnread: (session: ChatSessionSummary, unread: boolean) => void;
  /** The rows of ordinary child topics, as under any topic. */
  othersOf: (title: string, others: ChildView[]) => ReactNode;
}) {
  const tt = useT(), t = tt.crews, ts = tt.ask.sessions;
  const [expanded, setExpanded] = useState<string[]>(() => { const saved = readJsonStorage<unknown>(EXPANDED_KEY, []); return Array.isArray(saved) ? saved.map(String) : []; });
  if (!crews.rows.length) return <p className="px-2.5 text-xs text-stone-400">{t.none}</p>;
  const toggle = (id: string) => {
    const known = expanded.filter((x) => x === id || crews.rows.some((r) => r.id === x));
    const next = known.includes(id) ? known.filter((x) => x !== id) : [...known, id];
    setExpanded(next); writeJsonStorage(EXPANDED_KEY, next);
  };

  const memberMenu = (row: CrewRow, member: MemberRow): ContextMenuItem[] => [{ icon: Pencil, label: t.edit, disabled: !row.crew, takesFocus: true, onSelect: () => crews.onEdit(row, member) }];
  const crewItem = (row: CrewRow) => {
    const { lead } = row, current = activeId === lead.id && !isNewDraft, selected = current && !topicOpen;
    const working = Boolean(lead.running || (current && streaming)), mark = leadMark(row, working), unread = unreadIds.has(lead.id);
    const canAdd = row.crew !== null && row.members.length < MEMBERS_MAX, add = canAdd ? () => crews.onAddMember(row) : null;
    const foldable = row.members.length + row.others.length > 0, open = foldable && expanded.includes(row.id);
    // Folded, only the open one of the other topics stays in view, and one dot stands for the rest.
    const others = open ? row.others : row.others.filter((c) => c.id === openTopicId), hidden = open ? null : childrenSummary(row.others);
    const menu = [
      { icon: Pencil, label: t.edit, disabled: !row.crew, takesFocus: true, onSelect: () => crews.onEdit(row) },
      { icon: UserRoundPlus, label: t.addMember, disabled: !canAdd, takesFocus: true, onSelect: () => crews.onAddMember(row) },
      { icon: unread ? MailOpen : Mail, label: unread ? ts.markRead : ts.markUnread, disabled: selected, onSelect: () => onSetUnread(lead, !unread) },
      { icon: Trash2, label: t.remove, danger: true, separated: true, onSelect: () => crews.onDelete(row) },
    ];
    const note = lead.pending_permission ? <span className="shrink-0 text-xs font-medium text-amber-800">{ts.waitingPermission}</span>
      : open && mark === "needs_owner" ? <TopicStateText status={mark} />
      : (open || !crewNews(row)) && lead.queue_count ? <span className="shrink-0 text-xs font-normal text-stone-500">{ts.queued(lead.queue_count)}</span> : null;
    // In a line the members show their own state, so the lead's mark is only about the lead.
    const turning = open ? mark === "running" : working;
    const own = open && mark === "needs_owner" && !lead.pending_permission ? <TopicDot status={mark} /> : sessionMark(ts, { running: turning, pendingPermission: lead.pending_permission, unread });
    const fold = foldable && (
      <Tooltip content={hidden ? `${t.expand} · ${tt.ask.topics.summary[hidden]}` : open ? t.collapse : t.expand}>
        <button
          type="button" aria-expanded={open} aria-label={(open ? t.collapseOf : t.expandOf)(row.name)} onClick={() => toggle(row.id)}
          className={cn(PLUS, "w-auto min-w-6 gap-1 px-1.25")}
        >
          {hidden && <TopicDot status={hidden} label={tt.ask.topics.summary[hidden]} />}
          <ChevronDown className={cn("h-3.5 w-3.5 transition-transform", !open && "-rotate-90")} aria-hidden="true" />
        </button>
      </Tooltip>
    );
    return (
      <>
        <ContextMenu items={menu} label={t.menuOf(row.name)}>
          {open ? (
            <div className={cn(topicRowCls(selected, compact), "pr-1")}>
              <button
                type="button" aria-current={selected ? "page" : undefined} onClick={() => crews.onOpenLead(row)}
                className={cn("flex h-14 min-w-0 flex-1 items-center gap-2.5 rounded-lg pr-1.5 pl-2 text-left", FOCUS)}
              >
                <BotFigure size={44} look={leadLook(row.id, row.logo)} />
                <span className="min-w-0 flex-1 truncate text-sm font-medium" title={row.name}>{row.name}</span>
                {note}
              </button>
              {own && <span className={cn(END_CLS, "w-5")}>{own}</span>}
              {fold}
            </div>
          ) : (
            // The menu needs an element of its own to open from.
            <div>
              <CrewLineup
                row={row} selected={selected} compact={compact} note={note} onAdd={add}
                openId={row.members.find((m) => crews.openKey === `${row.id}/${m.id}`)?.id ?? null}
                end={<>{own && <span className={cn(END_CLS, "w-5")}>{own}</span>}{fold}</>}
                onOpenLead={() => crews.onOpenLead(row)} onOpenMember={(m) => crews.onOpenMember(row, m)} menuOf={(m) => memberMenu(row, m)}
              />
            </div>
          )}
        </ContextMenu>
        {open && (
          <ul aria-label={t.membersOf(row.name)} className="space-y-px">
            {row.members.map((m) => (
              <MemberItem key={m.id} member={m} compact={compact} selected={crews.openKey === `${row.id}/${m.id}`} menu={memberMenu(row, m)} onOpen={() => crews.onOpenMember(row, m)} />
            ))}
            {add && (
              <li className={topicRowCls(false, compact)}>
                <button type="button" onClick={add} aria-label={t.addMemberTo(row.name)} className={cn("flex h-10 min-w-0 flex-1 items-center gap-2.5 rounded-lg pl-3.5 text-left text-sm text-stone-500", FOCUS)}>
                  <span className="flex size-8 shrink-0 items-center justify-center"><Plus className="h-3.5 w-3.5" aria-hidden="true" /></span>{t.addMember}
                </button>
              </li>
            )}
          </ul>
        )}
        {others.length > 0 && othersOf(row.name, others)}
      </>
    );
  };

  return (
    <section aria-label={t.group} className="space-y-1">
      {crews.rows.map((row) => <div key={row.id} className="space-y-px">{crewItem(row)}</div>)}
    </section>
  );
}
