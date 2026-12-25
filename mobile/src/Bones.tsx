import { useEffect, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import Animated, { useAnimatedStyle, useSharedValue, withDelay, withRepeat, withTiming } from "react-native-reanimated";
import { t } from "./i18n";
import { useTheme } from "./theme";
import { styles } from "./ui";

/** A quick answer never shows them. */
const DELAY_MS = 220;

/** The outline of what is about to load. `bare`: lines of text instead of cards. */
export function Bones({ rows, bare }: { rows: number; bare?: boolean }): ReactNode {
  const c = useTheme();
  const shown = useSharedValue(0);
  useEffect(() => {
    shown.value = withDelay(DELAY_MS, withRepeat(withTiming(1, { duration: 760 }), -1, true));
  }, [shown]);
  const look = useAnimatedStyle(() => ({ opacity: shown.value * 0.75 }));
  const bone = (width: number, height: number) => (
    <View style={{ width: `${width}%`, height, borderRadius: height / 2, backgroundColor: c.well }} />
  );
  return (
    <Animated.View style={[styles.stack, look]} accessibilityLabel={t.common.loading} accessibilityLiveRegion="polite">
      {Array.from({ length: rows }, (_, i) => (
        <View key={i} style={bare ? local.bare : [styles.card, local.card, { backgroundColor: c.card }]}>
          {bone(bare ? 92 : 62 - i * 8, 14)}
          {bone(bare ? 70 - i * 12 : 34, bare ? 14 : 10)}
        </View>
      ))}
    </Animated.View>
  );
}

const local = StyleSheet.create({
  card: { minHeight: 58, paddingHorizontal: 14, paddingVertical: 12, gap: 9, justifyContent: "center" },
  bare: { gap: 11, paddingHorizontal: 4, paddingVertical: 6 },
});
