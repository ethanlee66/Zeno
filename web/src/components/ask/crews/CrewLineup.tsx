import { useState, type ReactNode } from "react";
import { Plus } from "lucide-react";
import { useT } from "../../../i18n";
import { cn } from "../../../utils/cn";
import { BotFigure } from "../../BotFigure";
import { FOCUS } from "../ChildTopicRows";
import { topicRowCls } from "../TopicRowParts";
import { ContextMenu, type ContextMenuItem } from "../../ui";
import { TopicDot, TopicStateText } from "../TopicStatus";
import { leadLook, memberLook } from "./crewLooks";
import { crewNews, memberMark, type CrewRow, type MemberRow } from "./crewRows";

/**
 * A folded crew: the lead in front, its members in a line next to it. The lead's row names the member that is pointed
 * at, else the one that has something to say, else the one whose page is open.
 */
export function CrewLineup({ row, selected, openId, compact, note, end, onOpenLead, onOpenMember, menuOf, onAdd }: {
  row: CrewRow; selected: boolean; compact?: boolean;
  /** The member whose page is shown. */
  openId: string | null;
  /** What the lead itself has to say; it goes before the news of a member. */
  note: ReactNode;
  /** The last columns of the lead's row. */
  end: ReactNode;
  onOpenLead: () => void;
  onOpenMember: (member: MemberRow) => void;
  menuOf: (member: MemberRow) => ContextMenuItem[];
  /** Null: no member can be added. */
  onAdd: (() => void) | null;
}) {
  const tt = useT(), t = tt.crews, states = tt.ask.topics.state;
  const [pointed, setPointed] = useState<string | null>(null);
  const news = crewNews(row), open = row.members.find((m) => m.id === openId), alone = row.members.length === 0;
  const pointing = (name: string) => ({
    onPointerEnter: () => setPointed(name), onPointerLeave: () => setPointed(null), onFocus: () => setPointed(name), onBlur: () => setPointed(null),
  });
  const named = (name: string, className?: string) => <span className={cn("min-w-0 truncate text-xs font-normal text-stone-500", className)}>{name}</span>;
  const said = pointed ? named(pointed, "text-stone-900") : note || (news ? <>{named(news.member.name)}<TopicStateText status={news.mark.status} text={news.mark.text} /></> : open && named(open.name));
  const place = "pointer-events-auto relative flex h-8 items-center justify-center rounded-lg transition";

  return (
    <div className={cn(topicRowCls(selected, compact), "relative block", open && "bg-pill")}>
      <button
        type="button" aria-label={row.name} title={row.name} aria-current={selected ? "page" : undefined} onClick={onOpenLead}
        className={cn("absolute inset-0 flex items-start rounded-lg pt-[17px] pl-2", FOCUS)}
      >
        <BotFigure size={44} look={leadLook(row.id, row.logo)} />
      </button>
      <div className="pointer-events-none relative pt-1 pr-1 pb-1.5 pl-[58px]">
        <div className="flex h-7 items-center gap-1.5">
          <span className="max-w-3/5 shrink-0 truncate text-sm font-medium">{row.name}</span>
          <span className="flex min-w-0 flex-1 items-center justify-end gap-1">{said}</span>
          <span className="pointer-events-auto flex shrink-0 items-center">{end}</span>
        </div>
        <ul aria-label={t.membersOf(row.name)} className="flex flex-wrap gap-0.5">
          {row.members.map((m) => {
            const mark = memberMark(m.child), status = mark?.status, shown = m.id === openId;
            return (
              <li key={m.id}>
                <ContextMenu items={menuOf(m)} label={t.menuOf(m.name)}>
                  <button
                    type="button" aria-current={shown ? "page" : undefined} onClick={() => onOpenMember(m)} {...pointing(m.name)}
                    aria-label={mark ? `${m.name} · ${mark.text ?? states[mark.status]}` : m.name}
                    className={cn(place, "w-[34px]", shown ? "bg-white shadow-pill-active" : "hover:-translate-y-0.5", FOCUS)}
                  >
                    <BotFigure size={26} look={memberLook(m.id, m.logo)} busy={status === "running"} sign={status === "needs_owner" ? "waiting" : status === "failed" ? "failed" : null} />
                    {(status === "result" || status === "queued") && <TopicDot status={status} className="absolute top-0.5 right-0.5" />}
                  </button>
                </ContextMenu>
              </li>
            );
          })}
          {onAdd && (
            <li>
              <button
                type="button" onClick={onAdd} aria-label={t.addMemberTo(row.name)}
                className={cn(
                  place, "text-stone-500 hover:text-stone-900", FOCUS,
                  alone ? "gap-1.5 pr-2 text-sm" : "w-[34px] opacity-0 group-hover:opacity-100 focus-visible:opacity-100 [@media(hover:none)]:opacity-100",
                )}
              >
                <Plus className="h-3.5 w-3.5" aria-hidden="true" />{alone && t.addMember}
              </button>
            </li>
          )}
        </ul>
      </div>
    </div>
  );
}
