import { useEffect, useState, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import { decide as send } from "../api";
import { useNow } from "../hooks";
import { chatLabel, t, toolTitle } from "../i18n";
import { TimeRing } from "../Icons";
import { isLong, type Permission } from "../logic/model.ts";
import { decideVerdict, type Decision } from "../logic/results.ts";
import { clock, secondsLeft } from "../logic/time.ts";
import { animateLayout } from "../motion";
import type { Desk, Route } from "../nav";
import { Fold } from "../Rich";
import { useTheme } from "../theme";
import { Screen } from "../Screen";
import { Button, Txt, styles } from "../ui";
import { DecideBar, Placeholder, VerdictNote, useDecide, type Primary } from "./decision";
import { WorkspaceTag } from "./Home";

export function PermissionScreen({
  route,
  desk,
}: {
  route: Extract<Route, { kind: "permission" }>;
  desk: Desk;
}): ReactNode {
  const { inbox, nav } = desk;
  const { data } = inbox;
  const c = useTheme();
  const decide = useDecide(desk, route);
  const now = useNow(1000);
  const live = data?.permissions.find((p) => p.id === route.id) ?? null;
  // A decided request leaves the list; what it was about stays on screen next to the result.
  const [last, setLast] = useState<Permission | null>(live);
  useEffect(() => {
    if (live) setLast(live);
  }, [live]);
  const shown = live ?? last;
  if (!data || !shown) return <Placeholder desk={desk} gone={t.permission.gone} />;

  const outcome = decide.verdict?.outcome;
  const final = outcome && outcome !== "unknown" && outcome !== "busy";
  const key = `permission:${shown.id}`;
  const left = secondsLeft(shown.deadline, now);
  const waiting = Boolean(live) && left > 0 && !final;
  const long = isLong(shown.input) && !desk.opened.has(key);
  const act = (decision: Decision) =>
    decide.run(
      decision,
      decision === "deny" ? null : t.lock.allowPrompt,
      () => send(shown, decision),
      (r) => decideVerdict(r, decision),
    );
  const read = () => {
    animateLayout();
    desk.markOpened(key);
  };
  const primary: Primary = long
    ? { label: t.permission.read, soft: true, onPress: read }
    : { label: t.permission.once, onPress: () => act("allow_once") };
  let footer: ReactNode = null;
  if (waiting || decide.stage !== "idle") {
    footer = desk.canApprove ? (
      <DecideBar decide={decide} reject={t.permission.deny} primary={primary} onReject={() => act("deny")} />
    ) : (
      <Txt tone="inkMuted" style={styles.centerText}>
        {t.task.viewOnly}
      </Txt>
    );
  }
  return (
    <Screen onBack={nav.back} footer={footer} onRefresh={() => void inbox.reload()}>
      <View style={styles.titleBlock}>
        <Txt size="title" bold>
          {toolTitle(shown.tool)}
        </Txt>
        <View style={styles.wrap}>
          <WorkspaceTag data={data} id={shown.domain} />
          <Txt size="small" tone="inkMuted">
            {t.home.kind.permission}
          </Txt>
        </View>
      </View>
      <View
        style={[
          styles.card,
          local.input,
          { backgroundColor: long ? c.shell : c.card, boxShadow: c.cardShadow },
        ]}
      >
        <Fold closed={long} onOpen={read}>
          <Txt mono style={local.inputText}>
            {shown.input}
          </Txt>
        </Fold>
      </View>
      {final ? (
        <Txt medium style={styles.inset}>
          {[t.outcome[outcome], decide.verdict?.reason].filter(Boolean).join("\n")}
        </Txt>
      ) : (
        <VerdictNote decide={decide} waiting={waiting} desk={desk} />
      )}
      {!waiting && !final && !decide.checking && (
        <Txt tone="inkSoft" style={styles.inset}>
          {t.permission.gone}
        </Txt>
      )}
      {waiting && (
        <View style={[styles.line, styles.inset, local.timeLeft]}>
          <TimeRing seconds={left} size={24} />
          <Txt tone="inkSoft" style={styles.digits}>
            {t.home.left(clock(left))}
          </Txt>
        </View>
      )}
      {waiting && desk.canApprove && shown.chatAllowed && !long && (
        <Button
          label={chatLabel(shown.tool)}
          held={decide.busy !== null}
          disabled={decide.checking}
          onPress={() => act("allow_session")}
        />
      )}
    </Screen>
  );
}

const local = StyleSheet.create({
  input: { padding: 16 },
  inputText: { fontSize: 14, lineHeight: 22 },
  timeLeft: { gap: 10 },
});
