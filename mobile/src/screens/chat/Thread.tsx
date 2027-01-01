import { Children, Component, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  Keyboard,
  StyleSheet,
  View,
  type NativeScrollEvent,
  type NativeSyntheticEvent,
  type ScrollViewInstance,
} from "react-native";
import { KeyboardChatScrollView, KeyboardStickyView } from "react-native-keyboard-controller";
import Animated, { FadeIn, FadeOut } from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { t } from "../../i18n";
import { Icon, Spinner } from "../../Icons";
import { isReduced } from "../../motion";
import { PaneWidth } from "../../Panes";
import { BAR, Edge } from "../../Screen";
import { useTheme } from "../../theme";
import { Link, Press, Txt, styles } from "../../ui";

/** What is shown at first, and how many more each time the owner asks for earlier ones. */
const PAGE = 24;
const NEAR_END = 60;
/** By then a flick has carried the page further than that. */
const REST_MS = 160;

/** A place in the text: which row, and how far into it as a share of its height. */
interface Place {
  row: number;
  part: number;
}

/** Every view has these; the types leave them out. */
type Laid = Pick<HTMLElement, "offsetTop" | "offsetHeight">;

/** Text gets other line breaks when the page changes its width. Reads the place before that and returns to it after. */
class KeepPlace extends Component<{ width: number; read: () => Place | null; restore: (place: Place | null) => void }> {
  getSnapshotBeforeUpdate(before: { width: number }): { place: Place | null } | null {
    return before.width === this.props.width ? null : { place: this.props.read() };
  }
  componentDidUpdate(_props: unknown, _state: unknown, found?: { place: Place | null } | null): void {
    if (found) this.props.restore(found.place);
  }
  render(): ReactNode {
    return null;
  }
}

/** Stays at the newest text while the owner is there, and leaves the page alone while they read further up. */
function useFollow() {
  const ref = useRef<ScrollViewInstance>(null);
  const follows = useRef(true);
  const byHand = useRef(false);
  const last = useRef({ y: 0, left: 0 });
  /** Nothing glides before the page has stood once: it opens at its end. */
  const stood = useRef(false);
  const [away, setAway] = useState(false);
  const toEnd = (animated: boolean) => {
    follows.current = true;
    setAway(false);
    ref.current?.scrollToEnd({ animated: animated && !isReduced() });
  };
  const settle = () => {
    if (follows.current && !byHand.current) toEnd(stood.current);
  };
  const timers = useRef<ReturnType<typeof setTimeout>[]>([]);
  useEffect(() => {
    timers.current.push(setTimeout(() => (stood.current = true), 500));
    return () => timers.current.forEach(clearTimeout);
  }, []);
  const onScroll = ({ nativeEvent: e }: NativeSyntheticEvent<NativeScrollEvent>) => {
    const { y } = e.contentOffset;
    const left = e.contentSize.height - e.layoutMeasurement.height - y;
    // Growing text and a changing input move the page as well; only the owner's finger takes it away from the end.
    if (byHand.current && y < last.current.y) follows.current = false;
    else if (left < NEAR_END && y >= last.current.y) follows.current = true;
    last.current = { y, left };
    setAway(!follows.current && left >= NEAR_END);
  };
  const letGo = () => {
    byHand.current = false;
    // A nudge that came to rest near the end was not meant to leave it.
    timers.current = [
      setTimeout(() => {
        if (!byHand.current && last.current.left < NEAR_END) toEnd(true);
      }, REST_MS),
    ];
  };
  /** Rows as they are laid out right now. */
  const rows = (): Laid[] => {
    const all: readonly unknown[] = [...(ref.current?.getInnerViewRef()?.children ?? [])];
    return all as Laid[];
  };
  const read = (top: number): Place | null => {
    if (follows.current) return null;
    // Asked of the view itself: the last scroll events may have been left out.
    const y = (ref.current?.getNativeScrollRef()?.scrollTop ?? last.current.y) + top;
    const all = rows();
    const row = all.findIndex((r) => r.offsetTop + r.offsetHeight > y);
    const at = all[row];
    return at ? { row, part: Math.max(0, (y - at.offsetTop) / at.offsetHeight) } : null;
  };
  const restore = (place: Place | null, top: number) => {
    // Sizes reported by this change are not new text: nothing glides.
    stood.current = false;
    timers.current.push(setTimeout(() => (stood.current = true), 500));
    const go = () => {
      const at = place && rows()[place.row];
      if (at) ref.current?.scrollTo({ y: at.offsetTop + place.part * at.offsetHeight - top, animated: false });
      else toEnd(false);
    };
    // Scrolling overtakes the new layout on its way to the screen, and the phone then moves the page once more itself.
    requestAnimationFrame(() => requestAnimationFrame(go));
  };
  const events = {
    onScroll,
    onScrollBeginDrag: () => {
      byHand.current = true;
    },
    onScrollEndDrag: letGo,
    onContentSizeChange: settle,
    onLayout: settle,
  };
  return { ref, away, toEnd, read, restore, events };
}

function Earlier({ state, onPress }: { state?: "loading" | "failed"; onPress: () => void }) {
  if (state === "loading") return <Spinner />;
  return (
    <>
      {state === "failed" && (
        <Txt size="small" tone="amber">
          {t.common.loadFailed}
        </Txt>
      )}
      <Link label={state === "failed" ? t.common.retry : t.chat.earlier} onPress={onPress} />
    </>
  );
}

/** Rows of a conversation, oldest first. `jump`: a new value goes to the end, e.g. when the owner has sent something.
 *  `onEarlier`: loads rows that are not here yet; `earlier` tells how that goes. `end`: the height of the input.
 *  Pass `total` and `render` instead of `children` when many rows are loaded so only the visible tail is built. */
export type ThreadProps = {
  jump?: string;
  onEarlier?: () => void;
  earlier?: "loading" | "failed";
  end: number;
} & (
  | { children: ReactNode; total?: never; render?: never }
  | {
      /** Total rows available; only the trailing `limit` rows are built via `render`. */
      total: number;
      /** Builds the visible trailing window `[start, total)` in order. */
      render: (start: number, total: number) => ReactNode;
      children?: never;
    }
);

export function Thread({
  jump,
  onEarlier,
  earlier: loads,
  end,
  children,
  total,
  render,
}: ThreadProps): ReactNode {
  const c = useTheme();
  const insets = useSafeAreaInsets();
  const follow = useFollow();
  const width = useContext(PaneWidth);
  // The first line below the bar is the one being read.
  const top = insets.top + BAR + 8;
  useEffect(() => {
    if (jump) follow.toEnd(true);
    // `follow` is new on every render; only a new `jump` moves the page.
  }, [jump]);
  const [limit, setLimit] = useState(PAGE);
  const count = render ? Math.max(0, total) : 0;
  const start = render ? Math.max(0, count - limit) : 0;
  const windowed = useMemo(() => (render ? render(start, count) : null), [render, start, count]);
  let hidden: boolean;
  let visible: ReactNode;
  if (render) {
    hidden = start > 0;
    visible = windowed;
  } else {
    const rows = Children.toArray(children);
    hidden = rows.length > limit;
    visible = rows.slice(-limit);
  }
  const earlier = () => {
    setLimit((n) => n + PAGE);
    if (!hidden) onEarlier?.();
  };
  return (
    <View style={styles.fill}>
      <KeepPlace width={width} read={() => follow.read(top)} restore={(place) => follow.restore(place, top)} />
      <KeyboardChatScrollView
        ref={follow.ref}
        {...follow.events}
        offset={insets.bottom}
        keyboardLiftBehavior="whenAtEnd"
        scrollEventThrottle={32}
        maintainVisibleContentPosition={{ minIndexForVisible: 1 }}
        keyboardShouldPersistTaps="handled"
        keyboardDismissMode="interactive"
        showsVerticalScrollIndicator={false}
        contentContainerStyle={[
          styles.column,
          local.list,
          { paddingTop: insets.top + BAR + 18, paddingBottom: end + 14 },
        ]}
      >
        {(hidden || onEarlier) && (
          <View key="earlier" style={local.earlier}>
            <Earlier state={hidden ? undefined : loads} onPress={earlier} />
          </View>
        )}
        {visible}
      </KeyboardChatScrollView>
      {follow.away && (
        <KeyboardStickyView offset={{ closed: 0, opened: insets.bottom }} style={[local.toEnd, { bottom: end + 10 }]}>
          <Animated.View entering={FadeIn.duration(140)} exiting={FadeOut.duration(140)}>
            <Press label={t.chat.toEnd} onPress={() => follow.toEnd(true)}>
              <View style={[styles.round, { backgroundColor: c.card, boxShadow: c.floatShadow }]}>
                <Icon name="down" size={21} color={c.ink} />
              </View>
            </Press>
          </Animated.View>
        </KeyboardStickyView>
      )}
    </View>
  );
}

/** A page with an input at its end that stands on the keyboard. The rows run beneath both bars.
 *  `children` gets the height the input covers. */
export function ThreadPage({
  active,
  bar,
  input,
  children,
}: {
  active: boolean;
  bar: ReactNode;
  input: ReactNode;
  children: (end: number) => ReactNode;
}): ReactNode {
  const c = useTheme();
  const insets = useSafeAreaInsets();
  const [end, setEnd] = useState(insets.bottom + 70);
  useEffect(() => {
    if (!active) Keyboard.dismiss();
  }, [active]);
  return (
    <View style={[styles.fill, { backgroundColor: c.shell }]}>
      {children(end)}
      {bar}
      <KeyboardStickyView
        enabled={active}
        offset={{ closed: 0, opened: insets.bottom }}
        style={local.input}
        pointerEvents="box-none"
        onLayout={(e) => setEnd(e.nativeEvent.layout.height)}
      >
        <View style={local.under} pointerEvents="none">
          <Edge height={end} color={c.shell} from="bottom" />
        </View>
        <View style={styles.column} pointerEvents="box-none">
          {input}
        </View>
      </KeyboardStickyView>
    </View>
  );
}

const local = StyleSheet.create({
  list: { paddingHorizontal: 16, gap: 16 },
  earlier: { flexDirection: "row", alignItems: "center", gap: 12, minHeight: 32 },
  toEnd: { position: "absolute", right: 16 },
  input: { position: "absolute", left: 0, right: 0, bottom: 0 },
  under: { position: "absolute", left: 0, right: 0, bottom: 0 },
});
