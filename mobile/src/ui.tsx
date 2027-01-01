import { useRef, type ComponentProps, type ReactNode } from "react";
import {
  ActivityIndicator,
  Animated,
  Pressable,
  StyleSheet,
  Text,
  View,
  type StyleProp,
  type TextStyle,
  type ViewStyle,
} from "react-native";
import { Icon } from "./Icons";
import { isReduced } from "./motion";
import { useTheme, type Theme } from "./theme";

type Tone = "ink" | "inkSoft" | "inkMuted" | "brandInk" | "danger" | "amber" | "live";
const SIZES = { title: 22, heading: 17, body: 16, small: 13 } as const;
/** Labels and rows sit close together; `prose` is text to read. */
const LINES = { title: 29, heading: 23, body: 22, small: 18 } as const;
const PROSE = 25;

export function Txt({
  size = "body",
  tone = "ink",
  bold,
  medium,
  mono,
  prose,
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
  prose?: boolean;
  lines?: number;
  selectable?: boolean;
  style?: StyleProp<TextStyle>;
  children: ReactNode;
}): ReactNode {
  const c = useTheme();
  return (
    <Text
      numberOfLines={lines}
      selectable={selectable}
      style={[
        { color: c[tone], fontSize: SIZES[size], lineHeight: prose ? PROSE : LINES[size] },
        size === "title" && styles.display,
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
  onLongPress,
  disabled,
  style,
  label,
  selected,
  expanded,
  busy,
  slop,
  flat,
  children,
}: {
  onPress?: () => void;
  onLongPress?: () => void;
  disabled?: boolean;
  style?: StyleProp<ViewStyle>;
  label?: string;
  selected?: boolean;
  expanded?: boolean;
  busy?: boolean;
  /** Takes touches this far outside what is drawn. */
  slop?: number;
  /** Stays its size, for rows that touch each other. */
  flat?: boolean;
  children: ReactNode | ((pressed: boolean) => ReactNode);
}): ReactNode {
  const scale = useRef(new Animated.Value(1)).current;
  const to = (toValue: number) => {
    if (!isReduced() && !flat) {
      Animated.spring(scale, {
        toValue,
        speed: 40,
        bounciness: toValue === 1 ? 6 : 0,
        useNativeDriver: true,
      }).start();
    }
  };
  const interactive = Boolean(onPress || onLongPress);
  const area = (
    <Pressable
      accessibilityRole={interactive ? "button" : undefined}
      accessibilityLabel={label}
      accessibilityState={{
        disabled: Boolean(disabled || busy),
        selected: Boolean(selected),
        expanded,
        busy: Boolean(busy),
      }}
      disabled={disabled || busy || !interactive}
      hitSlop={slop}
      // A row that is only scrolled past does not light up.
      unstable_pressDelay={flat ? 60 : 0}
      onPress={onPress}
      onLongPress={onLongPress}
      onPressIn={() => to(0.97)}
      onPressOut={() => to(1)}
    >
      {({ pressed }) => (typeof children === "function" ? children(pressed) : children)}
    </Pressable>
  );
  // Long lists are made of flat ones.
  if (flat) return style ? <View style={style}>{area}</View> : area;
  return <Animated.View style={[style, { transform: [{ scale }] }]}>{area}</Animated.View>;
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
      return { bg: c.card, down: c.held, ink: c.danger, line: null };
    case "plain":
      return { bg: c.card, down: c.held, ink: c.ink, line: null };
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
            kind === "primary" && !disabled && { boxShadow: `0px 6px 18px ${c.brandRing}` },
            (kind === "plain" || kind === "danger") && { boxShadow: c.cardShadow },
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

/** A titled part of the page, without a box around it. `action` stands at the end of the title. */
export function Section({ label, action, children }: {
  label: string;
  action?: ReactNode;
  children: ReactNode;
}): ReactNode {
  return (
    <View style={styles.section}>
      <View style={styles.line}>
        <Txt size="small" tone="inkMuted" medium style={styles.shrink}>
          {label}
        </Txt>
        {action}
      </View>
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
  onLongPress,
  selected,
  color,
  children,
}: {
  onPress: () => void;
  onLongPress?: () => void;
  selected?: boolean;
  color?: string | null;
  children: ReactNode;
}): ReactNode {
  const c = useTheme();
  const ring = color ?? c.inkMuted;
  return (
    <Press onPress={onPress} onLongPress={onLongPress} selected={selected}>
      {(pressed) => (
        <View
          style={[
            styles.card,
            styles.item,
            { backgroundColor: pressed ? c.held : c.card, boxShadow: c.cardShadow },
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
    <Press onPress={onPress} label={label} slop={5}>
      {(pressed) => (
        <View style={[styles.round, { backgroundColor: pressed ? c.held : c.card, boxShadow: c.cardShadow }]}>
          <Icon name={name} size={name === "back" ? 23 : 20} color={c.ink} />
        </View>
      )}
    </Press>
  );
}

/** The corners of a card. */
export const RADIUS = 18;

export const styles = StyleSheet.create({
  fill: { flex: 1 },
  shrink: { flexShrink: 1, flexGrow: 1 },
  medium: { fontWeight: "500" },
  bold: { fontWeight: "600" },
  display: { letterSpacing: -0.5 },
  digits: { fontVariant: ["tabular-nums"] },
  mono: { fontFamily: "monospace", fontSize: 13, lineHeight: 19 },
  center: { flex: 1, alignItems: "center", justifyContent: "center", padding: 32, gap: 18 },
  centerText: { textAlign: "center" },
  line: { flexDirection: "row", alignItems: "center", gap: 8 },
  wrap: { flexDirection: "row", flexWrap: "wrap", alignItems: "center", columnGap: 7, rowGap: 0 },
  /** A round button that floats on the page. */
  round: { width: 38, height: 38, borderRadius: 19, alignItems: "center", justifyContent: "center" },
  /** One readable column, also on a wide screen. */
  column: { width: "100%", maxWidth: 720, alignSelf: "center" },
  button: {
    minHeight: 48,
    borderRadius: 24,
    paddingHorizontal: 20,
    paddingVertical: 8,
    alignItems: "center",
    justifyContent: "center",
  },
  compact: { minHeight: 36, paddingHorizontal: 16, paddingVertical: 6 },
  compactText: { fontSize: 15 },
  buttonText: { fontSize: 17, fontWeight: "600", textAlign: "center" },
  link: { minHeight: 32, justifyContent: "center" },
  label: { flexDirection: "row", alignItems: "center", gap: 7, paddingHorizontal: 4, minHeight: 20 },
  note: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    borderRadius: 16,
    borderCurve: "continuous",
    paddingHorizontal: 14,
    paddingVertical: 10,
  },
  section: { gap: 5, paddingHorizontal: 4, marginTop: 6 },
  card: { borderRadius: RADIUS, borderCurve: "continuous" },
  clip: { borderRadius: RADIUS, borderCurve: "continuous", overflow: "hidden" },
  item: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    paddingHorizontal: 14,
    paddingVertical: 10,
    minHeight: 58,
  },
  /** The text of an `ItemCard`. */
  itemBody: { flex: 1, gap: 1 },
  /** A screen's title and the line below it. */
  titleBlock: { gap: 4, paddingHorizontal: 4 },
  stack: { gap: 8 },
  /** Lines loose text up with the text of titles and sections. */
  inset: { paddingHorizontal: 4 },
  loading: { marginTop: 48 },
  pad: { padding: 14, gap: 10 },
  row: { paddingHorizontal: 14, paddingVertical: 9, minHeight: 46, justifyContent: "center", gap: 1 },
});
