import { Children, useEffect, useRef, useState, type ReactNode } from "react";
import {
  Keyboard,
  KeyboardAvoidingView,
  ScrollView,
  StyleSheet,
  View,
  type NativeScrollEvent,
  type NativeSyntheticEvent,
  type ScrollViewInstance,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { t } from "../../i18n";
import { Icon, Spinner } from "../../Icons";
import { isReduced } from "../../motion";
import { useTheme } from "../../theme";
import { Link, Press, Txt, styles } from "../../ui";

/** What is shown at first, and how many more each time the owner asks for earlier ones. */
const PAGE = 24;
const NEAR_END = 60;

/** Stays at the newest text while the owner is there, and leaves the page alone while they read further up. */
function useFollow() {
  const ref = useRef<ScrollViewInstance>(null);
  const follows = useRef(true);
  const byHand = useRef(false);
  const lastY = useRef(0);
  const [away, setAway] = useState(false);
  const set = (next: boolean) => {
    follows.current = next;
    setAway(!next);
  };
  const toEnd = (animated: boolean) => {
    set(true);
    ref.current?.scrollToEnd({ animated: animated && !isReduced() });
  };
  const settle = () => {
    if (follows.current) ref.current?.scrollToEnd({ animated: false });
  };
  const onScroll = ({ nativeEvent: e }: NativeSyntheticEvent<NativeScrollEvent>) => {
    const { y } = e.contentOffset;
    const left = e.contentSize.height - e.layoutMeasurement.height - y;
    // Growing text and a changing input move the page as well; only the owner's finger takes it away from the end.
    if (left < NEAR_END) set(true);
    else if (byHand.current && y < lastY.current) set(false);
    lastY.current = y;
  };
  const moves = (on: boolean) => () => {
    byHand.current = on;
  };
  const events = {
    onScroll,
    onScrollBeginDrag: moves(true),
    onScrollEndDrag: moves(false),
    onContentSizeChange: settle,
    onLayout: settle,
  };
  return { ref, away, toEnd, events };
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
 *  `onEarlier`: loads rows that are not here yet; `earlier` tells how that goes. */
export function Thread({
  jump,
  onEarlier,
  earlier: loads,
  children,
}: {
  jump?: string;
  onEarlier?: () => void;
  earlier?: "loading" | "failed";
  children: ReactNode;
}): ReactNode {
  const c = useTheme();
  const follow = useFollow();
  useEffect(() => {
    if (jump) follow.toEnd(true);
    // `follow` is new on every render; only a new `jump` moves the page.
  }, [jump]);
  const [limit, setLimit] = useState(PAGE);
  const rows = Children.toArray(children);
  const hidden = rows.length > limit;
  const earlier = () => {
    setLimit(limit + PAGE);
    if (!hidden) onEarlier?.();
  };
  return (
    <View style={styles.fill}>
      <ScrollView
        ref={follow.ref}
        {...follow.events}
        scrollEventThrottle={32}
        maintainVisibleContentPosition={{ minIndexForVisible: 1 }}
        keyboardShouldPersistTaps="handled"
        contentContainerStyle={local.list}
      >
        {(hidden || onEarlier) && (
          <View key="earlier" style={local.earlier}>
            <Earlier state={hidden ? undefined : loads} onPress={earlier} />
          </View>
        )}
        {rows.slice(-limit)}
      </ScrollView>
      {follow.away && (
        <View style={local.toEnd}>
          <Press label={t.chat.toEnd} onPress={() => follow.toEnd(true)}>
            <View style={[local.toEndButton, { backgroundColor: c.card, boxShadow: c.cardShadow }]}>
              <Icon name="down" size={20} color={c.inkSoft} />
            </View>
          </Press>
        </View>
      )}
    </View>
  );
}

/** A screen with a `Composer` at its end; makes room for the keyboard and puts it away when something covers the screen. */
export function ThreadPage({ active, children }: { active: boolean; children: ReactNode }): ReactNode {
  const c = useTheme();
  const insets = useSafeAreaInsets();
  useEffect(() => {
    if (!active) Keyboard.dismiss();
  }, [active]);
  return (
    <KeyboardAvoidingView
      behavior="padding"
      enabled={active}
      style={[styles.fill, { backgroundColor: c.shell, paddingTop: insets.top }]}
    >
      {children}
    </KeyboardAvoidingView>
  );
}

const local = StyleSheet.create({
  list: { paddingHorizontal: 16, paddingVertical: 12, gap: 20, width: "100%", maxWidth: 720, alignSelf: "center" },
  earlier: { flexDirection: "row", alignItems: "center", gap: 12, minHeight: 32 },
  toEnd: { position: "absolute", right: 16, bottom: 6 },
  toEndButton: { width: 40, height: 40, borderRadius: 20, alignItems: "center", justifyContent: "center" },
});
