import { useEffect, useRef, useState, type ReactElement, type ReactNode } from "react";
import { RefreshControl, StyleSheet, View, type RefreshControlProps, type StyleProp, type ViewStyle } from "react-native";
import Animated, {
  interpolate,
  useAnimatedRef,
  useAnimatedScrollHandler,
  useAnimatedStyle,
  useSharedValue,
  withSpring,
  type AnimatedRef,
  type SharedValue,
} from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { scheduleOnRN } from "react-native-worklets";
import { t } from "./i18n";
import { SETTLE } from "./motion";
import { useTheme } from "./theme";
import { IconButton, Txt, styles } from "./ui";

/** The bar with the buttons, below the phone's own bar. */
export const BAR = 46;
const FADE = 16;

/** Lets what scrolls beneath fade into `color`. `from`: the solid side. */
export function Edge({ height, color, from }: { height: number; color: string; from: "top" | "bottom" }): ReactNode {
  const to = from === "top" ? "to bottom" : "to top";
  return (
    <View
      pointerEvents="none"
      style={{ height, backgroundImage: `linear-gradient(${to}, ${color} 0%, ${clear(color, 0.72)} 48%, ${clear(color, 0)} 100%)` }}
    />
  );
}
/** `#rrggbb` with an opacity. Fading to "transparent" would turn grey on the way. */
const clear = (hex: string, opacity: number): string =>
  `${hex}${Math.round(opacity * 255).toString(16).padStart(2, "0")}`;

/** Floats over the top of a page. `scrolled`: how far the page is, so nothing at rest is faded.
 *  `left`: takes the place of the title. `taps`: something in `below` can be tapped. */
export function TopBar({
  title,
  below,
  left,
  onBack,
  right,
  scrolled,
  taps,
  inset = true,
}: {
  title?: string;
  below?: ReactNode;
  left?: ReactNode;
  onBack?: () => void;
  right?: ReactNode;
  scrolled?: SharedValue<number>;
  taps?: boolean;
  inset?: boolean;
}): ReactNode {
  const c = useTheme();
  const insets = useSafeAreaInsets();
  const top = inset ? insets.top : 0;
  const edge = useAnimatedStyle(() => ({
    opacity: scrolled ? interpolate(scrolled.value, [0, FADE], [0, 1], "clamp") : 1,
  }));
  return (
    <View style={local.top} pointerEvents="box-none">
      <View style={{ height: top + BAR - 4, backgroundColor: c.shell }} pointerEvents="none" />
      <Animated.View style={edge} pointerEvents="none">
        <Edge height={FADE + 10} color={c.shell} from="top" />
      </Animated.View>
      <View style={[local.bar, { top }]} pointerEvents="box-none">
        {left !== undefined ? (
          <View style={local.left}>{left}</View>
        ) : (
          <>
            <View style={local.side}>
              {onBack && <IconButton name="back" label={t.common.back} onPress={onBack} />}
            </View>
            <View style={local.middle} pointerEvents={taps ? "box-none" : "none"}>
              {title ? (
                <Txt size="heading" bold lines={1}>
                  {title}
                </Txt>
              ) : null}
              {below}
            </View>
          </>
        )}
        <View style={[local.side, local.right]}>{right}</View>
      </View>
    </View>
  );
}

/** Actions that float over the end of a page. Keeps its last content while it slides away. */
function Footer({ children, onHeight }: { children: ReactNode; onHeight: (h: number) => void }): ReactNode {
  const c = useTheme();
  const insets = useSafeAreaInsets();
  const shown = Boolean(children);
  const away = useSharedValue(shown ? 0 : 1);
  const [kept, setKept] = useState<ReactNode>(children);
  if (shown && kept !== children) setKept(children);
  useEffect(() => {
    const gone = () => {
      setKept(null);
      onHeight(0);
    };
    away.value = withSpring(shown ? 0 : 1, SETTLE, (finished) => {
      if (finished && !shown) scheduleOnRN(gone);
    });
  }, [shown, away, onHeight]);
  const place = useAnimatedStyle(() => ({ transform: [{ translateY: away.value * 180 }], opacity: 1 - away.value * 0.4 }));
  if (!kept) return null;
  return (
    <Animated.View
      pointerEvents={shown ? "box-none" : "none"}
      onLayout={(e) => onHeight(e.nativeEvent.layout.height)}
      style={[local.footer, place]}
    >
      <Edge height={FADE + 8} color={c.shell} from="bottom" />
      <View style={{ backgroundColor: c.shell }}>
        <View style={[local.footerBody, { paddingBottom: insets.bottom + 8 }]}>{shown ? children : kept}</View>
      </View>
    </Animated.View>
  );
}

/** What a scrolling view of a `Screen` takes over, whether it holds a few things or a long list. */
export interface ScrollBits {
  ref: AnimatedRef<Animated.ScrollView>;
  onScroll: ReturnType<typeof useAnimatedScrollHandler>;
  scrollEventThrottle: number;
  keyboardShouldPersistTaps: "handled";
  showsVerticalScrollIndicator: boolean;
  contentContainerStyle: StyleProp<ViewStyle>;
  refreshControl: ReactElement<RefreshControlProps> | undefined;
}

/** One page: a bar, scrolling content and optional actions that float over its end. */
export function Screen({
  title,
  left,
  onBack,
  right,
  footer,
  bottom = 0,
  onRefresh,
  refreshing,
  scroll,
  body,
  children,
}: {
  title?: string;
  /** In the bar, in place of the title. */
  left?: ReactNode;
  onBack?: () => void;
  right?: ReactNode;
  footer?: ReactNode;
  /** Room at the end for something that floats over the page. */
  bottom?: number;
  onRefresh?: () => void;
  refreshing?: boolean;
  /** Filled in with the scrolling view. */
  scroll?: (view: AnimatedRef<Animated.ScrollView>) => void;
  /** Draws the scrolling view itself, for long lists. */
  body?: (bits: ScrollBits) => ReactNode;
  children?: ReactNode;
}): ReactNode {
  const c = useTheme();
  const insets = useSafeAreaInsets();
  const [footerHeight, setFooterHeight] = useState(0);
  const view = useAnimatedRef<Animated.ScrollView>();
  const latest = useRef(scroll);
  useEffect(() => {
    latest.current = scroll;
  });
  useEffect(() => latest.current?.(view), [view]);
  const scrolled = useSharedValue(0);
  const onScroll = useAnimatedScrollHandler((e) => {
    scrolled.value = e.contentOffset.y;
  });
  const start = insets.top + BAR;
  const bits: ScrollBits = {
    ref: view,
    onScroll,
    scrollEventThrottle: 16,
    keyboardShouldPersistTaps: "handled",
    showsVerticalScrollIndicator: false,
    contentContainerStyle: [
      styles.column,
      local.content,
      { paddingTop: start + 6, paddingBottom: Math.max(footerHeight, insets.bottom + bottom) + 12 },
    ],
    refreshControl: onRefresh && (
      <RefreshControl
        refreshing={Boolean(refreshing)}
        onRefresh={onRefresh}
        progressViewOffset={start}
        colors={[c.brand]}
        progressBackgroundColor={c.card}
      />
    ),
  };
  return (
    <View style={[styles.fill, { backgroundColor: c.shell }]}>
      {body ? (
        body(bits)
      ) : (
        <Animated.ScrollView style={styles.fill} {...bits}>
          {children}
        </Animated.ScrollView>
      )}
      <TopBar title={title} onBack={onBack} left={left} right={right} scrolled={scrolled} />
      <Footer onHeight={setFooterHeight}>{footer}</Footer>
    </View>
  );
}

const local = StyleSheet.create({
  top: { position: "absolute", left: 0, right: 0, top: 0 },
  bar: { position: "absolute", left: 0, right: 0, height: BAR, flexDirection: "row", alignItems: "center", paddingHorizontal: 16, gap: 8 },
  side: { minWidth: 38, flexDirection: "row", alignItems: "center", gap: 8 },
  right: { justifyContent: "flex-end" },
  middle: { flex: 1, alignItems: "center", justifyContent: "center" },
  left: { flex: 1 },
  content: { paddingHorizontal: 16, gap: 10 },
  footer: { position: "absolute", left: 0, right: 0, bottom: 0 },
  footerBody: { width: "100%", maxWidth: 480, alignSelf: "center", paddingHorizontal: 16, paddingTop: 2, gap: 8 },
});
