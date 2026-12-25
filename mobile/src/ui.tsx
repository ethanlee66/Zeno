import { useEffect, useRef, useState, type ComponentProps, type ReactNode, type Ref } from "react";
import {
  ActivityIndicator,
  Animated,
  Pressable,
  RefreshControl,
  ScrollView,
  StyleSheet,
  Text,
  View,
  type ScrollViewInstance,
  type StyleProp,
  type TextStyle,
  type ViewStyle,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import Svg, { Defs, LinearGradient, Rect, Stop } from "react-native-svg";
import { t } from "./i18n";
import { Icon } from "./Icons";
import { EASE, isReduced } from "./motion";
import { useTheme, type Theme } from "./theme";

type Tone = "ink" | "inkSoft" | "inkMuted" | "brandInk" | "danger" | "amber";
const SIZES = { large: 26, title: 23, heading: 16, body: 15, small: 13 } as const;

export function Txt({
  size = "body",
  tone = "ink",
  bold,
  medium,
  mono,
  lines,
  selectable,
  style,
  children,
}: {
  size?: keyof typeof SIZES;
  tone?: Tone;
  bold?: boolean;
  medium?: boolean;
  mono?: boolean;
  lines?: number;
  selectable?: boolean;
  style?: StyleProp<TextStyle>;
  children: ReactNode;
}): ReactNode {
  const c = useTheme();
  const fontSize = SIZES[size];
  const display = fontSize > 20;
  return (
    <Text
      numberOfLines={lines}
      selectable={selectable}
      style={[
        { color: c[tone], fontSize, lineHeight: Math.round(fontSize * (display ? 1.35 : 1.55)) },
        display && styles.display,
        medium && styles.medium,
        bold && styles.bold,
        mono && styles.mono,
        style,
      ]}
    >
      {children}
    </Text>
  );
}

/** Gives way a little under the finger. */
export function Press({
  onPress,
  disabled,
  style,
  label,
  selected,
  expanded,
  busy,
  slop,
  children,
}: {
  onPress?: () => void;
  disabled?: boolean;
  style?: StyleProp<ViewStyle>;
  label?: string;
  selected?: boolean;
  expanded?: boolean;
  busy?: boolean;
  /** Takes touches this far outside what is drawn. */
  slop?: number;
  children: ReactNode | ((pressed: boolean) => ReactNode);
}): ReactNode {
  const scale = useRef(new Animated.Value(1)).current;
  const to = (toValue: number) => {
    if (!isReduced()) {
      Animated.spring(scale, {
        toValue,
        speed: 40,
        bounciness: toValue === 1 ? 6 : 0,
        useNativeDriver: true,
      }).start();
    }
  };
  return (
    <Animated.View style={[style, { transform: [{ scale }] }]}>
      <Pressable
        accessibilityRole={onPress ? "button" : undefined}
        accessibilityLabel={label}
        accessibilityState={{
          disabled: Boolean(disabled || busy),
          selected: Boolean(selected),
          expanded,
          busy: Boolean(busy),
        }}
        disabled={disabled || busy || !onPress}
        hitSlop={slop}
        onPress={onPress}
        onPressIn={() => to(0.97)}
        onPressOut={() => to(1)}
      >
        {({ pressed }) => (typeof children === "function" ? children(pressed) : children)}
      </Pressable>
    </Animated.View>
  );
}

/** `soft`: the next step towards the primary action, not the action itself. */
export type ButtonKind = "primary" | "soft" | "plain" | "danger";

/** `down`: the background while pressed. `line`: the border, if any. */
function buttonLook(kind: ButtonKind, c: Theme) {
  switch (kind) {
    case "primary":
      return { bg: c.brand, down: c.brandPressed, ink: c.onBrand, line: null };
    case "soft":
      return { bg: c.brandTint, down: c.brandBorder, ink: c.brandInk, line: c.brandBorder };
    case "danger":
      return { bg: c.card, down: c.pill, ink: c.danger, line: c.line };
    case "plain":
      return { bg: c.card, down: c.pill, ink: c.inkSoft, line: c.line };
  }
}

export function Button({
  label,
  onPress,
  kind = "plain",
  disabled,
  held,
  busy,
  flex,
  compact,
}: {
  label: string;
  onPress: () => void;
  kind?: ButtonKind;
  disabled?: boolean;
  busy?: boolean;
  flex?: number;
  /** As wide as its label, for actions that are not the point of the screen. */
  compact?: boolean;
  /** Takes no taps but keeps its look, while a decision made a moment ago is on its way. */
  held?: boolean;
}): ReactNode {
  const c = useTheme();
  const look = buttonLook(kind, c);
  return (
    <Press onPress={onPress} disabled={disabled || held} busy={busy} slop={compact ? 4 : 0} style={flex !== undefined && { flex }}>
      {(pressed) => (
        <View
          style={[
            styles.button,
            compact && styles.compact,
            { backgroundColor: pressed ? look.down : look.bg, opacity: disabled && !busy ? 0.45 : 1 },
            look.line !== null && { borderWidth: 1, borderColor: look.line },
            kind === "primary" && { boxShadow: `0px 1px 3px ${c.brandRing}` },
          ]}
        >
          {busy ? (
            <ActivityIndicator color={look.ink} />
          ) : (
            <Text numberOfLines={2} style={[styles.buttonText, compact && styles.compactText, { color: look.ink }]}>
              {label}
            </Text>
          )}
        </View>
      )}
    </Press>
  );
}

export function Link({ label, onPress }: { label: string; onPress: () => void }): ReactNode {
  return (
    <Pressable accessibilityRole="button" onPress={onPress} hitSlop={10} style={styles.link}>
      <Txt size="small" tone="brandInk" medium>
        {label}
      </Txt>
    </Pressable>
  );
}

export const Dot = ({ color, size = 7 }: { color: string; size?: number }): ReactNode => (
  <View style={{ width: size, height: size, borderRadius: size / 2, backgroundColor: color }} />
);

export function Note({
  tone = "plain",
  children,
  action,
}: {
  tone?: "plain" | "amber" | "danger";
  children: ReactNode;
  action?: ReactNode;
}): ReactNode {
  const c = useTheme();
  const look = {
    plain: { bg: c.pill, ink: "inkSoft" },
    amber: { bg: c.amberTint, ink: "amber" },
    danger: { bg: c.dangerTint, ink: "danger" },
  } as const;
  return (
    <View accessibilityLiveRegion="polite" style={[styles.note, { backgroundColor: look[tone].bg }]}>
      <Txt tone={look[tone].ink} style={styles.shrink}>
        {children}
      </Txt>
      {action}
    </View>
  );
}

/** A titled part of the page, without a box around it. */
export function Section({ label, children }: { label: string; children: ReactNode }): ReactNode {
  return (
    <View style={styles.section}>
      <Txt size="small" tone="inkMuted" medium>
        {label}
      </Txt>
      {children}
    </View>
  );
}

export function Label({
  dot,
  count,
  action,
  children,
}: {
  dot?: string;
  count?: number;
  action?: ReactNode;
  children: string;
}): ReactNode {
  return (
    <View style={styles.label}>
      {dot && <Dot color={dot} />}
      <Txt size="small" tone="inkMuted" medium style={styles.shrink}>
        {children}
      </Txt>
      {count !== undefined && (
        <Txt size="small" tone="inkMuted" style={styles.digits}>
          {count}
        </Txt>
      )}
      {action}
    </View>
  );
}

export function Card({ children }: { children: ReactNode }): ReactNode {
  const c = useTheme();
  return (
    <View style={[styles.card, { backgroundColor: c.card, boxShadow: c.cardShadow }]}>
      <View style={styles.clip}>{children}</View>
    </View>
  );
}

/** A line inside a card. */
export function Row({ children, first }: { first?: boolean; children: ReactNode }): ReactNode {
  const c = useTheme();
  return (
    <View
      style={[styles.row, !first && { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: c.line }]}
    >
      {children}
    </View>
  );
}

/** One thing to open. `selected` draws the ring in the workspace's colour, as the console does. */
export function ItemCard({
  onPress,
  selected,
  color,
  children,
}: {
  onPress: () => void;
  selected?: boolean;
  color?: string | null;
  children: ReactNode;
}): ReactNode {
  const c = useTheme();
  const ring = color ?? c.inkMuted;
  return (
    <Press onPress={onPress} selected={selected}>
      {(pressed) => (
        <View
          style={[
            styles.card,
            styles.item,
            { backgroundColor: pressed ? c.pill : c.card, boxShadow: c.cardShadow },
          ]}
        >
          {selected && (
            <View
              pointerEvents="none"
              style={[
                StyleSheet.absoluteFill,
                styles.card,
                { borderWidth: 1.5, borderColor: `${ring}8c`, backgroundColor: `${ring}0d` },
              ]}
            />
          )}
          {children}
        </View>
      )}
    </Press>
  );
}

/** Fades what scrolls beneath into `color`; transparent at the top. */
export function Fade({ height, color }: { height: number; color: string }): ReactNode {
  return (
    <Svg width="100%" height={height} preserveAspectRatio="none">
      <Defs>
        <LinearGradient id="fade" x1="0" y1="0" x2="0" y2="1">
          <Stop offset="0" stopColor={color} stopOpacity="0" />
          <Stop offset="1" stopColor={color} stopOpacity="1" />
        </LinearGradient>
      </Defs>
      <Rect width="100%" height={height} fill="url(#fade)" />
    </Svg>
  );
}

const FADE = 26;
/** Keeps its last content while it slides away. */
function Footer({ children, onHeight }: { children: ReactNode; onHeight: (h: number) => void }) {
  const c = useTheme();
  const insets = useSafeAreaInsets();
  const shown = Boolean(children);
  const offset = useRef(new Animated.Value(shown ? 0 : 1)).current;
  const [kept, setKept] = useState<ReactNode>(children);
  if (shown && kept !== children) setKept(children);
  useEffect(() => {
    Animated.timing(offset, {
      toValue: shown ? 0 : 1,
      duration: isReduced() ? 0 : 320,
      easing: EASE,
      useNativeDriver: true,
    }).start(({ finished }) => {
      if (finished && !shown) {
        setKept(null);
        onHeight(0);
      }
    });
  }, [shown, offset, onHeight]);
  if (!kept) return null;
  const slide = offset.interpolate({ inputRange: [0, 1], outputRange: [0, 160] });
  return (
    <Animated.View
      pointerEvents={shown ? "box-none" : "none"}
      onLayout={(e) => onHeight(e.nativeEvent.layout.height)}
      style={[styles.footer, { transform: [{ translateY: slide }] }]}
    >
      <View pointerEvents="none">
        <Fade height={FADE} color={c.shell} />
      </View>
      <View style={[styles.footerBody, { backgroundColor: c.shell, paddingBottom: insets.bottom + 14 }]}>
        {shown ? children : kept}
      </View>
    </Animated.View>
  );
}

export function IconButton({
  name,
  label,
  onPress,
}: {
  name: ComponentProps<typeof Icon>["name"];
  label: string;
  onPress: () => void;
}): ReactNode {
  const c = useTheme();
  return (
    <Press onPress={onPress} label={label}>
      {(pressed) => (
        <View style={[styles.back, { backgroundColor: pressed ? c.pill : "transparent" }]}>
          <Icon name={name} size={name === "back" ? 26 : 22} color={c.ink} />
        </View>
      )}
    </Press>
  );
}

export function Header({
  title,
  large,
  below,
  onBack,
  right,
}: {
  title?: string;
  large?: boolean;
  /** A small line under the title. */
  below?: ReactNode;
  onBack?: () => void;
  right?: ReactNode;
}): ReactNode {
  return (
    <View style={styles.header}>
      {onBack && <IconButton name="back" label={t.common.back} onPress={onBack} />}
      <View style={[styles.fill, !onBack && styles.headerPad]}>
        {title && (
          <Txt size={large ? "large" : "heading"} bold lines={1}>
            {title}
          </Txt>
        )}
        {below}
      </View>
      {right}
    </View>
  );
}

/** One screen: a header, scrolling content and optional actions that float over its end. */
export function Screen({
  title,
  large,
  below,
  onBack,
  right,
  footer,
  onRefresh,
  refreshing,
  scrollRef,
  children,
}: {
  title?: string;
  large?: boolean;
  /** Under the title, or in its place. */
  below?: ReactNode;
  onBack?: () => void;
  right?: ReactNode;
  footer?: ReactNode;
  onRefresh?: () => void;
  refreshing?: boolean;
  scrollRef?: Ref<ScrollViewInstance>;
  children: ReactNode;
}): ReactNode {
  const c = useTheme();
  const insets = useSafeAreaInsets();
  const [footerHeight, setFooterHeight] = useState(0);
  return (
    <View style={[styles.fill, { backgroundColor: c.shell, paddingTop: insets.top }]}>
      <Header title={title} large={large} below={below} onBack={onBack} right={right} />
      <ScrollView
        ref={scrollRef}
        style={styles.fill}
        keyboardShouldPersistTaps="handled"
        contentContainerStyle={[styles.content, { paddingBottom: Math.max(footerHeight, insets.bottom) + 20 }]}
        refreshControl={
          onRefresh && (
            <RefreshControl
              refreshing={Boolean(refreshing)}
              onRefresh={onRefresh}
              colors={[c.brand]}
              progressBackgroundColor={c.card}
            />
          )
        }
      >
        {children}
      </ScrollView>
      <Footer onHeight={setFooterHeight}>{footer}</Footer>
    </View>
  );
}

export const styles = StyleSheet.create({
  fill: { flex: 1 },
  shrink: { flexShrink: 1, flexGrow: 1 },
  medium: { fontWeight: "500" },
  bold: { fontWeight: "600" },
  display: { letterSpacing: -0.4 },
  digits: { fontVariant: ["tabular-nums"] },
  mono: { fontFamily: "monospace", fontSize: 13, lineHeight: 20 },
  center: { flex: 1, alignItems: "center", justifyContent: "center", padding: 32, gap: 22 },
  centerText: { textAlign: "center" },
  line: { flexDirection: "row", alignItems: "center", gap: 8 },
  wrap: { flexDirection: "row", flexWrap: "wrap", alignItems: "center", columnGap: 8, rowGap: 2 },
  header: { flexDirection: "row", alignItems: "center", minHeight: 56, paddingRight: 8, paddingLeft: 4 },
  headerPad: { paddingLeft: 16 },
  back: { width: 48, height: 48, borderRadius: 24, alignItems: "center", justifyContent: "center" },
  content: {
    paddingHorizontal: 16,
    paddingTop: 4,
    gap: 14,
    width: "100%",
    maxWidth: 720,
    alignSelf: "center",
  },
  footer: { position: "absolute", left: 0, right: 0, bottom: 0 },
  footerBody: {
    paddingHorizontal: 16,
    paddingTop: 4,
    gap: 10,
    width: "100%",
    maxWidth: 720,
    alignSelf: "center",
  },
  button: {
    minHeight: 50,
    borderRadius: 12,
    paddingHorizontal: 16,
    paddingVertical: 10,
    alignItems: "center",
    justifyContent: "center",
  },
  compact: { minHeight: 40, paddingHorizontal: 18, paddingVertical: 8 },
  compactText: { fontSize: 15 },
  buttonText: { fontSize: 16, fontWeight: "600", textAlign: "center" },
  link: { minHeight: 32, justifyContent: "center" },
  label: { flexDirection: "row", alignItems: "center", gap: 7, paddingHorizontal: 4, minHeight: 28 },
  note: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    borderRadius: 12,
    paddingHorizontal: 14,
    paddingVertical: 10,
  },
  section: { gap: 6, paddingHorizontal: 4, marginTop: 8 },
  card: { borderRadius: 12 },
  clip: { borderRadius: 12, overflow: "hidden" },
  item: {
    flexDirection: "row",
    alignItems: "center",
    gap: 14,
    paddingHorizontal: 16,
    paddingVertical: 14,
    minHeight: 64,
  },
  /** The text of an `ItemCard`. */
  itemBody: { flex: 1, gap: 3 },
  /** A screen's title and the line below it. */
  titleBlock: { gap: 4, paddingHorizontal: 4 },
  stack: { gap: 8 },
  /** Lines loose text up with the text of titles and sections. */
  inset: { paddingHorizontal: 4 },
  loading: { marginTop: 48 },
  pad: { padding: 16, gap: 14 },
  row: { paddingHorizontal: 16, paddingVertical: 12, minHeight: 56, justifyContent: "center", gap: 2 },
});
