import { createContext, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Keyboard, StyleSheet } from "react-native";
import { GestureDetector, usePanGesture, type PanGesture } from "react-native-gesture-handler";
import Animated, {
  interpolate,
  makeMutable,
  useAnimatedStyle,
  useSharedValue,
  withSpring,
  type SharedValue,
} from "react-native-reanimated";
import { scheduleOnRN } from "react-native-worklets";
import { useBackFollow } from "./back";
import { Resting, SETTLE } from "./motion";
import { routeKey, type Route } from "./nav";

/** How far what lies below moves aside, as a share of the width. */
const PARALLAX = 0.28;
/** Letting go further than this, or faster than this many points a second, goes back. */
const FAR = 0.38;
const FAST = 520;
const CORNER = 30;

/** Where a screen is: 0 in place, 1 out of sight. Belongs to the UI thread. */
type Place = SharedValue<number>;

/** The swipe that closes the screen; whatever scrolls sideways on it has to go first. */
export const SwipeBack = createContext<PanGesture | null>(null);

/** How wide the screen is laid out. A long page keeps its place when that changes. */
export const PaneWidth = createContext(0);

/** What is open plus what is still leaving, the leaving ones on top. `over`: the place of the one right above. */
export function usePanes(stack: Route[]): {
  panes: { route: Route; open: boolean; at: Place; over: Place | null }[];
  gone: (key: string) => void;
} {
  const [leaving, setLeaving] = useState<Route[]>([]);
  const [before, setBefore] = useState(stack);
  const [places] = useState(() => new Map<string, Place>());
  let left = leaving;
  if (before !== stack) {
    const open = new Set(stack.map(routeKey));
    const known = new Set(leaving.map(routeKey));
    left = [...leaving, ...before.filter((r) => !known.has(routeKey(r)))].filter(
      (r) => !open.has(routeKey(r)),
    );
    setBefore(stack);
    setLeaving(left);
  }
  const placeOf = (route: Route): Place => {
    const key = routeKey(route);
    const known = places.get(key);
    if (known) return known;
    const place = makeMutable(1);
    places.set(key, place);
    return place;
  };
  const shown = [
    ...stack.map((route) => ({ route, open: true })),
    ...left.map((route) => ({ route, open: false })),
  ].map((pane) => ({ ...pane, at: placeOf(pane.route) }));
  return {
    panes: shown.map((pane, i) => ({ ...pane, over: shown[i + 1]?.at ?? null })),
    gone: (key) => {
      places.delete(key);
      setLeaving((l) => l.filter((r) => routeKey(r) !== key));
    },
  };
}

/** Comes in from the right and follows the finger back out; next to the list on a wide screen it fades. */
export function Pane({
  open,
  active,
  wide,
  edge,
  width,
  at,
  over,
  dim,
  onBack,
  onGone,
  children,
}: {
  open: boolean;
  active: boolean;
  wide: boolean;
  /** Where the pane starts on a wide screen: beside the list or over it. */
  edge: SharedValue<number>;
  width: number;
  at: Place;
  over: Place | null;
  /** Laid over what is covered. */
  dim: string;
  onBack: () => void;
  onGone: () => void;
  children: ReactNode;
}): ReactNode {
  const latest = useRef({ onGone, onBack });
  useEffect(() => {
    latest.current = { onGone, onBack };
  });
  // Keep a leaving wide pane at its pre-close width and horizontal offset so closing from split or spread
  // fades out in place while the list beneath expands to full width.
  const keptWidth = useRef(width);
  if (open || !wide) keptWidth.current = width;
  const paneWidth = open || !wide ? width : keptWidth.current;
  const frozenEdge = useSharedValue<number | null>(null);
  useLayoutEffect(() => {
    if (open) {
      frozenEdge.value = null;
    } else if (frozenEdge.value === null) {
      frozenEdge.value = edge.value;
    }
  }, [open, edge, frozenEdge]);

  const leave = () => latest.current.onGone();
  const goBack = () => latest.current.onBack();
  const hideKeyboard = () => Keyboard.dismiss();
  useEffect(() => {
    at.value = withSpring(open ? 0 : 1, SETTLE, (finished) => {
      if (finished && !open) scheduleOnRN(leave);
    });
    // A fold while it stands still changes nothing here.
  }, [open, at]);

  const from = useSharedValue(0);
  const pan = usePanGesture({
    enabled: active && open && !wide,
    activeOffsetX: 16,
    failOffsetY: [-14, 14],
    failOffsetX: -10,
    // The right part belongs to what is on the screen, e.g. a selection being dragged.
    hitSlop: { left: 0, width: paneWidth * 0.7 },
    onActivate: () => {
      "worklet";
      from.value = at.value;
      scheduleOnRN(hideKeyboard);
    },
    onUpdate: (e) => {
      "worklet";
      at.value = Math.min(1, Math.max(0, from.value + e.translationX / paneWidth));
    },
    onDeactivate: (e) => {
      "worklet";
      const isLeaving = !e.canceled && (e.velocityX > FAST || (at.value > FAR && e.velocityX > -FAST));
      at.value = withSpring(isLeaving ? 1 : 0, { ...SETTLE, velocity: e.velocityX / paneWidth });
      if (isLeaving) scheduleOnRN(goBack);
    },
  });
  useBackFollow(active && open && !wide, {
    move: (progress) => {
      at.value = progress * 0.5;
    },
    cancel: () => {
      at.value = withSpring(0, SETTLE);
    },
  });

  const place = useAnimatedStyle(() => {
    if (wide) {
      const x = frozenEdge.value ?? edge.value;
      return { opacity: 1 - at.value, transform: [{ translateX: x + at.value * 28 }] };
    }
    const aside = over ? (1 - over.value) * -PARALLAX : 0;
    return {
      opacity: 1,
      transform: [{ translateX: (at.value + aside) * paneWidth }],
      // Square while it stands: the phone has its own corners.
      borderRadius: at.value > 0.002 ? CORNER : 0,
    };
  });
  return (
    <Animated.View {...reachable(active)} style={[local.pane, local.clip, { left: 0, width: paneWidth }, place]}>
      <GestureDetector gesture={pan}>
        <Animated.View style={StyleSheet.absoluteFill} collapsable={false}>
          <SwipeBack value={pan}>
            <PaneWidth value={paneWidth}>
              <Resting value={!active}>{children}</Resting>
            </PaneWidth>
          </SwipeBack>
        </Animated.View>
      </GestureDetector>
      <Dim over={wide ? null : over} color={dim} />
    </Animated.View>
  );
}

function Dim({ over, color }: { over: Place | null; color: string }) {
  const look = useAnimatedStyle(() => ({ opacity: over ? interpolate(over.value, [0, 1], [1, 0], "clamp") : 0 }));
  return <Animated.View pointerEvents="none" style={[StyleSheet.absoluteFill, { backgroundColor: color }, look]} />;
}

/** The list gives way while something slides over it. It stays full size and keeps its scroll position. */
export function Under({
  active,
  width,
  over,
  dim,
  children,
}: {
  active: boolean;
  width: number;
  over: Place | null;
  dim: string;
  children: ReactNode;
}): ReactNode {
  const place = useAnimatedStyle(() => ({
    transform: [{ translateX: over ? (1 - over.value) * -PARALLAX * width : 0 }],
  }));
  return (
    <Animated.View {...reachable(active)} style={[local.pane, local.clip, { left: 0, width }, place]}>
      {children}
      <Dim over={over} color={dim} />
    </Animated.View>
  );
}

/** Keeps touches and the screen reader off what is covered or leaving. */
const reachable = (on: boolean) => ({
  pointerEvents: on ? ("auto" as const) : ("none" as const),
  accessibilityElementsHidden: !on,
  importantForAccessibility: on ? ("auto" as const) : ("no-hide-descendants" as const),
});

const local = StyleSheet.create({
  pane: { position: "absolute", top: 0, bottom: 0 },
  clip: { overflow: "hidden" },
});
