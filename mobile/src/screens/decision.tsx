import { useEffect, useRef, useState, type ReactNode } from "react";
import { ActivityIndicator, Animated, Easing, StyleSheet, View } from "react-native";
import native from "../../modules/zeno-link/src/ZenoLink";
import { authenticate } from "../auth";
import { useMounted } from "../hooks";
import { t } from "../i18n";
import type { Outcome, Reply, Verdict } from "../logic/results.ts";
import { Mark } from "../Mark";
import { EASE, isReduced } from "../motion";
import type { Desk, Route } from "../nav";
import { useTheme } from "../theme";
import { Button, Link, Note, Screen, Txt, styles } from "../ui";

export interface Decide {
  busy: string | null;
  verdict: Verdict | null;
  needsLock: boolean;
  /** `sending`: confirmed and on its way. `done`: it worked, shown for a moment before the actions leave. */
  stage: "idle" | "sending" | "done";
  /** No answer arrived and the item was not loaded again since: nothing may be sent until it was. */
  checking: boolean;
  run: (
    action: string,
    confirm: string | null,
    send: () => Promise<Reply>,
    read: (r: Reply) => Verdict,
  ) => void;
  clear: () => void;
}
const WORKED: readonly Outcome[] = ["started", "allowed"];
const DECLINED: readonly Outcome[] = ["rejected", "denied"];
/** Needs no attention, even while the item still waits. */
const CALM: readonly Outcome[] = ["started", "rejected", "starting"];
/** A quick answer still leaves time to see what is happening; the task has started by then either way. */
const SENDING_MS = 700;
const DONE_MS = 1100;
const pause = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));

function hapticFor(outcome: Outcome): "tick" | "success" | "failure" {
  if (WORKED.includes(outcome)) return "success";
  return DECLINED.includes(outcome) ? "tick" : "failure";
}

/** Sends one decision at a time, after the fingerprint when `confirm` is set, and never repeats one by itself.
 *  A declined item needs no further look: its screen closes. */
export function useDecide(desk: Desk, route: Route): Decide {
  const [busy, setBusy] = useState<string | null>(null);
  const [result, setResult] = useState<{ verdict: Verdict; at: number } | null>(null);
  const [needsLock, setNeedsLock] = useState(false);
  const [stage, setStage] = useState<Decide["stage"]>("idle");
  const running = useRef(false);
  const mounted = useMounted();
  const run: Decide["run"] = (action, confirm, send, read) => {
    if (running.current) return;
    running.current = true;
    setBusy(action);
    setNeedsLock(false);
    void (async () => {
      let next: Decide["stage"] = "idle";
      try {
        const auth = confirm === null ? "ok" : await authenticate(confirm);
        if (!mounted.current) return;
        if (auth !== "ok") {
          setNeedsLock(auth === "no_lock");
          return;
        }
        setResult(null);
        if (confirm !== null) {
          native.haptic("tick");
          setStage("sending");
        }
        const [reply] = await Promise.all([send(), confirm === null ? null : pause(SENDING_MS)]);
        const verdict = read(reply);
        if (!mounted.current) return;
        setResult({ verdict, at: Date.now() });
        desk.inbox.apply(verdict);
        if (WORKED.includes(verdict.outcome)) next = "done";
        native.haptic(hapticFor(verdict.outcome));
        if (DECLINED.includes(verdict.outcome)) desk.nav.close(route);
      } finally {
        running.current = false;
        if (mounted.current) {
          setBusy(null);
          setStage(next);
        }
      }
    })();
  };
  useEffect(() => {
    if (stage !== "done") return;
    const timer = setTimeout(() => setStage("idle"), DONE_MS);
    return () => clearTimeout(timer);
  }, [stage]);
  const checking = result?.verdict.outcome === "unknown" && (desk.inbox.data?.startedAt ?? 0) <= result.at;
  return {
    busy,
    verdict: result?.verdict ?? null,
    needsLock,
    checking,
    stage,
    run,
    clear: () => setResult(null),
  };
}

/** What the last decision led to, when the item's own state does not already say it. */
export function VerdictNote({
  decide,
  waiting,
  desk,
}: {
  decide: Decide;
  waiting: boolean;
  desk: Desk;
}): ReactNode {
  if (decide.needsLock) return <Note tone="amber">{t.lock.needed}</Note>;
  const outcome = decide.verdict?.outcome;
  const reason = decide.verdict?.reason;
  if (!outcome) return null;
  if (outcome === "unknown") {
    if (decide.checking) {
      return (
        <Note tone="amber" action={<Link label={t.common.retry} onPress={() => void desk.inbox.reload()} />}>
          {t.outcome.unknown}
        </Note>
      );
    }
    return waiting ? <Note tone="amber">{t.stillWaiting}</Note> : null;
  }
  if (!waiting) return null;
  return (
    <Note tone={CALM.includes(outcome) ? "plain" : "amber"}>
      {reason ? `${t.outcome[outcome]}\n${reason}` : t.outcome[outcome]}
    </Note>
  );
}

/** What the big button does now. Without one only declining is possible. */
export interface Primary {
  label: string;
  onPress: () => void;
  soft?: boolean;
  blocked?: boolean;
}

/** What a screen reader says while Zeno's mark stands in for the actions. */
function stageLabel({ stage, verdict }: Decide): string | undefined {
  if (stage === "sending") return t.outcome.starting;
  if (stage === "done" && verdict) return t.outcome[verdict.outcome];
  return undefined;
}

/** The two actions; once confirmed they draw together into Zeno's mark, which works and then smiles. */
export function DecideBar({
  decide,
  hint,
  reject,
  primary,
  onReject,
}: {
  decide: Decide;
  hint?: string | null;
  reject: string;
  primary?: Primary;
  onReject: () => void;
}): ReactNode {
  const held = decide.busy !== null;
  const away = decide.stage !== "idle";
  const shift = useRef(new Animated.Value(away ? 1 : 0)).current;
  useEffect(() => {
    Animated.timing(shift, {
      toValue: away ? 1 : 0,
      duration: isReduced() ? 0 : 340,
      easing: away ? EASE : Easing.out(Easing.quad),
      useNativeDriver: true,
    }).start();
  }, [away, shift]);
  const between = (from: number, to: number) =>
    shift.interpolate({ inputRange: [0, 1], outputRange: [from, to] });
  const fade = shift.interpolate({ inputRange: [0, 0.6, 1], outputRange: [1, 0, 0] });
  return (
    <>
      {hint && !away && (
        <Txt size="small" tone="inkMuted" style={styles.centerText}>
          {hint}
        </Txt>
      )}
      <View accessibilityLiveRegion="polite" accessibilityLabel={stageLabel(decide)} accessible={away}>
        <View style={[styles.line, local.actions]} pointerEvents={away ? "none" : "auto"}>
          <Animated.View
            style={{
              flex: 1,
              opacity: fade,
              transform: [{ translateX: between(0, 70) }, { scale: between(1, 0.7) }],
            }}
          >
            <Button
              label={reject}
              busy={decide.busy === "reject" || decide.busy === "deny"}
              held={held}
              disabled={decide.checking}
              onPress={onReject}
            />
          </Animated.View>
          {primary && (
            <Animated.View
              style={{
                flex: 2,
                opacity: fade,
                transform: [{ translateX: between(0, -60) }, { scaleX: between(1, 0.26) }],
              }}
            >
              <Button
                kind={primary.soft ? "soft" : "primary"}
                label={primary.label}
                held={held}
                disabled={decide.checking || primary.blocked}
                onPress={primary.onPress}
              />
            </Animated.View>
          )}
        </View>
        <Animated.View
          pointerEvents="none"
          style={[
            StyleSheet.absoluteFill,
            local.mark,
            {
              opacity: shift,
              transform: [{ scale: between(0.5, 1) }],
            },
          ]}
        >
          {away && <Mark size={56} busy={decide.stage === "sending"} happy={decide.stage === "done"} />}
        </Animated.View>
      </View>
    </>
  );
}

/** Stands in for an item that is still loading, could not be loaded, or no longer exists. */
export function Placeholder({ desk, gone }: { desk: Desk; gone: string }): ReactNode {
  const c = useTheme();
  const { data, failed, reload } = desk.inbox;
  let content: ReactNode;
  if (failed) {
    content = (
      <Note tone="amber" action={<Link label={t.common.retry} onPress={() => void reload()} />}>
        {t.common.loadFailed}
      </Note>
    );
  } else if (data) {
    content = <Note>{gone}</Note>;
  } else {
    content = <ActivityIndicator color={c.brand} style={styles.loading} />;
  }
  return <Screen onBack={desk.nav.back}>{content}</Screen>;
}

const local = StyleSheet.create({
  actions: { gap: 10 },
  mark: { alignItems: "center", justifyContent: "center" },
});
