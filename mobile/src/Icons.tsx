import { useEffect, useRef, type ReactNode } from "react";
import { Animated, Easing } from "react-native";
import Svg, { Circle, Path, Rect } from "react-native-svg";
import { useReducedMotion } from "./motion";
import { useTheme } from "./theme";

const SHAPES = {
  back: ["m15 5-7 7 7 7"],
  next: ["m9 6 6 6-6 6"],
  down: ["m6 9 6 6 6-6"],
  copy: ["M4 15V6.5A2.5 2.5 0 0 1 6.5 4H15"],
  folder: ["M3.5 7a2 2 0 0 1 2-2h4l2 2.5h7a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z"],
  warn: ["M12 4 2.8 19.5h18.4z", "M12 10v4.5", "M12 17v.01"],
  plan: ["M9 6h11", "M9 12h11", "M9 18h11", "m3.5 6 1 1 2-2", "m3.5 12 1 1 2-2", "m3.5 18 1 1 2-2"],
  clip: ["m20 11-8.5 8.5a5 5 0 0 1-7-7L13 4a3.3 3.3 0 0 1 4.7 4.7l-8.5 8.5a1.7 1.7 0 0 1-2.4-2.4L14.5 7.1"],
  send: ["M12 19V5.5", "m6 11 6-6 6 6"],
  plus: ["M12 5v14", "M5 12h14"],
  calendar: ["M5.5 5.5h13a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2v-10a2 2 0 0 1 2-2z", "M3.5 10h17", "M8 3.5v4", "M16 3.5v4"],
  clock: ["M12 4a8 8 0 1 0 0 16 8 8 0 0 0 0-16z", "M12 8v4.2l2.8 1.8"],
  undo: ["M9 7H15a4.5 4.5 0 0 1 0 9H7", "M9 3.5 5.5 7 9 10.5"],
  close: ["m6.5 6.5 11 11", "m17.5 6.5-11 11"],
  topics: ["M4 6.5h16", "M4 12h16", "M4 17.5h10"],
  added: ["M6 5v6a3 3 0 0 0 3 3h10", "m15 10 4 4-4 4"],
  check: ["m5 12.5 4.5 4.5L19 7.5"],
  photo: ["M5.5 4.5h13a2 2 0 0 1 2 2v11a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2v-11a2 2 0 0 1 2-2z", "m4 17 4.5-4.5 3.5 3.5 3-3 5 4.5", "M15.5 9v.01"],
  camera: ["M4 8a2 2 0 0 1 2-2h2l1.5-2h5L16 6h2a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2z", "M12 9a3.5 3.5 0 1 0 0 7 3.5 3.5 0 0 0 0-7z"],
  open: ["M13 5h6v6", "m19 5-8 8", "M17 14v3.5a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 5 17.5v-9A1.5 1.5 0 0 1 6.5 7H10"],
  out: ["M8 16 17 7", "M9.5 7H17v7.5"],
} as const;
export function Icon({
  name,
  size = 22,
  color,
}: {
  name: keyof typeof SHAPES;
  size?: number;
  color: string;
}): ReactNode {
  return (
    <Svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke={color}
      strokeWidth={1.8}
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      {name === "copy" && <Rect x="8" y="8" width="12" height="12" rx="3" />}
      {SHAPES[name].map((d) => (
        <Path key={d} d={d} />
      ))}
    </Svg>
  );
}

/** "An agent is working on this", as in the console. */
export function Spinner({ size = 18 }: { size?: number }): ReactNode {
  const c = useTheme();
  const still = useReducedMotion();
  const turn = useRef(new Animated.Value(0)).current;
  useEffect(() => {
    if (still) return;
    const loop = Animated.loop(
      Animated.timing(turn, { toValue: 1, duration: 1000, easing: Easing.linear, useNativeDriver: true }),
    );
    loop.start();
    return () => loop.stop();
  }, [still, turn]);
  const rotate = turn.interpolate({ inputRange: [0, 1], outputRange: ["0deg", "360deg"] });
  return (
    <Animated.View style={{ width: size, height: size, transform: [{ rotate }] }}>
      <Svg width={size} height={size} viewBox="0 0 16 16" fill="none">
        <Circle cx="8" cy="8" r="5.75" stroke={c.brand} strokeWidth="1.75" opacity={0.2} />
        <Path d="M8 2.25A5.75 5.75 0 0 1 13.75 8" stroke={c.brand} strokeWidth="1.75" strokeLinecap="round" />
      </Svg>
    </Animated.View>
  );
}

const ROUND = 2 * Math.PI * 17;
/** Time left before a request expires; full at five minutes, what the computer allows. */
export function TimeRing({ seconds, size = 30 }: { seconds: number; size?: number }): ReactNode {
  const c = useTheme();
  const part = Math.min(1, seconds / 300);
  return (
    <Svg width={size} height={size} viewBox="0 0 40 40" fill="none">
      <Circle cx="20" cy="20" r="17" stroke={c.line} strokeWidth="3.2" />
      <Circle
        cx="20"
        cy="20"
        r="17"
        stroke={seconds < 30 ? c.amberDot : c.brand}
        strokeWidth="3.2"
        strokeLinecap="round"
        strokeDasharray={`${ROUND * part} ${ROUND}`}
        transform="rotate(-90 20 20)"
      />
    </Svg>
  );
}
