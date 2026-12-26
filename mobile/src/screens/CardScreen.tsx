import { useState, type ReactNode } from "react";
import { useCard } from "../hooks";
import { cardState, t } from "../i18n";
import { hasTalk, isLongRich, type Card, type Snapshot } from "../logic/model.ts";
import { animateLayout } from "../motion";
import type { Desk, Route } from "../nav";
import { Fold, Rich } from "../Rich";
import { Screen } from "../Screen";
import { useChildOf } from "../topics";
import { Link, Note, Section } from "../ui";
import { Placeholder } from "./decision";
import { ChildScreen } from "./session/ChildScreen";
import { SessionScreen } from "./session/SessionScreen";
import { Acceptance, Effect, Files, More, StateLine, TaskTitle } from "./session/TaskDetails";

type CardRoute = Extract<Route, { kind: "card" }>;

/** A record without a conversation: it can only be read. */
function RecordPage({ card, data, desk }: { card: Card; data: Snapshot; desk: Desk }) {
  const [open, setOpen] = useState(false);
  const show = () => {
    animateLayout();
    setOpen(true);
  };
  return (
    <Screen onBack={desk.nav.back} onRefresh={() => void desk.inbox.reload()}>
      <TaskTitle card={card} data={data} />
      <StateLine
        text={cardState(card)}
        tone={card.status === "failed" ? "danger" : card.status === "executing" ? "live" : "plain"}
      />
      {card.status === "rejected" && card.rejectReason ? <Note>{card.rejectReason}</Note> : null}
      {card.status === "failed" && card.lastError ? <Note tone="danger">{card.lastError}</Note> : null}
      <Effect card={card} />
      <Acceptance card={card} />
      <Files card={card} data={data} />
      <Section label={t.task.prompt}>
        <Fold closed={!open && isLongRich(card.prompt)} onOpen={show}>
          <Rich text={card.prompt} exact />
        </Fold>
      </Section>
      <More card={card} />
    </Screen>
  );
}

export function CardScreen({ route, desk, active }: { route: CardRoute; desk: Desk; active: boolean }): ReactNode {
  const { inbox, nav } = desk;
  const { data } = inbox;
  const [tries, setTries] = useState(0);
  const { card, failed } = useCard(route.id, inbox, String(tries));
  const child = useChildOf(route.readOnly ? null : route.id);
  if (child) return <ChildScreen id={child.id} route={route} desk={desk} active={active} />;
  if (failed) {
    return (
      <Screen onBack={nav.back}>
        <Note tone="amber" action={<Link label={t.common.retry} onPress={() => setTries(tries + 1)} />}>
          {t.common.loadFailed}
        </Note>
      </Screen>
    );
  }
  // `null`: still on its way.
  if (!data || card === undefined) return <Placeholder desk={desk} gone={t.common.missing} />;
  if (card === null) return <Placeholder desk={desk} gone={t.common.loading} />;
  if (!hasTalk(card)) return <RecordPage card={card} data={data} desk={desk} />;
  return (
    <SessionScreen
      route={route}
      desk={desk}
      data={data}
      listed={card}
      active={active}
      readOnly={route.readOnly}
      onMoved={(id) => nav.replace(route, { kind: "card", id })}
    />
  );
}
