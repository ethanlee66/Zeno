import { useRef, type ReactNode } from "react";
import { ActivityIndicator, StyleSheet, TextInput, View } from "react-native";
import Animated, { FadeIn, ZoomIn } from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { t } from "../../i18n";
import { Icon } from "../../Icons";
import { useTheme } from "../../theme";
import { Press, Txt, styles } from "../../ui";
import { useVoice } from "../../voice/useVoice";

const STOP_AFTER_MS = 800;

/** The input with its one button: stop while something runs and nothing is typed, otherwise send. */
export function Composer({
  text,
  onText,
  placeholder,
  running,
  stopping,
  sending,
  ready,
  held,
  onSend,
  onStop,
  blocked,
  left,
  model,
  inside,
  action,
  children,
}: {
  text: string;
  onText: (text: string) => void;
  placeholder: string;
  running: boolean;
  stopping?: boolean;
  /** On its way; the input waits. */
  sending?: boolean;
  /** There is something to send besides the text. */
  ready?: boolean;
  /** Something, e.g. a file, is not ready to go out yet. */
  held?: boolean;
  onSend: () => void;
  /** Without it a running task can't be stopped here. */
  onStop?: () => void;
  /** Why nothing can be sent; takes the place of the input. */
  blocked?: string | null;
  /** In front of the text, e.g. a button that adds files. */
  left?: ReactNode;
  /** Who answers. With it the buttons stand below the text, which then has the whole width. */
  model?: ReactNode;
  /** Above the text, inside the same frame. */
  inside?: ReactNode;
  /** On the button in place of its arrow, when sending does more than sending the text. */
  action?: string;
  /** Above the input: notices and what waits. */
  children?: ReactNode;
}): ReactNode {
  const c = useTheme();
  const insets = useSafeAreaInsets();
  const filled = Boolean(text.trim()) || ready === true;
  const stops = running && !filled && onStop !== undefined;
  const idle = !stops && (!filled || held === true);
  const busy = (stops && stopping === true) || sending === true;
  // A second tap on "send" lands on "stop", which has just taken its place.
  const sentAt = useRef(0);
  const send = () => {
    sentAt.current = Date.now();
    onSend();
  };
  const stop = () => {
    if (Date.now() - sentAt.current > STOP_AFTER_MS) onStop?.();
  };
  const voice = useVoice({ text, onText, off: Boolean(blocked), wait: sending === true });
  const face = idle ? c.well : c.brand;
  let sign = "send";
  if (busy) sign = "busy";
  else if (stops) sign = "stop";
  const input = (
    <TextInput
      value={text}
      onChangeText={onText}
      editable={!sending}
      placeholder={placeholder}
      placeholderTextColor={c.inkMuted}
      selectionColor={c.brand}
      cursorColor={c.brand}
      multiline
      style={[local.input, { color: c.ink }]}
    />
  );
  return (
    <View style={[local.outer, { paddingBottom: insets.bottom + 6 }]}>
      {children}
      {voice.strip}
      {blocked ? (
        <Txt tone="inkMuted" style={styles.centerText}>
          {blocked}
        </Txt>
      ) : (
        <View style={[local.box, { backgroundColor: c.float, borderColor: c.floatLine, boxShadow: c.floatShadow }]}>
          {inside}
          {model !== undefined && <View style={local.above}>{input}</View>}
          <View style={[local.line, !left && model === undefined && local.lineAlone]}>
            {left}
            {model === undefined ? input : <View style={[local.model, !left && local.modelAlone]}>{model}</View>}
            {voice.button}
            <Press
              label={stops ? t.chat.stop : (action ?? t.chat.send)}
              onPress={stops ? stop : send}
              disabled={idle}
              busy={busy}
            >
              {(pressed) => (
                <View style={[local.button, action && !stops && local.wide, { backgroundColor: pressed ? c.brandPressed : face }]}>
                  <Animated.View key={sign} entering={sign === "send" ? FadeIn.duration(120) : ZoomIn.duration(160)}>
                    {busy && <ActivityIndicator size="small" color={c.onBrand} />}
                    {!busy && stops && <View style={[local.stop, { backgroundColor: c.onBrand }]} />}
                    {!busy && !stops && action && (
                      <Txt size="small" bold style={{ color: idle ? c.inkMuted : c.onBrand }}>
                        {action}
                      </Txt>
                    )}
                    {!busy && !stops && !action && <Icon name="send" size={21} color={idle ? c.inkMuted : c.onBrand} />}
                  </Animated.View>
                </View>
              )}
            </Press>
          </View>
        </View>
      )}
    </View>
  );
}

const local = StyleSheet.create({
  outer: { paddingHorizontal: 12, paddingTop: 10, gap: 8 },
  box: { borderRadius: 24, borderWidth: StyleSheet.hairlineWidth, padding: 5 },
  line: { flexDirection: "row", alignItems: "flex-end" },
  lineAlone: { paddingLeft: 12 },
  above: { flexDirection: "row", paddingHorizontal: 11 },
  model: { flex: 1, flexDirection: "row", minHeight: 38, alignItems: "center" },
  /** Under the first letter of the text. */
  modelAlone: { paddingLeft: 5 },
  input: { flex: 1, minHeight: 38, maxHeight: 150, paddingVertical: 7, fontSize: 16, lineHeight: 23 },
  button: { width: 38, height: 38, borderRadius: 19, alignItems: "center", justifyContent: "center" },
  wide: { width: "auto", minWidth: 38, paddingHorizontal: 14 },
  stop: { width: 13, height: 13, borderRadius: 3.5 },
});
