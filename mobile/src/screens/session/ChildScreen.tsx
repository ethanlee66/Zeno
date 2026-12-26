import type { ReactNode } from "react";
import { View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useCard } from "../../hooks";
import { childState, t } from "../../i18n";
import { hasTalk } from "../../logic/model.ts";
import type { Desk, Route } from "../../nav";
import { TopBar } from "../../Screen";
import { SpreadButton } from "../../Spread";
import { Button, Link, Note, Txt, styles } from "../../ui";
import { useChild } from "../../useChild";
import { ThreadBones } from "../chat/ChatScreen";
import { Adding } from "../chat/MessageView";
import { stateTone } from "../chat/SubagentList";
import { Thread, ThreadPage } from "../chat/Thread";
import { WorkspaceTag } from "../Home";
import { ChildNote, SourceLink } from "./ChildParts";
import { SessionScreen } from "./SessionScreen";

/** A child topic: its session, or what Zeno asked for as long as that has not started. */
export function ChildScreen({
  id,
  route,
  desk,
  active,
}: {
  id: string;
  route: Route;
  desk: Desk;
  active: boolean;
}): ReactNode {
  const { inbox, nav, canSend } = desk;
  const insets = useSafeAreaInsets();
  const view = useChild(id, active, canSend);
  const { page, loaded, missing, failed, reload } = view;
  const child = page?.child;
  const { card, failed: cardFailed } = useCard(child?.taskId ?? null, inbox, child?.updatedAt);
  const { data } = inbox;
  if (data && card && hasTalk(card)) {
    return (
      <SessionScreen
        key={card.id}
        route={route}
        desk={desk}
        data={data}
        listed={card}
        active={active}
        child={view}
        onMoved={() => void reload()}
      />
    );
  }
  const awaitsCard = Boolean(child?.taskId) && card === null && !cardFailed;
  const loading = !missing && (awaitsCard || (!loaded && !page?.dispatches.length));
  const retry = () => void Promise.all([reload(), inbox.reload()]);
  const isBroken = failed || cardFailed || (!data && inbox.failed);
  const { todoId = null, domain = "" } = child ?? {};
  return (
    <ThreadPage
      active={active}
      bar={
        <TopBar
          title={child ? child.title || t.chat.newTopic : ""}
          taps
          below={
            child && (
              <View style={styles.line} pointerEvents="box-none">
                <Txt size="small" tone={stateTone(child.state)}>
                  {childState(child.state, child.unseen)}
                </Txt>
                {data && child.domain ? <WorkspaceTag data={data} id={child.domain} /> : null}
                <SourceLink child={child} nav={nav} />
              </View>
            )
          }
          onBack={nav.back}
          right={<SpreadButton />}
        />
      }
      input={
        <View style={[styles.stack, styles.inset, { paddingBottom: insets.bottom + 10 }]}>
          {missing && <Note>{t.common.missing}</Note>}
          {isBroken && !missing && (
            <Note tone="amber" action={<Link label={t.common.retry} onPress={retry} />}>
              {page ? t.common.stale : t.common.loadFailed}
            </Note>
          )}
          {page && !missing && (
            <ChildNote page={page} canSend={canSend} running={child?.state === "running"} full onDone={reload} />
          )}
          {todoId && !missing && (
            <Button label={t.session.openTodo} onPress={() => nav.push({ kind: "todo", id: todoId, domain })} />
          )}
        </View>
      }
    >
      {(end) =>
        loading && !isBroken ? (
          <ThreadBones />
        ) : (
          <Thread end={end}>
            {page?.dispatches.map((d) => <Adding key={d.id} text={d.message} hint={t.chat.relayed} />)}
          </Thread>
        )
      }
    </ThreadPage>
  );
}
