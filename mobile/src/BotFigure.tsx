import { memo, useContext, useEffect, type ReactNode } from "react";
import { useColorScheme } from "react-native";
import Animated, {
  cancelAnimation,
  useAnimatedProps,
  useSharedValue,
  withRepeat,
  withTiming,
} from "react-native-reanimated";
import Svg, { Circle, G, Path, Rect } from "react-native-svg";
import { lengthOf } from "./logic/crewLooks.ts";
import { BOT_BOX, BOT_FIGURES, BOT_SIGNS, botEyes } from "./logo/botDrawing.ts";
import { inksOf, type BotLook } from "./logo/botLook.ts";
import { Resting, useReducedMotion } from "./motion";
import { useTheme } from "./theme";

const WIDTH = 5.4;
const AnimatedPath = Animated.createAnimatedComponent(Path);

/** Writes for three quarters of the time, then stands. In steps: work can go on for hours, and 20 pictures a second are enough. */
const write = (t: number): number => {
  "worklet";
  return Math.min(1, Math.ceil(t * 48) / 36);
};
/** The line that is written again and again. */
function Written({ line }: { line: string }) {
  const length = lengthOf(line);
  const left = useSharedValue(1);
  useEffect(() => {
    left.value = withRepeat(withTiming(0, { duration: 2400, easing: write }), -1);
    return () => cancelAnimation(left);
  }, [left]);
  const dash = useAnimatedProps(() => ({ strokeDashoffset: left.value * length }));
  return <AnimatedPath d={line} strokeDasharray={[length, length * 1.2]} animatedProps={dash} />;
}

const Eyes = ({ places, color }: { places: string[]; color: string }) =>
  places.map((place) => (
    <G key={place} transform={place}>
      <Rect x="-4.4" y="-9.5" width="8.8" height="19" rx="4.4" fill={color} stroke="none" />
    </G>
  ));

/** A bot of a crew as the console draws it (`BotFigure.tsx`): one line that is its body. At rest nothing moves. */
export const BotFigure = memo(function BotFigure({
  look,
  size,
  busy = false,
  sign = null,
}: {
  look: BotLook;
  size: number;
  busy?: boolean;
  /** Stands in its place. */
  sign?: "waiting" | "failed" | null;
}): ReactNode {
  const c = useTheme();
  const { day, night } = inksOf(look.color);
  const ink = useColorScheme() === "dark" ? night : day;
  const still = useReducedMotion();
  const resting = useContext(Resting);
  const { line, body, eyes } = BOT_FIGURES[look.shape];
  const lead = Boolean(look.lead);
  const mark = sign && BOT_SIGNS[sign];
  return (
    <Svg
      width={size}
      height={size}
      viewBox={BOT_BOX}
      fill="none"
      stroke={ink}
      strokeWidth={WIDTH}
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      {mark ? (
        <>
          <Path d={mark.line} strokeWidth={WIDTH * 1.25} />
          <Circle cx={mark.x} cy={mark.y} r={mark.r} fill={lead ? ink : "none"} />
          <Eyes places={botEyes(mark.x, mark.y + 1, 0.52)} color={lead ? c.card : ink} />
        </>
      ) : (
        <>
          {lead && <Path d={body} fill={ink} stroke="none" opacity={busy ? 0.18 : 1} />}
          {busy && <Path d={line} opacity={0.25} />}
          {busy && !still && !resting ? <Written line={line} /> : <Path d={line} />}
          <Eyes places={botEyes(0, eyes)} color={lead && !busy ? c.card : ink} />
        </>
      )}
    </Svg>
  );
});
