import { useEffect, useRef, useState, type ReactNode } from "react";
import { Animated, StyleSheet } from "react-native";
import { EASE, isReduced, Resting } from "./motion";
import { routeKey, type Route } from "./nav";

const SLIDE_MS = 330;
const FADE_MS = 140;

/** What is open plus what is still leaving, the leaving ones on top. */
export function usePanes(stack: Route[]): {
  panes: { route: Route; open: boolean }[];
  gone: (key: string) => void;
} {
  const [leaving, setLeaving] = useState<Route[]>([]);
  const [before, setBefore] = useState(stack);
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
  return {
    panes: [
      ...stack.map((route) => ({ route, open: true })),
      ...left.map((route) => ({ route, open: false })),
    ],
    gone: (key) => setLeaving((l) => l.filter((r) => routeKey(r) !== key)),
  };
}

/** Slides in from the right on a narrow screen, fades next to the list on a wide one. */
export function Pane({
  open,
  active,
  wide,
  left,
  width,
  onGone,
  children,
}: {
  open: boolean;
  active: boolean;
  wide: boolean;
  left: number;
  width: number;
  onGone: () => void;
  children: ReactNode;
}): ReactNode {
  const at = useRef(new Animated.Value(0)).current;
  const latest = useRef(onGone);
  useEffect(() => {
    latest.current = onGone;
  });
  useEffect(() => {
    const moveMs = wide ? FADE_MS : SLIDE_MS;
    Animated.timing(at, {
      toValue: open ? 1 : 0,
      duration: isReduced() ? 0 : moveMs,
      easing: EASE,
      useNativeDriver: true,
    }).start(({ finished }) => {
      if (finished && !open) latest.current();
    });
    // A fold while it stands still changes nothing here.
  }, [open, at]);
  const slide = at.interpolate({ inputRange: [0, 1], outputRange: [width + 30, 0] });
  return (
    <Animated.View
      {...reachable(active)}
      style={[
        local.pane,
        { left, width },
        !wide && local.slidingPane,
        wide ? { opacity: at } : { transform: [{ translateX: slide }] },
      ]}
    >
      <Resting value={!active}>{children}</Resting>
    </Animated.View>
  );
}

/** The list gives way a little while something slides over it. It stays full size and keeps its scroll position. */
export function Under({
  covered,
  active,
  width,
  children,
}: {
  covered: boolean;
  active: boolean;
  width: number;
  children: ReactNode;
}): ReactNode {
  const at = useRef(new Animated.Value(covered ? 1 : 0)).current;
  useEffect(() => {
    Animated.timing(at, {
      toValue: covered ? 1 : 0,
      duration: isReduced() ? 0 : SLIDE_MS,
      easing: EASE,
      useNativeDriver: true,
    }).start();
  }, [covered, at]);
  const opacity = at.interpolate({ inputRange: [0, 1], outputRange: [1, 0.5] });
  const shift = at.interpolate({ inputRange: [0, 1], outputRange: [0, -width * 0.2] });
  return (
    <Animated.View
      {...reachable(active)}
      style={[local.pane, { left: 0, width, opacity, transform: [{ translateX: shift }] }]}
    >
      {children}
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
  slidingPane: { boxShadow: "-8px 0px 28px rgba(15, 15, 20, 0.12)" },
});
