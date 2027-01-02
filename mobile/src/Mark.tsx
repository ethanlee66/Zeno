import { useMemo, type ReactNode } from "react";
import { Animated, Pressable, StyleSheet, View } from "react-native";
import Svg, { Circle, ClipPath, Defs, Ellipse, G, LinearGradient, Path, RadialGradient, Rect, Stop } from "react-native-svg";
import native from "../modules/zeno-link/src/ZenoLink";
import { eyeGrowth } from "./logo/logoEyes.ts";
import { BODY, furOf, lineFur } from "./logo/logoFur.ts";
import { outlineOf } from "./logo/logoLine.ts";
import {
  MECHA_FACE, MECHA_FACE_GLOSS, MECHA_FACE_JAW,
  METAL_CRESCENT, METAL_HORIZON, METAL_RIM_BOUNCE,
  SLIME_BODY, SLIME_CAUSTIC, SLIME_GLOSS_MAIN,
} from "./logo/logoMaterials.ts";
import { logoShades } from "./logo/logoShades.ts";
import type { LogoStyle } from "./logo/logoStyle.ts";
import { mix } from "./logo/themeColors.ts";
import { useTheme } from "./theme";
import { useMarkMotion, type EyeValues, type HeadValues } from "./useMarkMotion";

/** The owner's Zeno in layers that move without JS. The line, the eyes and the colours are the console's; its soft 3D body is not here yet. */

const TILE =
  "M50 0 C76 0,86 0,93 7 C100 14,100 24,100 50 C100 76,100 86,93 93 C86 100,76 100,50 100 C24 100,14 100,7 93 C0 86,0 76,0 50 C0 24,0 14,7 7 C14 0,24 0,50 0 Z";
const WHITE = "#ffffff", BLACK = "#000000";
const EYE_BOX = 24;
const FINE = 80;
const LARGE = 56;
const PIECES = 14;

const stops = (list: readonly (readonly [at: number, color: string, opacity?: number])[]) =>
  list.map(([at, color, opacity]) => <Stop key={at} offset={at} stopColor={color} stopOpacity={opacity ?? 1} />);

/** The still drawings, back to front; only the views around them move. */
function drawLayers(size: number, style: LogoStyle) {
  const { tile, pale, dark, ...c } = logoShades(style);
  const { line, bot, material } = style;
  const fine = size >= FINE;
  const detail = fine ? "fine" : "coarse";
  const fur = material === "fur" ? furOf(detail) : null;
  const radius = fur?.radius ?? BODY;
  const reach = radius + (fur ? 6 : 2.5) + 2;
  const k = bot.r / BODY;
  const x = line.points.map((p) => p[0]);
  const y = line.points.map((p) => p[1]);

  const inkGradient = () => {
    if (material === "metal") {
      return (
        <LinearGradient id="ink" x1="12" y1="8" x2="88" y2="92" gradientUnits="userSpaceOnUse">
          {stops([[0, c.metal.inkHi], [0.28, c.metal.inkMid], [0.56, c.metal.inkBand], [0.82, c.metal.inkBounce], [1, c.metal.inkMid]])}
        </LinearGradient>
      );
    }
    if (material === "slime") {
      return (
        <LinearGradient id="ink" x1="16" y1="10" x2="84" y2="90" gradientUnits="userSpaceOnUse">
          {stops([[0, mix(style.ink, WHITE, 0.35), 0.78], [0.55, style.ink, 0.84], [1, c.slime.inkRim, 0.94]])}
        </LinearGradient>
      );
    }
    if (material === "mecha") {
      return (
        <LinearGradient id="ink" x1="14" y1="10" x2="86" y2="90" gradientUnits="userSpaceOnUse">
          {stops([[0, mix(style.ink, WHITE, 0.45)], [0.5, style.ink], [1, mix(style.ink, c.mecha.arc, 0.35)]])}
        </LinearGradient>
      );
    }
    return (
      <LinearGradient id="ink" x1="20" y1="14" x2="80" y2="88" gradientUnits="userSpaceOnUse">
        {stops([[0, c.ink[0]], [1, c.ink[1]]])}
      </LinearGradient>
    );
  };

  const inked = (children: ReactNode) => (
    <Svg width={size} height={size} viewBox="0 0 100 100">
      <Defs>{inkGradient()}</Defs>
      {children}
    </Svg>
  );

  const part = (from: number, to: number): ReactNode => {
    const [px, py, w] = [x.slice(from, to), y.slice(from, to), line.widths.slice(from, to)];
    return (
      <>
        <Path d={outlineOf(px, py, w)} fill="url(#ink)" />
        {fine && fur && <Path d={lineFur(px, py, w)} fill="url(#ink)" />}
        {fine && material === "mecha" && (
          <Path d={outlineOf(px, py, w.map((v) => v * 0.28), 2)} fill={WHITE} fillOpacity="0.82" />
        )}
        {fine && (material === "metal" || material === "slime") && (
          <Path
            d={outlineOf(px, py, w.map((v) => v * (material === "metal" ? 0.34 : 0.38)), 2)}
            x={material === "metal" ? -0.75 : -0.9}
            y={material === "metal" ? -0.85 : -1.05}
            fill={WHITE}
            fillOpacity={material === "metal" ? 0.46 : 0.52}
          />
        )}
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
  const bodyViewBox = `${-bot.x / k} ${-bot.y / k} ${100 / k} ${100 / k}`;
  const radPx = (bot.r * size) / 100;
  const sphereSize = radPx * 2;

  const drawBody = (): ReactNode => {
    if (material === "metal") {
      const m = c.metal;
      return (
        <Svg width={size} height={size} viewBox={bodyViewBox}>
          <Defs>
            <ClipPath id="mclip"><Circle r={radius} /></ClipPath>
            <RadialGradient id="shadow" cx="0" cy="3.5" r={reach} fx="0" fy="3.5" gradientUnits="userSpaceOnUse">
              {stops([[0.68, tile.shadow, pale ? 0.28 : 0.42], [1, tile.shadow, 0]])}
            </RadialGradient>
            <LinearGradient id="skin" x1="-14" y1="-28" x2="16" y2="28" gradientUnits="userSpaceOnUse">
              {stops([[0, m.hi], [0.26, m.upper], [0.52, m.midBand], [0.69, m.band], [0.84, m.bounce], [1, m.edge]])}
            </LinearGradient>
            <LinearGradient id="mhoriz" x1="0" y1="0" x2="0" y2="18" gradientUnits="userSpaceOnUse">
              {stops([[0, m.band, 0], [0.28, m.band, 0.62], [0.68, m.band, 0.48], [1, m.bounce, 0]])}
            </LinearGradient>
            <RadialGradient id="msphere" cx="0" cy="0" r={radius + 3} fx="-10" fy="-13" gradientUnits="userSpaceOnUse">
              {stops([[0, WHITE, dark ? 0.42 : 0.62], [0.32, WHITE, 0.12], [0.68, BLACK, 0], [0.9, BLACK, 0.2], [1, BLACK, 0.36]])}
            </RadialGradient>
            <LinearGradient id="bevel" x1="-24" y1="-24" x2="24" y2="24" gradientUnits="userSpaceOnUse">
              {stops([[0, m.bevelHi, 0.94], [0.46, m.bevelHi, 0.18], [0.74, m.bevelLo, 0.52], [1, m.bounce, 0.78]])}
            </LinearGradient>
            <LinearGradient id="mcresc" x1="-19" y1="-23" x2="4" y2="-4" gradientUnits="userSpaceOnUse">
              {stops([[0, WHITE, dark ? 0.74 : 0.92], [0.62, WHITE, 0.24], [1, WHITE, 0]])}
            </LinearGradient>
            <RadialGradient id="mbounce" cx="5" cy="22" r="22" gradientUnits="userSpaceOnUse">
              {stops([[0, m.bounce, dark ? 0.72 : 0.66], [0.65, m.bounce, 0.22], [1, m.bounce, 0]])}
            </RadialGradient>
          </Defs>
          <Circle cy="3.5" r={reach} fill="url(#shadow)" />
          <G clipPath="url(#mclip)">
            <Circle r={radius} fill="url(#skin)" />
            <Path d={METAL_HORIZON} fill="url(#mhoriz)" />
            <Circle r={radius} fill="url(#msphere)" />
            <Path d={METAL_CRESCENT} fill="url(#mcresc)" />
            <Ellipse cx="-11.2" cy="-15.2" rx="3.8" ry="2.2" rotation={-30} origin="-11.2, -15.2" fill={WHITE} fillOpacity={dark ? 0.78 : 0.92} />
            <Path d={METAL_RIM_BOUNCE} fill="url(#mbounce)" />
          </G>
          <Circle r={radius - 0.55} fill="none" stroke="url(#bevel)" strokeWidth={fine ? 1.35 : 1.7} />
        </Svg>
      );
    }
    if (material === "slime") {
      const s = c.slime, baseOp = dark ? 0.72 : 0.56, midOp = dark ? 0.84 : 0.72;
      return (
        <Svg width={size} height={size} viewBox={bodyViewBox}>
          <Defs>
            <ClipPath id="sclip"><Path d={SLIME_BODY} /></ClipPath>
            <RadialGradient id="shadow" cx="0" cy="3.5" r={reach} fx="0" fy="3.5" gradientUnits="userSpaceOnUse">
              {stops([[0.68, tile.shadow, pale ? 0.2 : 0.3], [1, tile.shadow, 0]])}
            </RadialGradient>
            <RadialGradient id="skin" cx="-3" cy="-5" r="34" fx="-10" fy="-12" gradientUnits="userSpaceOnUse">
              {stops([[0, s.core, baseOp], [0.48, s.mid, midOp], [0.8, s.rim, 0.9], [1, s.edge, 0.96]])}
            </RadialGradient>
            <RadialGradient id="caustic" cx="6" cy="20" r="24" fx="7" fy="21" gradientUnits="userSpaceOnUse">
              {stops([[0, s.caustic, dark ? 0.56 : 0.78], [0.58, s.causticTile, 0.28], [1, s.causticTile, 0]])}
            </RadialGradient>
          </Defs>
          <Circle cy="3.5" r={reach} fill="url(#shadow)" />
          <G clipPath="url(#sclip)">
            <Path d={SLIME_BODY} fill="url(#skin)" />
            <Path d={SLIME_CAUSTIC} fill="url(#caustic)" />
            {fine && (
              <G>
                <Circle cx="-17.5" cy="12.5" r="2.5" fill={WHITE} fillOpacity="0.26" stroke={WHITE} strokeOpacity="0.48" strokeWidth="0.65" />
                <Circle cx="-13.2" cy="18.2" r="1.35" fill={WHITE} fillOpacity="0.32" />
                <Circle cx="18.4" cy="11.5" r="2" fill={WHITE} fillOpacity="0.24" stroke={WHITE} strokeOpacity="0.45" strokeWidth="0.6" />
              </G>
            )}
            <Path d={SLIME_GLOSS_MAIN} fill={WHITE} fillOpacity={dark ? 0.72 : 0.86} />
            <Ellipse cx="-17.8" cy="-3.6" rx="2.1" ry="2.7" rotation={-18} origin="-17.8, -3.6" fill={WHITE} fillOpacity={dark ? 0.56 : 0.72} />
          </G>
          <Path d={SLIME_BODY} fill="none" stroke={s.stroke} strokeOpacity={dark ? 0.34 : 0.55} strokeWidth={fine ? 1.15 : 1.5} />
        </Svg>
      );
    }
    return (
      <Svg width={size} height={size} viewBox={bodyViewBox}>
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
    );
  };

  const m = c.mecha;
  return {
    eyeSize,
    radPx,
    back: (
      <Svg width={size} height={size} viewBox="0 0 100 100">
        <Defs>
          <ClipPath id="tile"><Path d={TILE} /></ClipPath>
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
          <Path d={TILE} fill="none" stroke={WHITE} strokeOpacity="0.22" strokeWidth="1.6" />
        </G>
      </Svg>
    ),
    line: inked(
      <>
        {fine && (
          <G y={2}>
            {[7, 4.5, 2].map((wide) => (
              <Path
                key={wide} d={outline} fill="none"
                stroke={material === "mecha" ? style.ink : tile.shadow}
                strokeOpacity={material === "mecha" ? 0.14 : pale ? 0.05 : 0.09}
                strokeWidth={wide} strokeLinejoin="round"
              />
            ))}
          </G>
        )}
        {part(0, last + 1)}
      </>,
    ),
    faint: () => inked(<Path d={outlineOf(x, y, line.widths.map((w) => w * 0.22))} fill="url(#ink)" />),
    pieces: () =>
      Array.from({ length: PIECES }, (_, i) =>
        inked(part(Math.floor((i / PIECES) * last), Math.floor(((i + 1) / PIECES) * last) + 1)),
      ),
    body: drawBody(),
    mechaShadow: (
      <Svg width={size} height={size} viewBox={bodyViewBox}>
        <Defs>
          <RadialGradient id="mshadow" cx="0" cy="4" r={reach} fx="0" fy="4" gradientUnits="userSpaceOnUse">
            {stops([[0.68, tile.shadow, pale ? 0.28 : 0.48], [1, tile.shadow, 0]])}
          </RadialGradient>
        </Defs>
        <Circle cy="4" r={reach} fill="url(#mshadow)" />
      </Svg>
    ),
    mechaInner: (
      <Svg width={sphereSize} height={sphereSize} viewBox="-27.5 -27.5 55 55">
        <Defs>
          <RadialGradient id="innerskin" cx="0" cy="0" r="30.5" fx="-10" fy="-12" gradientUnits="userSpaceOnUse">
            {stops([[0, m.innerSkin[0]], [0.5, m.innerSkin[1]], [0.8, m.innerSkin[2]], [1, m.innerSkin[3]]])}
          </RadialGradient>
        </Defs>
        <Circle r={BODY} fill="url(#innerskin)" />
      </Svg>
    ),
    mechaShell: (
      <Svg width={sphereSize} height={sphereSize} viewBox="-27.5 -27.5 55 55">
        <Defs>
          <RadialGradient id="shell" cx="-6" cy="-10" r="38" fx="-11" fy="-14" gradientUnits="userSpaceOnUse">
            {stops([[0, m.shellHi], [0.34, m.shellMid], [0.78, m.shellDeep], [0.95, m.shellMid], [1, m.shellRim]])}
          </RadialGradient>
        </Defs>
        <Circle r={BODY} fill="url(#shell)" />
      </Svg>
    ),
    mechaFace: (
      <Svg width={sphereSize} height={sphereSize} viewBox="-27.5 -27.5 55 55">
        <Defs>
          <LinearGradient id="mface" x1="-14" y1="-20" x2="16" y2="22" gradientUnits="userSpaceOnUse">
            {stops([[0, m.faceHi], [0.3, m.faceMid], [0.64, m.faceWarm], [0.88, m.faceBounce], [1, m.faceMid]])}
          </LinearGradient>
        </Defs>
        <Path d={MECHA_FACE} y={1.4} fill="#240505" fillOpacity="0.34" />
        <Path d={MECHA_FACE} fill="url(#mface)" />
        <Path d={MECHA_FACE_GLOSS} fill={WHITE} fillOpacity="0.22" />
        <Path d={MECHA_FACE_JAW} fill={m.faceWarm} fillOpacity="0.26" />
        <Path d={MECHA_FACE} fill="none" stroke={WHITE} strokeOpacity="0.48" strokeWidth={fine ? 0.72 : 0.9} />
        {fine && <Path d="M-9 11.8 Q0 14.2 9 11.8" fill="none" stroke={m.faceWarm} strokeOpacity="0.42" strokeWidth="0.8" strokeLinecap="round" />}
      </Svg>
    ),
    mechaDome: (
      <Svg width={sphereSize} height={sphereSize} viewBox="-27.5 -27.5 55 55">
        <Defs>
          <RadialGradient id="mdome" cx="0" cy="0" r="29.5" fx="-11" fy="-14" gradientUnits="userSpaceOnUse">
            {stops([[0, WHITE, 0.34], [0.35, WHITE, 0.06], [0.74, BLACK, 0], [1, BLACK, 0.24]])}
          </RadialGradient>
          <LinearGradient id="mcresc" x1="-19" y1="-23" x2="4" y2="-4" gradientUnits="userSpaceOnUse">
            {stops([[0, WHITE, 0.62], [0.58, WHITE, 0.16], [1, WHITE, 0]])}
          </LinearGradient>
        </Defs>
        <Circle r={BODY} fill="url(#mdome)" />
        <Path d={METAL_CRESCENT} fill="url(#mcresc)" />
        <Circle r={BODY - 0.55} fill="none" stroke={WHITE} strokeOpacity="0.26" strokeWidth={fine ? 1.05 : 1.3} />
      </Svg>
    ),
    open: eye(<Rect x="-4.4" y="-9.5" width="8.8" height="19" rx="4.4" fill={c.eye} />),
    smile: eye(<Path d="M -5.4 1.8 Q 0 -5.6 5.4 1.8" stroke={c.eye} strokeWidth="3.6" strokeLinecap="round" fill="none" />),
    innerOpen: eye(<Rect x="-4.4" y="-9.5" width="8.8" height="19" rx="4.4" fill={m.innerEye} />),
    innerSmile: eye(<Path d="M -5.4 1.8 Q 0 -5.6 5.4 1.8" stroke={m.innerEye} strokeWidth="3.6" strokeLinecap="round" fill="none" />),
    mechaOpen: eye(
      <>
        <Rect x="-5.2" y="-7.6" width="10.4" height="16.2" rx="4.6" fill="#0f1b2e" fillOpacity="0.3" />
        <Rect x="-6" y="-8.8" width="12" height="17.6" rx="5.4" fill={m.arc} fillOpacity="0.4" />
        <Rect x="-4.4" y="-7.2" width="8.8" height="14.4" rx="4" fill={m.arc} fillOpacity="0.82" />
        <Rect x="-3" y="-5.6" width="6" height="11.2" rx="2.7" fill={m.arcCore} />
      </>,
    ),
    mechaSmile: eye(
      <>
        <Path d="M -5.2 1.6 Q 0 -5.2 5.2 1.6" stroke={m.arc} strokeWidth="4.2" strokeLinecap="round" fill="none" strokeOpacity="0.55" />
        <Path d="M -5.2 1.6 Q 0 -5.2 5.2 1.6" stroke={m.arcCore} strokeWidth="2.2" strokeLinecap="round" fill="none" />
      </>,
    ),
  };
}

const times = (value: Animated.Value, by: number) =>
  value.interpolate({ inputRange: [0, 1], outputRange: [0, by] });
const degrees = (value: Animated.Value, by = 1) =>
  value.interpolate({ inputRange: [-360, 360], outputRange: [`${-360 * by}deg`, `${360 * by}deg`] });

const written = (write: Animated.Value, piece: number) => {
  const at = 0.07 + (piece / PIECES) * 0.68;
  return write.interpolate({ inputRange: [0, 0.06, at, at + 0.05, 1], outputRange: [1, 0, 0, 1, 1] });
};
const standing = (write: Animated.Value) =>
  write.interpolate({ inputRange: [0, 0.06, 0.9, 1], outputRange: [1, 0, 0, 1] });

function Writing({ write, faint, pieces }: { write: Animated.Value; faint: () => ReactNode; pieces: () => ReactNode[] }): ReactNode {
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
  at: EyeValues; smile: Animated.Value; middle: { x: number; y: number };
  unit: number; side: number; open: ReactNode; smiling: ReactNode;
}
function Eye({ at, smile, middle, unit, side, open, smiling }: EyeProps): ReactNode {
  return (
    <Animated.View
      style={{
        position: "absolute", left: middle.x - side / 2, top: middle.y - side / 2, width: side, height: side,
        transform: [
          { translateX: times(at.x, unit) }, { translateY: times(at.y, unit) },
          { rotate: degrees(at.tilt) }, { scaleX: at.wide }, { scaleY: at.lid },
        ],
      }}
    >
      <Animated.View style={[StyleSheet.absoluteFill, { opacity: smile.interpolate({ inputRange: [0, 0.7, 1], outputRange: [1, 0, 0] }) }]}>{open}</Animated.View>
      <Animated.View style={[StyleSheet.absoluteFill, { opacity: smile.interpolate({ inputRange: [0, 0.15, 0.9, 1], outputRange: [0, 0, 1, 1] }) }]}>{smiling}</Animated.View>
    </Animated.View>
  );
}

interface MechaEyeProps {
  side: -1 | 1; lid: Animated.Value; head: HeadValues; smile: Animated.Value;
  center: number; bodyUnit: number; eyeSize: number; open: ReactNode; smiling: ReactNode;
}
function MechaEye({ side, lid, head, smile, center, bodyUnit, eyeSize, open, smiling }: MechaEyeProps): ReactNode {
  return (
    <Animated.View
      style={{
        position: "absolute",
        left: center + side * 6.8 * bodyUnit - eyeSize / 2,
        top: center - 1 * bodyUnit - eyeSize / 2,
        width: eyeSize, height: eyeSize,
        transform: [
          { translateX: times(head.microX, bodyUnit) },
          { translateY: times(head.microY, bodyUnit) },
          { rotate: degrees(head.worry, side === 1 ? -17 : 17) },
          { scaleX: 0.9 }, { scaleY: times(lid, 0.82) },
        ],
      }}
    >
      <Animated.View style={[StyleSheet.absoluteFill, { opacity: smile.interpolate({ inputRange: [0, 0.7, 1], outputRange: [1, 0, 0] }) }]}>{open}</Animated.View>
      <Animated.View style={[StyleSheet.absoluteFill, { opacity: smile.interpolate({ inputRange: [0, 0.15, 0.9, 1], outputRange: [0, 0, 1, 1] }) }]}>{smiling}</Animated.View>
    </Animated.View>
  );
}

export function Mark({ size, busy = false, off = false, happy = false }: { size: number; busy?: boolean; off?: boolean; happy?: boolean }): ReactNode {
  const c = useTheme();
  const { logo } = c;
  const large = size >= LARGE;
  const { values: v, writing, poke } = useMarkMotion({ busy, off, happy, floats: large, logo });
  const unit = size / 100;
  const middle = { x: logo.bot.x * unit, y: logo.bot.y * unit };
  const bodyUnit = (unit * logo.bot.r) / BODY;
  const layers = useMemo(() => drawLayers(size, logo), [size, logo]);
  const canPoke = large && !busy && !off;

  return (
    <Pressable
      accessible={false}
      importantForAccessibility="no-hide-descendants"
      disabled={!canPoke}
      onPress={() => { native.haptic("tick"); poke(); }}
      style={[
        { width: size, height: size, borderRadius: size * 0.3, boxShadow: off ? undefined : `0px ${size / 12}px ${size / 3}px ${c.brandRing}` },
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
              transform: [{ translateY: times(v.float, unit) }, { translateY: times(v.hop, unit) }, { scaleX: v.wide }, { scaleY: v.tall }],
            },
          ]}
        >
          {logo.material === "mecha" ? (
            <>
              {layers.mechaShadow}
              <View
                style={{
                  position: "absolute", left: middle.x - layers.radPx, top: middle.y - layers.radPx,
                  width: layers.radPx * 2, height: layers.radPx * 2, borderRadius: layers.radPx, overflow: "hidden",
                }}
              >
                <View style={StyleSheet.absoluteFill}>
                  {layers.mechaInner}
                  {v.eyes.map((at, i) => (
                    <Eye
                      key={i} at={at} smile={v.smile} middle={{ x: layers.radPx, y: layers.radPx }}
                      unit={bodyUnit} side={layers.eyeSize} open={layers.innerOpen} smiling={layers.innerSmile}
                    />
                  ))}
                </View>
                <Animated.View
                  style={[
                    StyleSheet.absoluteFill,
                    {
                      opacity: v.armorShell.interpolate({ inputRange: [0, 0.72, 1], outputRange: [1, 1, 0] }),
                      transform: [{ scale: v.armorShell.interpolate({ inputRange: [0, 1], outputRange: [1, 1.35] }) }],
                    },
                  ]}
                >
                  {layers.mechaShell}
                </Animated.View>
                <Animated.View
                  style={[
                    StyleSheet.absoluteFill,
                    {
                      transform: [
                        { translateX: times(v.head.tx, bodyUnit) },
                        { translateY: times(v.head.ty, bodyUnit) },
                        { rotate: degrees(v.head.deg) },
                        { scaleX: v.head.sx },
                        { scaleY: v.head.sy },
                      ],
                    },
                  ]}
                >
                  <Animated.View
                    style={[
                      StyleSheet.absoluteFill,
                      {
                        opacity: v.armorFace.interpolate({ inputRange: [0, 0.65, 1], outputRange: [1, 1, 0] }),
                        transform: [{ translateY: times(v.armorFace, -42 * bodyUnit) }],
                      },
                    ]}
                  >
                    {layers.mechaFace}
                    <MechaEye side={-1} lid={v.eyes[0].lid} head={v.head} smile={v.smile} center={layers.radPx} bodyUnit={bodyUnit} eyeSize={layers.eyeSize} open={layers.mechaOpen} smiling={layers.mechaSmile} />
                    <MechaEye side={1} lid={v.eyes[1].lid} head={v.head} smile={v.smile} center={layers.radPx} bodyUnit={bodyUnit} eyeSize={layers.eyeSize} open={layers.mechaOpen} smiling={layers.mechaSmile} />
                  </Animated.View>
                </Animated.View>
                <View pointerEvents="none" style={StyleSheet.absoluteFill}>{layers.mechaDome}</View>
              </View>
            </>
          ) : (
            <>
              {layers.body}
              {v.eyes.map((at, i) => (
                <Eye key={i} at={at} smile={v.smile} middle={middle} unit={bodyUnit} side={layers.eyeSize} open={layers.open} smiling={layers.smile} />
              ))}
            </>
          )}
        </Animated.View>
      </View>
    </Pressable>
  );
}

const local = StyleSheet.create({
  clip: { overflow: "hidden" },
  off: { opacity: 0.5, filter: [{ grayscale: 1 }] },
});
