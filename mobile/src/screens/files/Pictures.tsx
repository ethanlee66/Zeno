import { useEffect, useRef, useState, type ReactNode } from "react";
import {
  ActivityIndicator,
  BackHandler,
  Image,
  StyleSheet,
  View,
  useWindowDimensions,
  type ImageStyle,
  type StyleProp,
  type ViewStyle,
} from "react-native";
import {
  GestureDetector,
  usePanGesture,
  usePinchGesture,
  useSimultaneousGestures,
  useTapGesture,
} from "react-native-gesture-handler";
import Animated, { useAnimatedStyle, useSharedValue, withSpring, withTiming } from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { scheduleOnRN } from "react-native-worklets";
import link from "../../../modules/zeno-link/src/ZenoLink";
import { t } from "../../i18n";
import { Icon, Spinner } from "../../Icons";
import { attachmentPath, type Attachment } from "../../logic/files.ts";
import { fileName } from "../../logic/inline.ts";
import { imageName, type LineImage, type ReplyImages } from "../../logic/replyImages.ts";
import { SETTLE } from "../../motion";
import { Lift } from "../../Sheet";
import { useTheme } from "../../theme";
import { Press, Txt, styles } from "../../ui";
import { useFile } from "./useFile";

const PAPER = "#ffffff";

function RoundButton({ icon, label, onPress }: { icon: "close" | "open"; label: string; onPress: () => void }) {
  return (
    <Press onPress={onPress} label={label}>
      <View style={local.round}>
        <Icon name={icon} size={22} color={PAPER} />
      </View>
    </Press>
  );
}

const MOST = 5;
const TWICE = 2.5;
/** Pulled down this far, or this fast, it closes. */
const FAR = 120;
const FAST = 900;

/** One picture on the whole screen: pinch or tap twice to look closer, pull down to close. */
function Viewer({ uri, name, onClose }: { uri: string; name: string; onClose: () => void }) {
  const insets = useSafeAreaInsets();
  const { width, height } = useWindowDimensions();
  const [noApp, setNoApp] = useState(false);
  const open = () =>
    void link.openFile(uri, name).then(
      (isTaken) => setNoApp(!isTaken),
      () => setNoApp(true),
    );
  const latest = useRef(onClose);
  useEffect(() => {
    latest.current = onClose;
  });
  const shown = useSharedValue(0);
  const scale = useSharedValue(1);
  const x = useSharedValue(0);
  const y = useSharedValue(0);
  const start = useSharedValue({ scale: 1, x: 0, y: 0 });
  const close = () => {
    shown.value = withTiming(0, { duration: 180 }, () => scheduleOnRN(leave));
  };
  const leave = () => latest.current();
  useEffect(() => {
    shown.value = withTiming(1, { duration: 200 });
    const sub = BackHandler.addEventListener("hardwareBackPress", () => {
      close();
      return true;
    });
    return () => sub.remove();
  }, []);

  const hold = () => {
    "worklet";
    start.value = { scale: scale.value, x: x.value, y: y.value };
  };
  /** Back inside its limits: never smaller than the screen, never pulled off it. */
  const settle = () => {
    "worklet";
    const to = Math.min(MOST, Math.max(1, scale.value));
    const [mostX, mostY] = [((to - 1) * width) / 2, ((to - 1) * height) / 2];
    scale.value = withSpring(to, SETTLE);
    x.value = withSpring(Math.min(mostX, Math.max(-mostX, x.value)), SETTLE);
    y.value = withSpring(Math.min(mostY, Math.max(-mostY, y.value)), SETTLE);
  };
  const pinch = usePinchGesture({
    onActivate: hold,
    onUpdate: (e) => {
      "worklet";
      const next = Math.min(MOST * 1.3, Math.max(0.7, start.value.scale * e.scale));
      const grown = next / start.value.scale;
      // What lies between the fingers stays there.
      x.value = (e.focalX - width / 2) * (1 - grown) + start.value.x * grown;
      y.value = (e.focalY - height / 2) * (1 - grown) + start.value.y * grown;
      scale.value = next;
    },
    onDeactivate: settle,
  });
  const pull = usePanGesture({
    maxPointers: 1,
    onActivate: hold,
    onUpdate: (e) => {
      "worklet";
      const near = scale.value > 1.01;
      x.value = start.value.x + e.translationX * (near ? 1 : 0.4);
      y.value = start.value.y + e.translationY;
    },
    onDeactivate: (e) => {
      "worklet";
      if (scale.value <= 1.01 && (y.value > FAR || e.velocityY > FAST)) {
        y.value = withTiming(height, { duration: 220 });
        shown.value = withTiming(0, { duration: 220 }, () => scheduleOnRN(leave));
        return;
      }
      settle();
    },
  });
  const twice = useTapGesture({
    numberOfTaps: 2,
    onActivate: (e) => {
      "worklet";
      const to = scale.value > 1.01 ? 1 : TWICE;
      scale.value = withSpring(to, SETTLE);
      x.value = withSpring(to === 1 ? 0 : (e.x - width / 2) * (1 - to), SETTLE);
      y.value = withSpring(to === 1 ? 0 : (e.y - height / 2) * (1 - to), SETTLE);
    },
  });
  const all = useSimultaneousGestures(pinch, pull, twice);

  const stage = useAnimatedStyle(() => {
    const pulled = scale.value <= 1.01 ? Math.abs(y.value) / height : 0;
    return { opacity: shown.value * Math.max(0.2, 1 - pulled * 1.6) };
  });
  const place = useAnimatedStyle(() => {
    const pulled = scale.value <= 1.01 ? Math.min(0.25, Math.abs(y.value) / height / 2) : 0;
    return {
      opacity: shown.value,
      transform: [
        { translateX: x.value },
        { translateY: y.value },
        { scale: scale.value * (1 - pulled) * (0.94 + shown.value * 0.06) },
      ],
    };
  });
  return (
    <Lift>
      <Animated.View style={[StyleSheet.absoluteFill, local.stage, stage]} />
      <GestureDetector gesture={all}>
        <View style={StyleSheet.absoluteFill} collapsable={false} accessibilityViewIsModal>
          <Animated.Image
            source={{ uri }}
            resizeMode="contain"
            accessibilityLabel={t.files.image(name)}
            style={[local.full, place]}
          />
        </View>
      </GestureDetector>
      <View style={[local.bar, { top: insets.top + 4 }]} pointerEvents="box-none">
        <RoundButton icon="close" label={t.common.back} onPress={close} />
        <RoundButton icon="open" label={t.files.openElsewhere} onPress={open} />
      </View>
      {noApp && (
        <View style={[local.notice, { bottom: insets.bottom + 20 }]}>
          <Txt style={local.white}>{t.files.noApp}</Txt>
        </View>
      )}
    </Lift>
  );
}

/** `size`: of its box, in every state. `label`: what it shows, if it is known by more than its name. */
function Picture({
  name,
  label = t.files.image(name),
  path,
  size,
  failure,
  onRatio,
}: {
  name: string;
  label?: string;
  path: string | null;
  size: StyleProp<ViewStyle>;
  /** Said when it can't be read. */
  failure?: string;
  /** Width by height, once the picture is there. */
  onRatio?: (ratio: number) => void;
}) {
  const c = useTheme();
  const file = useFile(path);
  const [open, setOpen] = useState(false);
  // The line keeps a white screenshot apart from the page.
  const box = [local.thumb, local.edged, size, { backgroundColor: c.pill, borderColor: c.line }];
  if (file.failed) {
    return (
      <Press onPress={file.retry} label={`${label}, ${failure ?? t.files.loadFailed}, ${t.common.retry}`}>
        <View style={box}>
          {failure ? (
            <Txt size="small" tone="inkMuted" style={local.center}>
              {failure}
            </Txt>
          ) : (
            <Icon name="warn" size={20} color={c.inkMuted} />
          )}
          <Txt size="small" tone="brandInk" medium>
            {t.common.retry}
          </Txt>
        </View>
      </Press>
    );
  }
  if (!file.uri) {
    return (
      <View style={box} accessibilityLabel={label}>
        <Spinner size={16} />
      </View>
    );
  }
  return (
    <>
      <Press onPress={() => setOpen(true)} label={label}>
        <Image
          source={{ uri: file.uri }}
          resizeMethod="resize"
          onError={file.lost}
          onLoad={({ nativeEvent: { source } }) => {
            if (source.width > 0 && source.height > 0) onRatio?.(source.width / source.height);
          }}
          style={box as StyleProp<ImageStyle>}
        />
      </Press>
      {open && <Viewer uri={file.uri} name={name} onClose={() => setOpen(false)} />}
    </>
  );
}

/** The pictures of a message. */
export function Pictures({ images, session }: { images: Attachment[]; session: string }): ReactNode {
  const edge = images.length === 1 ? 200 : 112;
  return (
    <View style={local.wrap}>
      {images.map((image) => (
        <Picture key={image.id} name={image.name} path={attachmentPath(session, image)} size={{ width: edge, height: edge }} />
      ))}
    </View>
  );
}

/** Of several pictures, and of one whose own shape is not known yet. */
const RATIO = 1.6;
const HIGHEST = 420;
/** A very long page is cropped rather than shown as a thin strip. */
const NARROWEST = 0.3;
/** Shapes seen so far, by path: opened again, a reply has its height from the start. */
const ratios = new Map<string, number>();

function ReplyPicture({ image, stored, alone }: { image: LineImage; stored: ReplyImages; alone: boolean }) {
  const c = useTheme();
  const entry = stored.list.find((i) => i.src === image.src);
  const path = attachmentPath(stored.session, { id: entry?.id ?? null });
  const known = path ? ratios.get(path) : undefined;
  const [measured, setMeasured] = useState(known);
  const ratio = alone ? Math.max(NARROWEST, known ?? measured ?? RATIO) : RATIO;
  const size = [local.whole, { aspectRatio: ratio }];
  const look = { backgroundColor: c.pill, borderColor: c.line };
  const label = t.files.image(imageName(image));
  let box: ReactNode;
  if (path) {
    // The phone reports the size it was drawn from, which differs a little each time: the first one counts.
    const onRatio = (next: number) => {
      const first = ratios.get(path) ?? next;
      ratios.set(path, first);
      setMeasured(first);
    };
    box = <Picture name={fileName(image.src)} label={label} path={path} size={size} failure={t.files.gone} onRatio={onRatio} />;
  } else if (entry) {
    box = (
      <View style={[local.thumb, local.edged, alone ? local.gone : size, look]} accessible accessibilityLabel={`${label}, ${t.files.gone}`}>
        <Txt size="small" tone="inkMuted" style={local.center}>
          {t.files.gone}
        </Txt>
      </View>
    );
  } else {
    box = <View style={[local.thumb, local.edged, size, look]} accessible accessibilityLabel={label} />;
  }
  const caption = image.alt.replace(/\*\*|`/g, "").trim();
  return (
    <View style={[local.figure, !alone && styles.fill]}>
      {/* The limit is on a view around the box: a height limit on the box itself would break its ratio. */}
      <View style={[local.whole, alone && { maxWidth: HIGHEST * ratio }]}>{box}</View>
      {caption !== "" && (
        <Txt size="small" tone="inkMuted">
          {caption}
        </Txt>
      )}
    </View>
  );
}

/** Pictures in the text of a reply: one as wide as the text, several in rows of two. */
export function ReplyPictures({ images, stored }: { images: LineImage[]; stored: ReplyImages }): ReactNode {
  const [first] = images;
  if (first && images.length === 1) return <ReplyPicture key={first.src} image={first} stored={stored} alone />;
  const rows = images.flatMap((_, i) => (i % 2 ? [] : [images.slice(i, i + 2)]));
  return (
    <View style={local.rows}>
      {rows.map((row, i) => (
        <View key={i} style={local.row}>
          {row.map((image, n) => (
            <ReplyPicture key={`${n} ${image.src}`} image={image} stored={stored} alone={false} />
          ))}
          {row.length === 1 && <View style={styles.fill} />}
        </View>
      ))}
    </View>
  );
}

/** A small picture in the input; `uri` null: it is on the computer. */
export function Thumb({
  uri,
  path,
  busy,
  failed,
}: {
  uri: string | null;
  path: string | null;
  busy: boolean;
  failed: boolean;
}): ReactNode {
  const c = useTheme();
  const file = useFile(uri ? null : path);
  const shown = uri ?? file.uri;
  return (
    <View style={[local.thumb, local.small, { backgroundColor: c.pill }]}>
      {shown && <Image source={{ uri: shown }} resizeMethod="resize" style={StyleSheet.absoluteFill} />}
      {(busy || failed) && <View style={[StyleSheet.absoluteFill, local.dim]} />}
      {busy && <ActivityIndicator size="small" color={PAPER} />}
      {failed && <Icon name="warn" size={20} color={PAPER} />}
    </View>
  );
}

const local = StyleSheet.create({
  wrap: { flexDirection: "row", flexWrap: "wrap", justifyContent: "flex-end", gap: 6 },
  thumb: {
    borderRadius: 16,
    borderCurve: "continuous",
    overflow: "hidden",
    alignItems: "center",
    justifyContent: "center",
    gap: 4,
  },
  edged: { borderWidth: 1 },
  whole: { width: "100%" },
  gone: { width: "100%", minHeight: 72 },
  figure: { gap: 4 },
  rows: { gap: 8 },
  row: { flexDirection: "row", gap: 8 },
  center: { textAlign: "center", paddingHorizontal: 8 },
  small: { width: 60, height: 60 },
  dim: { backgroundColor: "rgba(0, 0, 0, 0.45)" },
  stage: { backgroundColor: "#000000" },
  full: { width: "100%", height: "100%" },
  bar: { position: "absolute", left: 8, right: 8, flexDirection: "row", justifyContent: "space-between" },
  round: {
    width: 48,
    height: 48,
    borderRadius: 24,
    alignItems: "center",
    justifyContent: "center",
    backgroundColor: "rgba(0, 0, 0, 0.4)",
  },
  notice: { position: "absolute", left: 20, right: 20, alignItems: "center" },
  white: { color: PAPER },
});
