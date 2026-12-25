import { createContext, useEffect, useState } from "react";
import { AccessibilityInfo, Easing, LayoutAnimation } from "react-native";

export const EASE = Easing.bezier(0.2, 0.9, 0.25, 1);

/** True for what is covered or not shown: nothing there needs to move by itself. */
export const Resting = createContext(false);

let reduced = false;
const listeners = new Set<() => void>();
const set = (value: boolean) => {
  reduced = value;
  listeners.forEach((l) => l());
};
void AccessibilityInfo.isReduceMotionEnabled().then(set, () => {});
AccessibilityInfo.addEventListener("reduceMotionChanged", set);
/** The phone's "remove animations" setting. */
export const isReduced = (): boolean => reduced;
export function useReducedMotion(): boolean {
  const [value, setValue] = useState(reduced);
  useEffect(() => {
    const l = () => setValue(reduced);
    listeners.add(l);
    l();
    return () => {
      listeners.delete(l);
    };
  }, []);
  return value;
}

/** The next layout change (something unfolds, a row leaves the list) moves instead of jumping. */
export function animateLayout(ms = 280): void {
  if (reduced) return;
  LayoutAnimation.configureNext({
    duration: ms,
    create: { type: LayoutAnimation.Types.easeOut, property: LayoutAnimation.Properties.opacity },
    update: { type: LayoutAnimation.Types.easeInEaseOut },
    delete: {
      type: LayoutAnimation.Types.easeOut,
      property: LayoutAnimation.Properties.opacity,
      duration: Math.round(ms * 0.6),
    },
  });
}
