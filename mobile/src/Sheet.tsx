import {
  createContext,
  useContext,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
  type ReactNode,
} from "react";
import { BackHandler, Keyboard, Pressable, StyleSheet, View, useWindowDimensions } from "react-native";
import { GestureDetector, useNativeGesture, usePanGesture } from "react-native-gesture-handler";
import { useReanimatedKeyboardAnimation } from "react-native-keyboard-controller";
import Animated, {
  interpolate,
  useAnimatedScrollHandler,
  useAnimatedStyle,
  useSharedValue,
  withSpring,
} from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { scheduleOnRN } from "react-native-worklets";
import { useBackFollow } from "./back";
import { t } from "./i18n";
import { SETTLE } from "./motion";
import { useTheme } from "./theme";
import { Txt } from "./ui";

/** What lies above every screen, in the order it was opened. */
class Layers {
  private nodes: { id: string; node: ReactNode }[] = [];
  private readonly listeners = new Set<() => void>();
  readonly read = () => this.nodes;
  readonly subscribe = (l: () => void) => {
    this.listeners.add(l);
    return () => this.listeners.delete(l);
  };
  put(id: string, node: ReactNode): void {
    const known = this.nodes.some((n) => n.id === id);
    this.set(known ? this.nodes.map((n) => (n.id === id ? { id, node } : n)) : [...this.nodes, { id, node }]);
  }
  drop(id: string): void {
    this.set(this.nodes.filter((n) => n.id !== id));
  }
  private set(nodes: { id: string; node: ReactNode }[]): void {
    this.nodes = nodes;
    this.listeners.forEach((l) => l());
  }
}

const Above = createContext<Layers | null>(null);
function Shown({ layers }: { layers: Layers }) {
  const nodes = useSyncExternalStore(layers.subscribe, layers.read);
  return nodes.map(({ id, node }) => (
    <View key={id} style={StyleSheet.absoluteFill} pointerEvents="box-none">
      {node}
    </View>
  ));
}
export function SheetHost({ children }: { children: ReactNode }): ReactNode {
  const [layers] = useState(() => new Layers());
  return (
    <Above value={layers}>
      {children}
      <Shown layers={layers} />
    </Above>
  );
}
/** Draws its children above everything, wherever it stands itself. */
export function Lift({ children }: { children: ReactNode }): ReactNode {
  const layers = useContext(Above);
  const id = useId();
  useLayoutEffect(() => layers?.put(id, children));
  useLayoutEffect(() => () => layers?.drop(id), [layers, id]);
  return null;
}

const FAST = 700;
const TOP_GAP = 14;
const WIDEST = 640;

interface SheetProps {
  open: boolean;
  onClose: () => void;
  title?: string;
  right?: ReactNode;
  /** Takes the whole height, for something to read. */
  tall?: boolean;
  children: ReactNode;
}

function Panel({ open, onClose, onGone, title, right, tall, children }: SheetProps & { onGone: () => void }): ReactNode {
  const c = useTheme();
  const insets = useSafeAreaInsets();
  const { width: windowWidth, height: windowHeight } = useWindowDimensions();
  const side = Math.max(0, (windowWidth - WIDEST) / 2);
  const most = windowHeight - insets.top - TOP_GAP;
  /** 0 up, 1 out of sight. */
  const at = useSharedValue(1);
  const height = useSharedValue(windowHeight);
  const [measured, setMeasured] = useState(false);
  const latest = useRef({ onClose, onGone });
  useEffect(() => {
    latest.current = { onClose, onGone };
  });
  const close = () => latest.current.onClose();
  const leave = () => latest.current.onGone();
  useEffect(() => {
    if (!measured) return;
    if (!open) Keyboard.dismiss();
    at.value = withSpring(open ? 0 : 1, SETTLE, (finished) => {
      if (finished && !open) scheduleOnRN(leave);
    });
  }, [open, measured, at]);
  useEffect(() => {
    if (!open) return;
    const sub = BackHandler.addEventListener("hardwareBackPress", () => {
      close();
      return true;
    });
    return () => sub.remove();
  }, [open]);
  useBackFollow(open, {
    move: (progress) => {
      at.value = progress * 0.25;
    },
    cancel: () => {
      at.value = withSpring(0, SETTLE);
    },
  });

  const scrolled = useSharedValue(0);
  const onScroll = useAnimatedScrollHandler((e) => {
    scrolled.value = e.contentOffset.y;
  });
  /** Where the finger was when it took the sheet along; null while it scrolls what is inside. */
  const grip = useSharedValue<number | null>(null);
  const scroll = useNativeGesture({});
  const drag = usePanGesture({
    enabled: open,
    simultaneousWith: scroll,
    activeOffsetY: [-8, 8],
    failOffsetX: [-24, 24],
    onActivate: () => {
      "worklet";
      grip.value = null;
    },
    onUpdate: (e) => {
      "worklet";
      if (grip.value === null) {
        if (scrolled.value > 0 || e.changeY <= 0) return;
        grip.value = e.translationY;
      }
      at.value = Math.min(1, Math.max(0, (e.translationY - grip.value) / height.value));
    },
    onDeactivate: (e) => {
      "worklet";
      if (grip.value === null) return;
      const isLeaving = !e.canceled && (e.velocityY > FAST || (at.value > 0.35 && e.velocityY > -FAST));
      at.value = withSpring(isLeaving ? 1 : 0, { ...SETTLE, velocity: e.velocityY / height.value });
      if (isLeaving) scheduleOnRN(close);
    },
  });

  const { height: keyboard } = useReanimatedKeyboardAnimation();
  // Above a keyboard it gives up height, or its head would leave the screen.
  const place = useAnimatedStyle(() => ({
    maxHeight: most + keyboard.value,
    height: tall ? most + keyboard.value : undefined,
    transform: [{ translateY: at.value * height.value + keyboard.value }],
  }));
  // Its own room above the phone's bar gives way to the keyboard.
  const room = useAnimatedStyle(() => ({ height: Math.max(16, insets.bottom + 12 + keyboard.value) }));
  const shade = useAnimatedStyle(() => ({ opacity: interpolate(at.value, [0, 1], [1, 0], "clamp") }));
  return (
    <View style={StyleSheet.absoluteFill} accessibilityViewIsModal>
      <Animated.View style={[StyleSheet.absoluteFill, { backgroundColor: c.scrim }, shade]}>
        <Pressable accessibilityLabel={t.common.cancel} style={StyleSheet.absoluteFill} onPress={close} />
      </Animated.View>
      <Animated.View
        pointerEvents="box-none"
        onLayout={(e) => {
          height.value = e.nativeEvent.layout.height;
          setMeasured(true);
        }}
        style={[local.panel, { left: side, right: side }, place]}
      >
        <GestureDetector gesture={drag}>
          <View collapsable={false} style={[local.body, tall && local.fill, { backgroundColor: c.sheet, boxShadow: c.floatShadow }]}>
            <View style={local.grip}>
              <View style={[local.handle, { backgroundColor: c.strong }]} />
            </View>
            {(title || right) && (
              <View style={local.head}>
                <Txt size="heading" bold lines={1} style={local.title}>
                  {title ?? ""}
                </Txt>
                {right}
              </View>
            )}
            <GestureDetector gesture={scroll}>
              <Animated.ScrollView
                onScroll={onScroll}
                scrollEventThrottle={16}
                overScrollMode="never"
                keyboardShouldPersistTaps="handled"
                style={tall ? local.fill : local.shrink}
                contentContainerStyle={local.content}
              >
                {children}
                <Animated.View style={room} />
              </Animated.ScrollView>
            </GestureDetector>
          </View>
        </GestureDetector>
        {/* Below the edge: what shows while the sheet is pulled up a little too far. */}
        <View style={[local.tail, { backgroundColor: c.sheet }]} />
      </Animated.View>
    </View>
  );
}

/** Rises from the bottom, follows the finger down and stands on the keyboard. */
export function Sheet(props: SheetProps): ReactNode {
  const { open } = props;
  const [mounted, setMounted] = useState(open);
  const kept = useRef(props);
  if (open) kept.current = props;
  if (open && !mounted) setMounted(true);
  if (!mounted) return null;
  // While it leaves it shows what it had.
  const shown = open ? props : { ...kept.current, open: false, onClose: props.onClose };
  return (
    <Lift>
      <Panel {...shown} onGone={() => setMounted(false)} />
    </Lift>
  );
}

const local = StyleSheet.create({
  panel: { position: "absolute", bottom: 0 },
  body: { borderTopLeftRadius: 28, borderTopRightRadius: 28, borderCurve: "continuous", overflow: "hidden", flexShrink: 1 },
  fill: { flex: 1 },
  shrink: { flexGrow: 0, flexShrink: 1 },
  grip: { alignItems: "center", paddingTop: 8, paddingBottom: 6 },
  handle: { width: 36, height: 5, borderRadius: 3 },
  head: { flexDirection: "row", alignItems: "center", gap: 12, paddingHorizontal: 20, minHeight: 38 },
  title: { flex: 1 },
  content: { paddingHorizontal: 20, paddingTop: 4, gap: 14 },
  tail: { position: "absolute", left: 0, right: 0, top: "100%", height: 60 },
});
