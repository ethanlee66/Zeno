import { useMemo, useRef, useState, type ComponentProps, type ReactNode } from "react";
import { StyleSheet, View, type ViewStyle } from "react-native";
import { usePanGesture, type PanGesture } from "react-native-gesture-handler";
import Animated, {
  interpolate,
  useAnimatedReaction,
  useAnimatedStyle,
  useSharedValue,
  withSpring,
  withTiming,
  type AnimatedStyle,
  type SharedValue,
} from "react-native-reanimated";
import { scheduleOnRN } from "react-native-worklets";
import native from "../modules/zeno-link/src/ZenoLink";
import { Icon } from "./Icons";
import { POP, SETTLE } from "./motion";

/** From here on letting go does it. */
const THERE = 78;
const WHITE = "#ffffff";

export interface Swipe {
  icon: ComponentProps<typeof Icon>["name"];
  color: string;
  run: () => void;
}

function Behind({ swipe, side, x }: { swipe: Swipe; side: 1 | -1; x: SharedValue<number> }) {
  const armed = useSharedValue(0);
  useAnimatedReaction(
    () => x.value * side >= THERE,
    (now, before) => {
      if (now !== before) armed.value = withSpring(now ? 1 : 0, POP);
    },
  );
  const face = useAnimatedStyle(() => ({ opacity: x.value * side > 0 ? 1 : 0 }));
  const icon = useAnimatedStyle(() => ({
    opacity: interpolate(x.value * side, [14, 52], [0, 1], "clamp"),
    transform: [{ scale: 0.8 + armed.value * 0.35 }],
  }));
  return (
    <Animated.View
      style={[StyleSheet.absoluteFill, local.behind, side < 0 && local.end, { backgroundColor: swipe.color }, face]}
    >
      <Animated.View style={icon}>
        <Icon name={swipe.icon} size={26} color={WHITE} />
      </Animated.View>
    </Animated.View>
  );
}

type Place = AnimatedStyle<ViewStyle>;
interface Row {
  right: Swipe;
  left: Swipe;
  arm: (on: boolean) => void;
}
/** The one row of a list that is under the finger. */
export interface RowSwipe {
  x: SharedValue<number>;
  place: Place;
  take: (row: Row) => void;
  /** The row comes back, e.g. because its action failed. */
  back: () => void;
}

/** One gesture for a whole list: only the touched row carries what a push needs, so any number of them stays light. */
export function useRowSwipe(width: number): { swipe: RowSwipe; pan: PanGesture } {
  const x = useSharedValue(0);
  const current = useRef<Row | null>(null);
  /** Whether a row was touched at all; the list also has other things in it. */
  const held = useSharedValue(false);
  const place = useAnimatedStyle(() => ({ transform: [{ translateX: x.value }] }));
  const edge = () => native.haptic("edge");
  const run = (side: number) => (side > 0 ? current.current?.right : current.current?.left)?.run();
  useAnimatedReaction(
    () => Math.abs(x.value) >= THERE,
    (now, before) => {
      if (before === false && now && held.value) scheduleOnRN(edge);
    },
  );
  const pan = usePanGesture({
    activeOffsetX: [-18, 18],
    failOffsetY: [-12, 12],
    onUpdate: (e) => {
      "worklet";
      if (!held.value) return;
      const raw = e.translationX;
      // Harder to pull once it is decided.
      const beyond = Math.max(0, Math.abs(raw) - THERE);
      x.value = Math.sign(raw) * (Math.min(Math.abs(raw), THERE) + beyond * 0.55);
    },
    onDeactivate: (e) => {
      "worklet";
      if (!held.value) return;
      const side = Math.sign(x.value);
      const done = !e.canceled && Math.abs(x.value) >= THERE;
      if (done) scheduleOnRN(run, side);
      if (done && side > 0) x.value = withTiming(width, { duration: 200 });
      else x.value = withSpring(0, { ...SETTLE, velocity: e.velocityX });
    },
    onFinalize: () => {
      "worklet";
      held.value = false;
    },
  });
  const swipe = useMemo<RowSwipe>(
    () => ({
      x,
      place,
      take: (row) => {
        held.value = true;
        if (current.current?.arm === row.arm) {
          current.current = row;
          return;
        }
        current.current?.arm(false);
        x.value = 0;
        current.current = row;
        row.arm(true);
      },
      back: () => {
        x.value = withSpring(0, SETTLE);
      },
    }),
    [x, place, held],
  );
  return { swipe, pan };
}

/** A row that can be pushed aside: to the right it leaves, to the left it comes back. The same actions must also be
 *  reachable by a tap. */
export function SwipeRow({
  swipe,
  right,
  left,
  children,
}: {
  swipe: RowSwipe;
  right: Swipe;
  left: Swipe;
  children: ReactNode;
}): ReactNode {
  const [armed, arm] = useState(false);
  return (
    <View onTouchStart={() => swipe.take({ right, left, arm })} style={armed && local.clip}>
      {armed && <Behind swipe={right} side={1} x={swipe.x} />}
      {armed && <Behind swipe={left} side={-1} x={swipe.x} />}
      <Animated.View style={armed ? swipe.place : undefined}>{children}</Animated.View>
    </View>
  );
}

const local = StyleSheet.create({
  clip: { overflow: "hidden" },
  behind: { flexDirection: "row", alignItems: "center", paddingHorizontal: 24 },
  end: { justifyContent: "flex-end" },
});
