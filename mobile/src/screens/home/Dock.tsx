import { useEffect, type ComponentProps, type ReactNode } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import { GestureDetector, usePanGesture } from "react-native-gesture-handler";
import Animated, {
  useAnimatedReaction,
  useAnimatedStyle,
  useSharedValue,
  withSpring,
  type SharedValue,
} from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { scheduleOnRN } from "react-native-worklets";
import native from "../../../modules/zeno-link/src/ZenoLink";
import { t } from "../../i18n";
import { Icon } from "../../Icons";
import { POP, SETTLE } from "../../motion";
import { Edge } from "../../Screen";
import { useTheme } from "../../theme";
import { Press, Txt, styles } from "../../ui";

/** What is waiting for a decision, and the to-dos. */
export type HomeTab = "waiting" | "todos";
const TABS: readonly HomeTab[] = ["waiting", "todos"];
const ICONS: Record<HomeTab, ComponentProps<typeof Icon>["name"]> = { waiting: "inbox", todos: "todos" };

const HEIGHT = 54;
const PAD = 4;
/** What the dock covers, without the phone's own bar. */
export const DOCK = HEIGHT + 14;

function Badge({ count }: { count: number }) {
  const c = useTheme();
  const size = useSharedValue(1);
  useEffect(() => {
    size.value = 1.35;
    size.value = withSpring(1, POP);
  }, [count, size]);
  const look = useAnimatedStyle(() => ({ transform: [{ scale: size.value }] }));
  if (!count) return null;
  return (
    <Animated.View style={[local.badge, { backgroundColor: c.brand }, look]}>
      <Txt style={[local.badgeText, styles.digits, { color: c.onBrand }]} bold>
        {count > 99 ? "99+" : count}
      </Txt>
    </Animated.View>
  );
}

function Tab({
  id,
  at,
  label,
  count,
  selected,
  onPress,
}: {
  id: HomeTab;
  at: SharedValue<number>;
  label: string;
  count: number;
  selected: boolean;
  onPress: () => void;
}) {
  const c = useTheme();
  const index = TABS.indexOf(id);
  // Both looks lie on top of each other, so the colour follows the finger as well.
  const lit = useAnimatedStyle(() => ({ opacity: Math.max(0, 1 - Math.abs(at.value - index)) }));
  const face = (color: string) => (
    <>
      <Icon name={ICONS[id]} size={21} color={color} />
      <Txt medium style={[local.tabText, { color }]} lines={1}>
        {label}
      </Txt>
    </>
  );
  return (
    <Pressable
      accessibilityRole="tab"
      accessibilityState={{ selected }}
      accessibilityLabel={count > 0 ? `${label}, ${t.todos.count(count)}` : label}
      onPress={onPress}
      style={local.tab}
    >
      <View>
        <View style={local.face}>{face(c.inkMuted)}</View>
        <Animated.View style={[StyleSheet.absoluteFill, local.face, lit]}>{face(c.brandInk)}</Animated.View>
        <Badge count={count} />
      </View>
    </Pressable>
  );
}

/** Where to go, and the way to ask Zeno. The marker can be pulled from one to the other. `at`: 0 for the first tab, 1 for the second. */
export function Dock({
  tab,
  at,
  waiting,
  chatOpen,
  onTab,
  onChat,
}: {
  tab: HomeTab;
  at: SharedValue<number>;
  waiting: number;
  chatOpen: boolean;
  onTab: (tab: HomeTab) => void;
  onChat: () => void;
}): ReactNode {
  const c = useTheme();
  const insets = useSafeAreaInsets();
  const width = useSharedValue(0);
  const from = useSharedValue(0);
  const held = useSharedValue(0);
  const step = () => native.haptic("step");
  const choose = (index: number) => onTab(TABS[index] ?? "waiting");
  useAnimatedReaction(
    () => Math.round(at.value),
    (now, before) => {
      if (before !== null && now !== before && held.value > 0) scheduleOnRN(step);
    },
  );
  const pull = usePanGesture({
    activeOffsetX: [-6, 6],
    onActivate: () => {
      "worklet";
      from.value = at.value;
      held.value = withSpring(1, POP);
    },
    onUpdate: (e) => {
      "worklet";
      if (width.value > 0) at.value = Math.min(1.06, Math.max(-0.06, from.value + e.translationX / width.value));
    },
    onDeactivate: (e) => {
      "worklet";
      const aim = Math.min(1, Math.max(0, Math.round(at.value + e.velocityX / 2400)));
      at.value = withSpring(aim, SETTLE);
      held.value = withSpring(0, POP);
      scheduleOnRN(choose, aim);
    },
  });
  const marker = useAnimatedStyle(() => ({
    width: width.value,
    transform: [{ translateX: at.value * width.value }, { scale: 1 + held.value * 0.05 }],
  }));
  return (
    <>
      <View style={local.fade} pointerEvents="none">
        <Edge height={insets.bottom + DOCK + 14} color={c.shell} from="bottom" />
      </View>
      <View pointerEvents="box-none" style={[local.wrap, { bottom: Math.max(insets.bottom, 10) + 2 }]}>
        <GestureDetector gesture={pull}>
          <Animated.View collapsable={false} style={local.tabsWrap}>
            <View style={[local.bar, { backgroundColor: c.float, borderColor: c.floatLine, boxShadow: c.floatShadow }]}>
              <View
                accessibilityRole="tablist"
                style={local.tabs}
                onLayout={(e) => {
                  width.value = (e.nativeEvent.layout.width - PAD * 2) / TABS.length;
                }}
              >
                <Animated.View style={[local.marker, { backgroundColor: c.well }, marker]} />
                {TABS.map((id) => (
                  <Tab
                    key={id}
                    id={id}
                    at={at}
                    label={id === "waiting" ? t.home.title : t.todos.title}
                    count={id === "waiting" ? waiting : 0}
                    selected={tab === id}
                    onPress={() => {
                      if (id !== tab) native.haptic("step");
                      onTab(id);
                    }}
                  />
                ))}
              </View>
            </View>
          </Animated.View>
        </GestureDetector>
        <Press onPress={onChat} label={t.chat.title} selected={chatOpen}>
          {(pressed) => (
            <View
              style={[
                local.bar,
                local.chat,
                { backgroundColor: pressed ? c.held : c.float, borderColor: c.floatLine, boxShadow: c.floatShadow },
              ]}
            >
              <Icon name="chat" size={23} color={chatOpen ? c.brandInk : c.ink} />
            </View>
          )}
        </Press>
      </View>
    </>
  );
}

const local = StyleSheet.create({
  wrap: { position: "absolute", left: 16, right: 16, flexDirection: "row", justifyContent: "space-between", gap: 12 },
  fade: { position: "absolute", left: 0, right: 0, bottom: 0 },
  tabsWrap: { flex: 1, maxWidth: 232 },
  bar: { height: HEIGHT, borderRadius: HEIGHT / 2, borderWidth: StyleSheet.hairlineWidth },
  tabs: { flex: 1, flexDirection: "row", padding: PAD },
  marker: { position: "absolute", left: PAD, top: PAD, bottom: PAD, borderRadius: HEIGHT / 2 },
  tab: { flex: 1, alignItems: "center", justifyContent: "center" },
  face: { alignItems: "center" },
  tabText: { fontSize: 12, lineHeight: 15 },
  badge: {
    position: "absolute",
    top: -4,
    left: "50%",
    marginLeft: 7,
    minWidth: 18,
    height: 18,
    borderRadius: 9,
    paddingHorizontal: 5,
    alignItems: "center",
    justifyContent: "center",
  },
  badgeText: { fontSize: 12, lineHeight: 16 },
  chat: { width: HEIGHT, alignItems: "center", justifyContent: "center" },
});
