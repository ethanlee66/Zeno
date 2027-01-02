import { useState, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import { BotFigure } from "../../BotFigure";
import { t } from "../../i18n";
import { Icon, Spinner } from "../../Icons";
import { leadLook, memberLook } from "../../logic/crewLooks.ts";
import { childrenNews, crewNews, memberMark, type CrewRow, type MemberMark, type MemberRow, type News } from "../../logic/crews.ts";
import { animateLayout } from "../../motion";
import { routeKey, type Route } from "../../nav";
import { useTheme, type Theme } from "../../theme";
import { Dot, ItemCard, Press, Txt, styles } from "../../ui";
import { Children, StatusNote, nested } from "./TopicRows";

/** The crews that were unfolded, as long as the app runs. */
const unfolded = new Set<string>();

export const newsName = (news: News): string => (news === "result" ? t.chat.child.news : t.chat.child[news]);
export function newsColor(news: News, c: Theme): string {
  switch (news) {
    case "needs_owner":
      return c.amberDot;
    case "running":
      return c.brand;
    case "failed":
      return c.danger;
    case "result":
      return c.live;
    case "queued":
      return c.inkMuted;
  }
}
const TONES = { needs_owner: "amber", running: "brandInk", failed: "danger", result: "live", queued: "inkMuted" } as const;
const textOf = (mark: MemberMark): string => mark.text ?? newsName(mark.status);

const MarkText = ({ mark }: { mark: MemberMark }) => (
  <Txt size="small" medium tone={TONES[mark.status]} lines={1} style={local.kept}>
    {textOf(mark)}
  </Txt>
);

function MemberFigure({ member, mark }: { member: MemberRow; mark: MemberMark | null }) {
  const c = useTheme();
  const status = mark?.status;
  return (
    <View>
      <BotFigure
        size={28}
        look={memberLook(member.id, member.logo)}
        busy={status === "running"}
        sign={status === "needs_owner" ? "waiting" : status === "failed" ? "failed" : null}
      />
      {status === "result" && (
        <View style={local.corner}>
          <Dot color={c.live} />
        </View>
      )}
      {status === "queued" && <View style={[local.corner, local.hollow, { borderColor: c.inkMuted }]} />}
    </View>
  );
}

interface MemberProps {
  member: MemberRow;
  selected: boolean;
  /** Undefined: it has never worked, so there is nothing to open. */
  onOpen?: () => void;
}
/** A member in the line of a folded crew. */
function MemberSpot({ member, selected, onOpen }: MemberProps) {
  const c = useTheme();
  const mark = memberMark(member.child);
  return (
    <Press flat onPress={onOpen} selected={selected} label={mark ? `${member.name}, ${textOf(mark)}` : member.name}>
      {(pressed) => (
        <View style={[local.spot, (pressed || selected) && { backgroundColor: c.line }]}>
          <MemberFigure member={member} mark={mark} />
        </View>
      )}
    </Press>
  );
}
function MemberLine({ member, selected, onOpen }: MemberProps) {
  const c = useTheme();
  const mark = memberMark(member.child);
  return (
    <Press flat onPress={onOpen} selected={selected}>
      {(pressed) => (
        <View style={[styles.line, nested.row, (pressed || selected) && { backgroundColor: c.held }]}>
          <MemberFigure member={member} mark={mark} />
          <Txt lines={1} medium={selected} style={styles.shrink}>
            {member.name}
          </Txt>
          {mark && <MarkText mark={mark} />}
        </View>
      )}
    </Press>
  );
}

/** A crew: the lead in front, its members in a line next to it. Unfolded, each member has a row with its name. */
export function CrewCard({
  row,
  selected,
  selectedChildId,
  onOpen,
}: {
  row: CrewRow;
  selected: string | null;
  selectedChildId: string | null;
  onOpen: (r: Route) => void;
}): ReactNode {
  const c = useTheme();
  const { id, name, logo, lead, members } = row;
  const foldable = members.length + row.others.length > 0;
  const [isUnfolded, setUnfolded] = useState(() => unfolded.has(id));
  const open = foldable && isUnfolded;
  const toggle = () => {
    animateLayout(200);
    if (open) unfolded.delete(id);
    else unfolded.add(id);
    setUnfolded(!open);
  };
  // Folded, only the open one of the other topics stays in view, and one dot stands for the rest.
  const others = open ? row.others : row.others.filter((x) => x.id === selectedChildId);
  const hidden = open ? null : childrenNews(row.others.filter((x) => x.id !== selectedChildId));
  const news = open ? null : crewNews(row);
  const look = leadLook(id, logo);
  const route: Route = { kind: "chat", id: lead.id, domain: lead.domain };
  const memberProps = (member: MemberRow): MemberProps => {
    const { childId } = member;
    return {
      member,
      selected: childId !== null && childId === selectedChildId,
      onOpen: childId ? () => onOpen({ kind: "child", id: childId }) : undefined,
    };
  };
  const foldLabel = (open ? t.chat.foldCrew : t.chat.unfoldCrew)(name);
  return (
    <View>
      <ItemCard selected={selected === routeKey(route)} color={look.color} onPress={() => onOpen(route)}>
        <BotFigure size={44} look={look} />
        <View style={[styles.itemBody, local.body]}>
          <View style={styles.line}>
            <Txt medium lines={1} style={local.name}>
              {name}
            </Txt>
            <View style={[styles.line, local.news]}>
              {/* What the lead itself asks goes before the news of a member. */}
              {lead.needsOwner || !news ? (
                <StatusNote topic={lead} />
              ) : (
                <>
                  <Txt size="small" tone="inkMuted" lines={1} style={local.shrinks}>
                    {news.member.name}
                  </Txt>
                  <MarkText mark={news.mark} />
                </>
              )}
            </View>
          </View>
          {!open && members.length > 0 && (
            <View style={local.members}>
              {members.map((m) => (
                <MemberSpot key={m.id} {...memberProps(m)} />
              ))}
            </View>
          )}
        </View>
        {lead.running && !lead.needsOwner && <Spinner size={16} />}
        {foldable && (
          <Press
            flat
            onPress={toggle}
            expanded={open}
            label={hidden ? `${foldLabel}, ${newsName(hidden)}` : foldLabel}
            slop={4}
            style={local.foldPlace}
          >
            <View style={local.fold}>
              {hidden && <Dot color={newsColor(hidden, c)} size={6} />}
              <View style={open && local.turned}>
                <Icon name="down" size={17} color={c.inkMuted} />
              </View>
            </View>
          </Press>
        )}
      </ItemCard>
      {open && members.length > 0 && (
        <View style={[nested.list, { borderLeftColor: c.line }]}>
          {members.map((m) => (
            <MemberLine key={m.id} {...memberProps(m)} />
          ))}
        </View>
      )}
      {others.length > 0 && <Children items={others} selectedChildId={selectedChildId} onOpen={onOpen} />}
    </View>
  );
}

const local = StyleSheet.create({
  body: { gap: 0 },
  name: { flexShrink: 1, maxWidth: "60%" },
  news: { flex: 1, justifyContent: "flex-end", gap: 5 },
  shrinks: { flexShrink: 1 },
  /** A note can be longer than its place; the name next to it gives way first. */
  kept: { flexShrink: 0, maxWidth: "75%" },
  members: { flexDirection: "row", flexWrap: "wrap", marginLeft: -4 },
  spot: { width: 38, height: 40, alignItems: "center", justifyContent: "center", borderRadius: 10, borderCurve: "continuous" },
  corner: { position: "absolute", top: -1, right: -1 },
  hollow: { width: 7, height: 7, borderRadius: 4, borderWidth: 1.5 },
  foldPlace: { marginRight: -8 },
  fold: { minWidth: 34, height: 40, flexDirection: "row", alignItems: "center", justifyContent: "center", gap: 5 },
  turned: { transform: [{ rotate: "180deg" }] },
});
