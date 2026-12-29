import { useMemo, type ReactNode } from "react";
import { Animated, Pressable, StyleSheet, View } from "react-native";
import Svg, { Circle, ClipPath, Defs, G, LinearGradient, Path, RadialGradient, Rect, Stop } from "react-native-svg";
import native from "../modules/zeno-link/src/ZenoLink";
import { eyeGrowth } from "./logo/logoEyes.ts";
import { BODY, furOf, lineFur } from "./logo/logoFur.ts";
import { outlineOf } from "./logo/logoLine.ts";
import { logoShades } from "./logo/logoShades.ts";
import type { LogoStyle } from "./logo/logoStyle.ts";
import { useTheme } from "./theme";
import { useMarkMotion, type EyeValues } from "./useMarkMotion";

/** The owner's Zeno as the console draws it (`web/src/logo/logoDrawing.ts`), in layers that move without JS. */

const TILE =
  "M50 0 C76 0,86 0,93 7 C100 14,100 24,100 50 C100 76,100 86,93 93 C86 100,76 100,50 100 C24 100,14 100,7 93 C0 86,0 76,0 50 C0 24,0 14,7 7 C14 0,24 0,50 0 Z";
/** The square an eye is drawn in, in the units of the body. */
const EYE_BOX = 24;
/** From this size on single hairs show; below they would only blur. */
const FINE = 80;
/** From this size on it floats and answers a tap; smaller ones sit in bars and stay calm. */
const LARGE = 56;
/** The line is written in this many pieces. */
const PIECES = 14;

const stops = (list: readonly (readonly [at: number, color: string, opacity?: number])[]) =>
  list.map(([at, color, opacity]) => <Stop key={at} offset={at} stopColor={color} stopOpacity={opacity ?? 1} />);

/** The still drawings, back to front; only the views around them move. */
function drawLayers(size: number, style: LogoStyle) {
  const { tile, pale, ...c } = logoShades(style);
  const { line, bot } = style;
  const fine = size >= FINE;
  const detail = fine ? "fine" : "coarse";
  const fur = style.furry ? furOf(detail) : null;
  const radius = fur?.radius ?? BODY;
  const reach = radius + (fur ? 6 : 2.5) + 2;
  const k = bot.r / BODY;
  const x = line.points.map((p) => p[0]);
  const y = line.points.map((p) => p[1]);

  const inked = (children: ReactNode) => (
    <Svg width={size} height={size} viewBox="0 0 100 100">
      <Defs>
        <LinearGradient id="ink" x1="20" y1="14" x2="80" y2="88" gradientUnits="userSpaceOnUse">
          {stops([[0, c.ink[0]], [1, c.ink[1]]])}
        </LinearGradient>
      </Defs>
      {children}
    </Svg>
  );
  /** The line from one point to another. */
  const part = (from: number, to: number): ReactNode => {
    const [px, py, w] = [x.slice(from, to), y.slice(from, to), line.widths.slice(from, to)];
    return (
      <>
        <Path d={outlineOf(px, py, w)} fill="url(#ink)" />
        {fine && fur && <Path d={lineFur(px, py, w)} fill="url(#ink)" />}
      </>
    );
  };
  const outline = outlineOf(x, y, line.widths);
  const last = line.points.length - 1;

  const eyeSize = (EYE_BOX * k * eyeGrowth(bot.r, detail) * size) / 100;
  const eye = (children: ReactNode) => (
    <Svg width={eyeSize} height={eyeSize} viewBox="-12 -12 24 24">
      {children}
    </Svg>
  );
  return {
    eyeSize,
    back: (
      <Svg width={size} height={size} viewBox="0 0 100 100">
        <Defs>
          <ClipPath id="tile">
            <Path d={TILE} />
          </ClipPath>
          <LinearGradient id="bg" x1="20" y1="0" x2="80" y2="100" gradientUnits="userSpaceOnUse">
            {stops([[0, tile.start], [0.52, tile.mid], [1, tile.end]])}
          </LinearGradient>
          <RadialGradient id="glow" cx="34" cy="66" r="46" fx="34" fy="66" gradientUnits="userSpaceOnUse">
            {stops([[0, tile.glow, 0.42], [1, tile.glow, 0]])}
          </RadialGradient>
        </Defs>
        <G clipPath="url(#tile)">
          <Rect width="100" height="100" fill="url(#bg)" />
          <Circle cx="34" cy="66" r="46" fill="url(#glow)" />
          <Path d={TILE} fill="none" stroke="#ffffff" strokeOpacity="0.22" strokeWidth="1.6" />
        </G>
      </Svg>
    ),
    line: inked(
      <>
        {fine && (
          <G y={2}>
            {[7, 4.5, 2].map((wide) => (
              <Path
                key={wide}
                d={outline}
                fill="none"
                stroke={tile.shadow}
                strokeOpacity={pale ? 0.05 : 0.09}
                strokeWidth={wide}
                strokeLinejoin="round"
              />
            ))}
          </G>
        )}
        {part(0, last + 1)}
      </>,
    ),
    /** What stands there before the line is written over it. */
    faint: () => inked(<Path d={outlineOf(x, y, line.widths.map((w) => w * 0.22))} fill="url(#ink)" />),
    pieces: () =>
      Array.from({ length: PIECES }, (_, i) =>
        inked(part(Math.floor((i / PIECES) * last), Math.floor(((i + 1) / PIECES) * last) + 1)),
      ),
    // Around the body's own middle, so the fur fits a body of any size and place.
    body: (
      <Svg width={size} height={size} viewBox={`${-bot.x / k} ${-bot.y / k} ${100 / k} ${100 / k}`}>
        <Defs>
          <RadialGradient id="shadow" cx="0" cy="3.5" r={reach} fx="0" fy="3.5" gradientUnits="userSpaceOnUse">
            {stops([[0.68, tile.shadow, pale ? 0.24 : 0.36], [1, tile.shadow, 0]])}
          </RadialGradient>
          <RadialGradient id="skin" cx="0" cy="0" r={radius + 5} fx="-11" fy="-13" gradientUnits="userSpaceOnUse">
            {stops([[0, c.skin[0]], [0.5, c.skin[1]], [0.8, c.skin[2]], [1, c.skin[3]]])}
          </RadialGradient>
        </Defs>
        <Circle cy="3.5" r={reach} fill="url(#shadow)" />
        {!!fur?.under && <Path d={fur.under} fill={c.under} />}
        {fur && <Path d={fur.edge} fill="url(#skin)" />}
        <Circle r={radius} fill="url(#skin)" />
        {!!fur?.shade && <Path d={fur.shade} fill={c.shade} fillOpacity="0.5" />}
        {!!fur?.light && <Path d={fur.light} fill={c.light} fillOpacity="0.75" />}
      </Svg>
    ),
    open: eye(<Rect x="-4.4" y="-9.5" width="8.8" height="19" rx="4.4" fill={c.eye} />),
    smile: eye(
      <Path d="M -5.4 1.8 Q 0 -5.6 5.4 1.8" stroke={c.eye} strokeWidth="3.6" strokeLinecap="round" fill="none" />,
    ),
  };
}

const times = (value: Animated.Value, by: number) =>
  value.interpolate({ inputRange: [0, 1], outputRange: [0, by] });
const degrees = (value: Animated.Value, by = 1) =>
  value.interpolate({ inputRange: [-360, 360], outputRange: [`${-360 * by}deg`, `${360 * by}deg`] });

/** One round of writing: the old line fades, the new one appears piece by piece and stands for a moment. */
const written = (write: Animated.Value, piece: number) => {
  const at = 0.07 + (piece / PIECES) * 0.68;
  return write.interpolate({ inputRange: [0, 0.06, at, at + 0.05, 1], outputRange: [1, 0, 0, 1, 1] });
};
const standing = (write: Animated.Value) =>
  write.interpolate({ inputRange: [0, 0.06, 0.9, 1], outputRange: [1, 0, 0, 1] });

interface WritingProps {
  write: Animated.Value;
  faint: () => ReactNode;
  pieces: () => ReactNode[];
}
/** Only there while Zeno works. */
function Writing({ write, faint, pieces }: WritingProps): ReactNode {
  const drawn = useMemo(() => ({ faint: faint(), pieces: pieces() }), [faint, pieces]);
  return (
    <>
      <View style={StyleSheet.absoluteFill}>{drawn.faint}</View>
      {drawn.pieces.map((piece, i) => (
        <Animated.View key={i} style={[StyleSheet.absoluteFill, { opacity: written(write, i) }]}>
          {piece}
        </Animated.View>
      ))}
    </>
  );
}

interface EyeProps {
  at: EyeValues;
  smile: Animated.Value;
  /** The middle of the body and one of its units, in pixels. */
  middle: { x: number; y: number };
  unit: number;
  side: number;
  open: ReactNode;
  smiling: ReactNode;
}

function Eye({ at, smile, middle, unit, side, open, smiling }: EyeProps): ReactNode {
  return (
    <Animated.View
      style={{
        position: "absolute",
        left: middle.x - side / 2,
        top: middle.y - side / 2,
        width: side,
        height: side,
        transform: [
          { translateX: times(at.x, unit) },
          { translateY: times(at.y, unit) },
          { rotate: degrees(at.tilt) },
          { scaleX: at.wide },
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
 * Looks around and blinks by itself. `busy`: writes its line again and again. `off`: no connection, drained of colour.
 * `happy`: smiles once when it comes into view.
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
  const { logo } = c;
  const large = size >= LARGE;
  const { values: v, writing, poke } = useMarkMotion({ busy, off, happy, floats: large, logo });
  const unit = size / 100;
  const middle = { x: logo.bot.x * unit, y: logo.bot.y * unit };
  const layers = useMemo(() => drawLayers(size, logo), [size, logo]);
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
      <View style={[StyleSheet.absoluteFill, local.clip, { borderRadius: size * 0.24 }]}>
        {layers.back}
        <Animated.View style={[StyleSheet.absoluteFill, { transform: [{ rotate: degrees(v.turn, 360) }] }]}>
          {writing && <Writing write={v.write} faint={layers.faint} pieces={layers.pieces} />}
          <Animated.View style={[StyleSheet.absoluteFill, { opacity: standing(v.write) }]}>{layers.line}</Animated.View>
        </Animated.View>
        <Animated.View
          style={[
            StyleSheet.absoluteFill,
            {
              transformOrigin: [middle.x, middle.y, 0],
              transform: [
                { translateY: times(v.float, unit) },
                { translateY: times(v.hop, unit) },
                { scaleX: v.wide },
                { scaleY: v.tall },
              ],
            },
          ]}
        >
          {layers.body}
          {v.eyes.map((at, i) => (
            <Eye
              key={i}
              at={at}
              smile={v.smile}
              middle={middle}
              unit={(unit * logo.bot.r) / BODY}
              side={layers.eyeSize}
              open={layers.open}
              smiling={layers.smile}
            />
          ))}
        </Animated.View>
      </View>
    </Pressable>
  );
}

const local = StyleSheet.create({
  clip: { overflow: "hidden" },
  off: { opacity: 0.5, filter: [{ grayscale: 1 }] },
});
