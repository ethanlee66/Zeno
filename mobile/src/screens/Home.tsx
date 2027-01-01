import { useEffect, useMemo, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import Animated, { useAnimatedStyle, useSharedValue, withSpring, type SharedValue } from "react-native-reanimated";
import type { LinkState } from "../../modules/zeno-link/src/ZenoLink";
import { useNow } from "../hooks";
import { t } from "../i18n";
import { Icon } from "../Icons";
import { MAIN } from "../logic/chat.ts";
import { homeView } from "../logic/home.ts";
import type { PinStore } from "../logic/pinStore.ts";
import type { TodoSegment } from "../logic/todos.ts";
import { Resting, SETTLE } from "../motion";
import type { Desk, Route } from "../nav";
import { useTheme } from "../theme";
import { Dot, Press, Txt, styles } from "../ui";
import { usePinned } from "../usePins";
import { useTodoState } from "../useTodos";
import { Dock, type HomeTab } from "./home/Dock";
import { WaitingTab } from "./home/WaitingTab";
import { TodoTab } from "./todos/TodoTab";

export { WorkspaceTag } from "./home/WorkspaceTag";
export type { HomeTab };

const CHAT = `chat:${MAIN}`;

/** The computer and whether it can be reached; in words only when it can't. */
function Computer({ link, onPress }: { link: LinkState; onPress: () => void }) {
  const c = useTheme();
  const online = link.connection === "online";
  const name = t.connection[link.connection];
  return (
    <Press label={`${t.status.title}: ${name}`} onPress={onPress}>
      {(pressed) => (
        <View
          style={[
            styles.round,
            !online && [styles.line, local.words],
            { backgroundColor: pressed ? c.held : c.card, boxShadow: c.cardShadow },
          ]}
        >
          <Icon name="computer" size={20} color={online ? c.ink : c.inkMuted} />
          {online ? (
            <View style={[local.light, { borderColor: c.card }]}>
              <Dot color={c.live} size={7} />
            </View>
          ) : (
            <Txt size="small" medium tone="amber">
              {name}
            </Txt>
          )}
        </View>
      )}
    </Press>
  );
}

function Page({ index, at, children }: { index: number; at: SharedValue<number>; children: ReactNode }) {
  const look = useAnimatedStyle(() => {
    const away = at.value - index;
    return { opacity: Math.max(0, 1 - Math.abs(away) * 1.6), transform: [{ translateX: away * -46 }] };
  });
  return <Animated.View style={[StyleSheet.absoluteFill, look]}>{children}</Animated.View>;
}

/** Both lists stay in place, so each keeps where it was scrolled to. */
export function Home({
  desk,
  pins,
  link,
  tab,
  onTab,
  todoSegment,
  onTodoSegment,
  covered,
  selected,
  onOpen,
}: {
  desk: Desk;
  pins: PinStore;
  link: LinkState;
  tab: HomeTab;
  onTab: (tab: HomeTab) => void;
  todoSegment: TodoSegment;
  onTodoSegment: (segment: TodoSegment) => void;
  covered: boolean;
  selected: string | null;
  onOpen: (r: Route) => void;
}): ReactNode {
  const { data } = desk.inbox;
  const now = useNow(30_000);
  const { data: todos, dismissed } = useTodoState(desk.todos);
  const pinned = usePinned(pins);
  const waiting = useMemo(
    () => (data ? homeView({ inbox: data, todos, dismissed, pinned }, now).waiting : 0),
    [data, todos, dismissed, pinned, now],
  );
  const index = tab === "todos" ? 1 : 0;
  const at = useSharedValue(index);
  useEffect(() => {
    at.value = withSpring(index, SETTLE);
  }, [index, at]);
  const computer = <Computer link={link} onPress={() => onOpen({ kind: "status" })} />;
  const common = { computer, selected, onOpen };
  return (
    <View style={styles.fill}>
      <View
        style={styles.fill}
        pointerEvents={index === 0 ? "auto" : "none"}
        importantForAccessibility={index === 0 ? "auto" : "no-hide-descendants"}
      >
        <Page index={0} at={at}>
          <Resting value={covered || index !== 0}>
            <WaitingTab {...common} inbox={desk.inbox} todos={desk.todos} pins={pins} covered={covered || index !== 0} />
          </Resting>
        </Page>
      </View>
      <View
        style={StyleSheet.absoluteFill}
        pointerEvents={index === 1 ? "auto" : "none"}
        importantForAccessibility={index === 1 ? "auto" : "no-hide-descendants"}
      >
        <Page index={1} at={at}>
          <Resting value={covered || index !== 1}>
            <TodoTab {...common} desk={desk} segment={todoSegment} onSegment={onTodoSegment} />
          </Resting>
        </Page>
      </View>
      <Dock
        tab={tab}
        at={at}
        waiting={waiting}
        chatOpen={selected === CHAT}
        onTab={onTab}
        onChat={() => onOpen({ kind: "chat", id: MAIN })}
      />
    </View>
  );
}

const local = StyleSheet.create({
  words: { width: "auto", paddingHorizontal: 14 },
  light: { position: "absolute", right: 4, bottom: 5, borderWidth: 2, borderRadius: 6 },
});
