import type { ReactNode } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import type { LinkState } from "../../../modules/zeno-link/src/ZenoLink";
import { t } from "../../i18n";
import { Icon } from "../../Icons";
import { MAIN } from "../../logic/chat.ts";
import { Mark } from "../../Mark";
import { useTheme } from "../../theme";
import { Press, Txt, styles } from "../../ui";

/** What is waiting for a decision, and the to-dos. */
export type HomeTab = "waiting" | "todos";

/** The two lists, in the place of a title. */
export function Tabs({
  tab,
  waiting,
  onTab,
}: {
  tab: HomeTab;
  waiting: number;
  onTab: (tab: HomeTab) => void;
}): ReactNode {
  const item = (id: HomeTab, label: string, count: number) => {
    const selected = tab === id;
    return (
      <Pressable
        accessibilityRole="tab"
        accessibilityState={{ selected }}
        accessibilityLabel={count > 0 ? `${label}, ${t.todos.count(count)}` : label}
        onPress={() => onTab(id)}
        hitSlop={6}
        style={local.tab}
      >
        <Txt size="title" bold tone={selected ? "ink" : "inkMuted"} lines={1}>
          {label}
        </Txt>
        {count > 0 && (
          <Txt size="small" medium tone={selected ? "inkSoft" : "inkMuted"} style={styles.digits}>
            {count}
          </Txt>
        )}
      </Pressable>
    );
  };
  return (
    <View accessibilityRole="tablist" style={local.tabs}>
      {item("waiting", t.home.title, waiting)}
      {item("todos", t.todos.title, 0)}
    </View>
  );
}

export function ConnectionMark({ link, onPress }: { link: LinkState; onPress: () => void }): ReactNode {
  const online = link.connection === "online";
  const connecting = link.connection === "connecting";
  return (
    <Press label={`${t.status.title}: ${t.connection[link.connection]}`} onPress={onPress}>
      <View style={[styles.line, local.connection]}>
        {!online && (
          <Txt size="small" tone="inkSoft">
            {t.connection[link.connection]}
          </Txt>
        )}
        <Mark size={36} busy={connecting} off={!online && !connecting} />
      </View>
    </Press>
  );
}

export const CHAT = `chat:${MAIN}`;
/** Looks like the input it leads to. */
export function AskBar({ onPress }: { onPress: () => void }): ReactNode {
  const c = useTheme();
  return (
    <Press onPress={onPress} label={t.chat.title}>
      {(pressed) => (
        <View style={[local.ask, { backgroundColor: pressed ? c.pill : c.card, boxShadow: c.cardShadow }]}>
          <Txt tone="inkMuted" style={styles.shrink}>
            {t.chat.placeholder}
          </Txt>
          <View style={[local.askButton, { backgroundColor: c.brand }]}>
            <Icon name="send" size={20} color={c.onBrand} />
          </View>
        </View>
      )}
    </Press>
  );
}

const local = StyleSheet.create({
  tabs: { flexDirection: "row", gap: 16 },
  tab: { flexDirection: "row", alignItems: "center", gap: 5, minHeight: 48, flexShrink: 1 },
  connection: { minHeight: 56, paddingHorizontal: 10, gap: 10 },
  ask: { flexDirection: "row", alignItems: "center", borderRadius: 24, minHeight: 48, padding: 5, paddingLeft: 16 },
  askButton: { width: 38, height: 38, borderRadius: 19, alignItems: "center", justifyContent: "center" },
});
