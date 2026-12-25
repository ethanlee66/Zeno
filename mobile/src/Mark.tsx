import { useMemo, type ReactNode } from "react";
import { Animated, Pressable, StyleSheet } from "react-native";
import Svg, {
  Circle,
  ClipPath,
  Defs,
  G,
  LinearGradient,
  Mask,
  Path,
  RadialGradient,
  Rect,
  Stop,
} from "react-native-svg";
import native from "../modules/zeno-link/src/ZenoLink";
import { ORB } from "./logic/gaze";
import { useTheme, type Theme } from "./theme";
import { useMarkMotion, type EyeValues } from "./useMarkMotion";

/** Zeno's mark as the console draws it (`web/src/components/ZenoLogo.tsx`), in layers that move without JS. */

const SQUIRCLE =
  "M50 0 C76 0,86 0,93 7 C100 14,100 24,100 50 C100 76,100 86,93 93 C86 100,76 100,50 100 C24 100,14 100,7 93 C0 86,0 76,0 50 C0 24,0 14,7 7 C14 0,24 0,50 0 Z";
const EDGE =
  "M50 0.75 C75.7 0.75,85.6 0.75,92.47 7.53 C99.25 14.4,99.25 24.3,99.25 50 C99.25 75.7,99.25 85.6,92.47 92.47 C85.6 99.25,75.7 99.25,50 99.25 C24.3 99.25,14.4 99.25,7.53 92.47 C0.75 85.6,0.75 75.7,0.75 50 C0.75 24.3,0.75 14.4,7.53 7.53 C14.4 0.75,24.3 0.75,50 0.75 Z";
const EYE = "#161519";
/** The square an eye is drawn in, as a share of the mark. */
const EYE_BOX = 0.24;
/** From this size on it floats and answers a tap; smaller ones sit in bars and stay calm. */
const LARGE = 56;

/** The still drawings, back to front; only the views around them move. */
function drawLayers(size: number, l: Theme["logo"]) {
  const eye = size * EYE_BOX;
  return {
    back: (
      <Svg width={size} height={size} viewBox="0 0 100 100">
        <Defs>
          <ClipPath id="shape">
            <Path d={SQUIRCLE} />
          </ClipPath>
          <LinearGradient id="bg" x1="20" y1="0" x2="80" y2="100" gradientUnits="userSpaceOnUse">
            <Stop offset="0" stopColor={l.bg0} />
            <Stop offset="0.52" stopColor={l.bg1} />
            <Stop offset="1" stopColor={l.bg2} />
          </LinearGradient>
          <RadialGradient id="glow" cx="34" cy="66" r="46" fx="34" fy="66" gradientUnits="userSpaceOnUse">
            <Stop offset="0" stopColor={l.glow0} stopOpacity="0.4" />
            <Stop offset="0.52" stopColor={l.glow1} stopOpacity="0.15" />
            <Stop offset="1" stopColor={l.bg2} stopOpacity="0" />
          </RadialGradient>
        </Defs>
        <G clipPath="url(#shape)">
          <Rect width="100" height="100" fill="url(#bg)" />
          <Circle cx="34" cy="66" r="46" fill="url(#glow)" />
        </G>
        <Path d={EDGE} fill="none" stroke="#ffffff" strokeOpacity="0.24" strokeWidth="1.2" />
      </Svg>
    ),
    moon: (
      <Svg width={size} height={size} viewBox="0 0 100 100">
        <Defs>
          <LinearGradient id="moon" x1="16" y1="24" x2="76" y2="86" gradientUnits="userSpaceOnUse">
            <Stop offset="0" stopColor={l.moon0} />
            <Stop offset="0.48" stopColor={l.moon1} />
            <Stop offset="0.82" stopColor={l.moon2} />
            <Stop offset="1" stopColor={l.moon0} />
          </LinearGradient>
          <Mask id="cut">
            <Rect width="100" height="100" fill="#ffffff" />
            <Circle cx="53.5" cy="46.5" r="39" fill="#000000" />
          </Mask>
        </Defs>
        <Circle cx="49" cy="51" r="38" fill="url(#moon)" mask="url(#cut)" />
      </Svg>
    ),
    ball: (
      <Svg width={size} height={size} viewBox="0 0 100 100">
        <Defs>
          <RadialGradient
            id="ball"
            cx="52.5"
            cy="47.5"
            r="30"
            fx="40.7"
            fy="39.9"
            gradientUnits="userSpaceOnUse"
          >
            <Stop offset="0" stopColor="#ffffff" />
            <Stop offset="0.52" stopColor="#fffdfa" />
            <Stop offset="0.8" stopColor="#f3ece9" />
            <Stop offset="0.93" stopColor="#e8ddd8" />
            <Stop offset="1" stopColor="#f7dfd5" />
          </RadialGradient>
          <RadialGradient
            id="shade"
            cx="52.5"
            cy="51"
            r="30"
            fx="52.5"
            fy="51"
            gradientUnits="userSpaceOnUse"
          >
            <Stop offset="0.65" stopColor={l.shadow} stopOpacity="0.34" />
            <Stop offset="1" stopColor={l.shadow} stopOpacity="0" />
          </RadialGradient>
        </Defs>
        <Circle cx="52.5" cy="50.5" r="29.5" fill="url(#shade)" />
        <Circle cx={ORB.x} cy={ORB.y} r={ORB.r} fill="url(#ball)" />
      </Svg>
    ),
    open: (
      <Svg width={eye} height={eye} viewBox="-12 -12 24 24">
        <Rect x="-4.4" y="-9.5" width="8.8" height="19" rx="4.4" fill={EYE} />
      </Svg>
    ),
    smile: (
      <Svg width={eye} height={eye} viewBox="-12 -12 24 24">
        <Path
          d="M -5.4 1.8 Q 0 -5.6 5.4 1.8"
          stroke={EYE}
          strokeWidth="3.6"
          strokeLinecap="round"
          fill="none"
        />
      </Svg>
    ),
  };
}

const times = (value: Animated.Value, by: number) =>
  value.interpolate({ inputRange: [0, 1], outputRange: [0, by] });
const degrees = (value: Animated.Value, by = 1) =>
  value.interpolate({ inputRange: [-360, 360], outputRange: [`${-360 * by}deg`, `${360 * by}deg`] });

interface EyeProps {
  at: EyeValues;
  smile: Animated.Value;
  unit: number;
  open: ReactNode;
  smiling: ReactNode;
}

function Eye({ at, smile, unit, open, smiling }: EyeProps): ReactNode {
  const side = 100 * EYE_BOX * unit;
  return (
    <Animated.View
      style={{
        position: "absolute",
        left: -side / 2,
        top: -side / 2,
        width: side,
        height: side,
        transform: [
          { translateX: times(at.x, unit) },
          { translateY: times(at.y, unit) },
          { rotate: degrees(at.tilt) },
          { scaleX: at.wide },
          { scaleY: at.tall },
          { scaleY: at.lid },
        ],
      }}
    >
      <Animated.View
        style={[
          StyleSheet.absoluteFill,
          { opacity: smile.interpolate({ inputRange: [0, 0.7, 1], outputRange: [1, 0, 0] }) },
        ]}
      >
        {open}
      </Animated.View>
      <Animated.View
        style={[
          StyleSheet.absoluteFill,
          { opacity: smile.interpolate({ inputRange: [0, 0.15, 0.9, 1], outputRange: [0, 0, 1, 1] }) },
        ]}
      >
        {smiling}
      </Animated.View>
    </Animated.View>
  );
}

/**
 * Looks around and blinks by itself. `busy`: the crescent travels around the ball. `off`: no connection, drained of
 * colour. `happy`: smiles once when it comes into view.
 */
export function Mark({
  size,
  busy = false,
  off = false,
  happy = false,
}: {
  size: number;
  busy?: boolean;
  off?: boolean;
  happy?: boolean;
}): ReactNode {
  const c = useTheme();
  const l = c.logo;
  const large = size >= LARGE;
  const { values: v, poke } = useMarkMotion({ busy, off, happy, floats: large });
  const unit = size / 100;
  const layers = useMemo(() => drawLayers(size, l), [size, l]);
  const canPoke = large && !busy && !off;
  return (
    <Pressable
      accessible={false}
      importantForAccessibility="no-hide-descendants"
      disabled={!canPoke}
      onPress={() => {
        native.haptic("tick");
        poke();
      }}
      style={[
        {
          width: size,
          height: size,
          borderRadius: size * 0.3,
          boxShadow: off ? undefined : `0px ${size / 12}px ${size / 3}px ${c.brandRing}`,
        },
        off && local.off,
      ]}
    >
      {layers.back}
      <Animated.View
        style={[
          StyleSheet.absoluteFill,
          {
            transform: [
              { rotate: degrees(v.turn, 360) },
              { rotate: degrees(v.sway) },
              { rotate: degrees(v.lean) },
            ],
          },
        ]}
      >
        {layers.moon}
      </Animated.View>
      <Animated.View
        style={[
          StyleSheet.absoluteFill,
          {
            transform: [
              { translateY: times(v.float, unit) },
              { translateY: times(v.hop, unit) },
              { scaleX: v.wide },
              { scaleY: v.tall },
            ],
          },
        ]}
      >
        {layers.ball}
        {v.eyes.map((at, i) => (
          <Eye key={i} at={at} smile={v.smile} unit={unit} open={layers.open} smiling={layers.smile} />
        ))}
      </Animated.View>
    </Pressable>
  );
}

const local = StyleSheet.create({ off: { opacity: 0.5, filter: [{ grayscale: 1 }] } });
