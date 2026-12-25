import { useEffect, type ReactNode } from "react";
import { View } from "react-native";
import { approveGroup, rejectGroup } from "../api";
import { useNow } from "../hooks";
import { cardState, groupState, t } from "../i18n";
import { Icon } from "../Icons";
import {
  canApproveGroup,
  groupCards,
  groupVersion,
  isPending,
  mentionsRelease,
  unread,
  type Group,
} from "../logic/model.ts";
import { approveGroupVerdict, rejectGroupVerdict, type Verdict } from "../logic/results.ts";
import type { Desk, Route } from "../nav";
import { Rich } from "../Rich";
import { useTheme } from "../theme";
import { Screen } from "../Screen";
import { ItemCard, Link, Note, Section, Txt, styles } from "../ui";
import { StateLine } from "./CardScreen";
import { DecideBar, Placeholder, VerdictNote, useDecide, type Primary } from "./decision";
import { WorkspaceTag } from "./Home";

/** Right after approving, the answer says more than the group's status. */
function stateText(group: Group, verdict: Verdict | null): string {
  if (verdict?.outcome === "partial") {
    return t.group.partial(verdict.startedCount ?? 0, verdict.failedCount ?? 0);
  }
  return verdict?.outcome === "noneStarted" ? t.outcome.noneStarted : groupState(group.status);
}

function stateTone(status: string): "live" | "danger" | "plain" {
  if (status === "partial") return "danger";
  return status === "running" || status === "summarizing" ? "live" : "plain";
}

export function GroupScreen({
  route,
  desk,
}: {
  route: Extract<Route, { kind: "group" }>;
  desk: Desk;
}): ReactNode {
  const { inbox, nav } = desk;
  const { data } = inbox;
  const c = useTheme();
  const decide = useDecide(desk, route);
  const now = useNow(30_000);
  const group = data?.groups.find((g) => g.id === route.id) ?? null;
  const version = group ? groupVersion(group) : null;
  useEffect(() => {
    if (version && !route.seen) nav.replace(route, { ...route, seen: version });
  }, [version, route, nav]);
  if (!data || !group || version === null) return <Placeholder desk={desk} gone={t.common.missing} />;

  const waiting = group.status === "pending";
  const cards = groupCards(group);
  const left = waiting ? unread(cards, desk.opened) : [];
  const next = left[0];
  const changed = waiting && Boolean(route.seen) && route.seen !== version;
  const files = waiting && cards.some((card) => isPending(card) && card.waitingInputs);
  const { verdict } = decide;
  const open = (id: string) => nav.push({ kind: "card", id, readOnly: waiting || id === group.reviewId });
  const markSeen = () => {
    decide.clear();
    nav.replace(route, { ...route, seen: version });
  };

  let primary: Primary | undefined;
  if (next) {
    primary = { label: t.task.read, soft: true, onPress: () => open(next.id), blocked: changed };
  } else if (!files) {
    primary = {
      label: t.task.approve,
      blocked: changed || !canApproveGroup(group),
      onPress: () =>
        decide.run("approve", t.lock.approvePrompt, () => approveGroup(group), approveGroupVerdict),
    };
  }

  let footer: ReactNode;
  if (!waiting && decide.stage === "idle") {
    footer = null;
  } else if (waiting && !desk.canApprove) {
    footer = (
      <Txt tone="inkMuted" style={styles.centerText}>
        {t.task.viewOnly}
      </Txt>
    );
  } else {
    footer = (
      <DecideBar
        decide={decide}
        hint={files ? t.task.waitingInputs : null}
        reject={t.task.reject}
        primary={primary}
        onReject={() => decide.run("reject", null, () => rejectGroup(group), rejectGroupVerdict)}
      />
    );
  }

  return (
    <Screen onBack={nav.back} footer={footer} onRefresh={() => void inbox.reload()}>
      <View style={styles.titleBlock}>
        <Txt size="title" bold>
          {group.title || t.home.kind.group}
        </Txt>
        <View style={styles.wrap}>
          <WorkspaceTag data={data} id={group.domain} />
          <Txt size="small" tone="inkMuted">
            {t.group.count(cards.length)}
          </Txt>
          <Txt size="small" tone="inkMuted" style={styles.digits}>
            {t.age(now - group.createdAt)}
          </Txt>
        </View>
      </View>
      {!waiting && <StateLine text={stateText(group, verdict)} tone={stateTone(group.status)} />}
      {changed ? (
        <Note tone="amber" action={<Link label={t.task.seen} onPress={markSeen} />}>
          {t.task.changed}
        </Note>
      ) : (
        <VerdictNote decide={decide} waiting={waiting} desk={desk} />
      )}
      {waiting && cards.some((card) => isPending(card) && mentionsRelease(card)) && (
        <Note tone="amber">{t.task.release}</Note>
      )}
      {group.summary ? (
        <Section label={t.task.summary}>
          <Rich text={group.summary} exact />
        </Section>
      ) : null}
      <View style={styles.stack}>
        {cards.map((card) => (
          <ItemCard key={card.id} onPress={() => open(card.id)}>
            <View style={styles.itemBody}>
              <Txt size="heading" medium>
                {card.title || t.common.untitled}
              </Txt>
              <View style={styles.wrap}>
                <WorkspaceTag data={data} id={card.domain} />
                {card.id === group.reviewId && (
                  <Txt size="small" tone="inkMuted">
                    {t.group.review}
                  </Txt>
                )}
                {left.includes(card) && (
                  <Txt size="small" tone="brandInk">
                    {t.group.unread}
                  </Txt>
                )}
                {/* The final check starts by itself after the others; a task the approval left out waits on its own. */}
                {(!isPending(card) || (!waiting && card.id !== group.reviewId)) && (
                  <Txt size="small" tone={card.status === "failed" ? "danger" : "inkMuted"}>
                    {cardState(card)}
                  </Txt>
                )}
              </View>
              {isPending(card) && card.target === "folder" && (
                <Txt size="small" tone="amber">
                  {`${t.task.target.folder} · ${card.repoName || card.repoPath}`}
                </Txt>
              )}
            </View>
            <Icon name="next" size={18} color={c.inkMuted} />
          </ItemCard>
        ))}
      </View>
    </Screen>
  );
}
