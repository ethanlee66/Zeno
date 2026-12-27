import { useKeepAwake } from "expo-keep-awake";
import { useRef, useState, type ReactNode } from "react";
import { ActivityIndicator, Linking, StyleSheet, View, type GestureResponderEvent } from "react-native";
import { useNow } from "../hooks";
import { t } from "../i18n";
import { Icon, Spinner } from "../Icons";
import { clock } from "../logic/time.ts";
import { useTheme } from "../theme";
import { Dot, Link, Note, Txt, styles } from "../ui";
import type { Dictation, DictationState } from "./dictation.ts";
import { words } from "./text";

/** Letting go further away than this drops the recording. */
const AWAY = 60;

/** Hold to speak, or tap to start and tap again to stop. */
export function MicButton({ dictation, state, disabled }: {
  dictation: Dictation;
  state: DictationState;
  disabled: boolean;
}): ReactNode {
  const c = useTheme();
  const w = words();
  const [pressed, setPressed] = useState(false);
  const from = useRef({ x: 0, y: 0 });
  const isOn = state.phase === "starting" || state.phase === "recording";
  const isBusy = state.phase === "reading";
  const isOff = !isOn && (disabled || state.phase !== "idle");
  const release = (e: GestureResponderEvent) => {
    setPressed(false);
    dictation.release(e.nativeEvent.timestamp);
  };
  // The colour of the input, not "transparent": Android forgets the round corners when a colour replaces that.
  let look: { bg: string; ink: string } = { bg: pressed ? c.held : c.float, ink: isOff ? c.inkMuted : c.inkSoft };
  if (state.away) look = { bg: c.dangerTint, ink: c.danger };
  else if (isOn) look = { bg: c.brandTint, ink: c.brandInk };
  return (
    <View
      accessible
      accessibilityRole="button"
      accessibilityLabel={isOn ? w.finish : w.start}
      accessibilityHint={isOn ? undefined : w.startHint}
      accessibilityState={{ disabled: isOff, busy: isBusy }}
      accessibilityActions={[{ name: "activate" }]}
      onAccessibilityAction={() => {
        if (!isOff) dictation.toggle();
      }}
      hitSlop={{ top: 5, bottom: 5 }}
      onStartShouldSetResponder={() => !isOff}
      onResponderGrant={(e) => {
        from.current = { x: e.nativeEvent.pageX, y: e.nativeEvent.pageY };
        setPressed(true);
        dictation.press(e.nativeEvent.timestamp);
      }}
      onResponderMove={({ nativeEvent: { pageX, pageY } }) =>
        dictation.move(Math.hypot(pageX - from.current.x, pageY - from.current.y) > AWAY)
      }
      onResponderRelease={release}
      onResponderTerminationRequest={() => false}
      onResponderTerminate={() => {
        // Taken over by the system, e.g. for a call: not the owner letting go, but nothing said may get lost.
        setPressed(false);
        dictation.hide();
      }}
      style={local.area}
    >
      <View style={[local.button, { backgroundColor: look.bg }]}>
        {isBusy ? (
          <ActivityIndicator size="small" color={c.inkMuted} />
        ) : (
          <Icon name={state.away ? "close" : "mic"} size={22} color={look.ink} />
        )}
      </View>
    </View>
  );
}

function Recording({ dictation, state }: { dictation: Dictation; state: DictationState }) {
  const c = useTheme();
  const w = words();
  const now = useNow(250);
  // The screen turning off would end the recording.
  useKeepAwake();
  return (
    <View style={[styles.line, styles.inset]}>
      <Dot color={state.away ? c.danger : c.brand} />
      <Txt size="small" tone={state.away ? "danger" : "inkSoft"}>
        {state.away ? w.letGo : w.recording}
      </Txt>
      <Txt size="small" tone="inkMuted" style={[styles.digits, styles.shrink]}>
        {clock(Math.max(0, Math.floor((now - state.since) / 1000)))}
      </Txt>
      <Link label={t.common.cancel} onPress={() => dictation.cancel()} />
    </View>
  );
}

/** Above the input: what the microphone is doing, and what came of it. */
export function Strip({ dictation, state }: { dictation: Dictation; state: DictationState }): ReactNode {
  const w = words();
  const { phase, hint, detail } = state;
  if (phase === "recording") return <Recording dictation={dictation} state={state} />;
  if (phase === "reading") {
    return (
      <View accessibilityLiveRegion="polite" style={[styles.line, styles.inset]}>
        <Spinner size={16} />
        <Txt size="small" tone="inkSoft" style={styles.shrink}>
          {w.reading}
        </Txt>
        <Link label={t.common.cancel} onPress={() => dictation.cancel()} />
      </View>
    );
  }
  if (phase === "failed") {
    return (
      <Note
        tone="amber"
        action={
          <View style={local.actions}>
            <Link label={t.common.retry} onPress={() => dictation.retry()} />
            <Link label={w.discard} onPress={() => dictation.cancel()} />
          </View>
        }
      >
        {detail ? `${w.failed}\n${detail}` : w.failed}
      </Note>
    );
  }
  if (!hint) return null;
  const isDenied = hint === "denied";
  return (
    <Note
      tone={isDenied || hint === "noMicrophone" ? "amber" : "plain"}
      action={isDenied && <Link label={w.allow} onPress={() => void Linking.openSettings()} />}
    >
      {w.hint[hint]}
    </Note>
  );
}

const local = StyleSheet.create({
  /** As wide as a finger needs; what is drawn is as large as its neighbours. */
  area: { width: 48, height: 38, alignItems: "center", justifyContent: "center" },
  button: { width: 38, height: 38, borderRadius: 19, alignItems: "center", justifyContent: "center" },
  actions: { flexDirection: "row", gap: 16 },
});
