import { useCallback, useEffect, useMemo, useState, type ReactNode } from "react";
import { Alert, StyleSheet, View } from "react-native";
import native, { type Delivery, type LinkState } from "../../modules/zeno-link/src/ZenoLink";
import { authenticate } from "../auth";
import { useForeground, useMounted } from "../hooks";
import { t } from "../i18n";
import { deliveryStats } from "../logic/deliveries.ts";
import { LOCK_AFTER, parseLockAfter, stamp, type LockAfter } from "../logic/time.ts";
import { Mark } from "../Mark";
import { Screen } from "../Screen";
import { Button, Card, Label, Link, Note, Row, Section, Txt, styles } from "../ui";
import { Checklist } from "./Setup";
import { Chip } from "./todos/WhenPicker";

/** After how long away the app asks who holds it. */
function AskAgain(): ReactNode {
  const [after, setAfter] = useState(() => parseLockAfter(native.getLockAfter()));
  const change = async (next: LockAfter) => {
    if (next === after || (await authenticate(t.lock.changePrompt)) !== "ok") return;
    native.rememberLockAfter(next);
    native.haptic("step");
    setAfter(next);
  };
  return (
    <Section label={t.lock.ask}>
      <View style={local.after}>
        {LOCK_AFTER.map((v) => (
          <Chip key={v} label={t.lock.after[v]} selected={v === after} onPress={() => void change(v)} />
        ))}
      </View>
      <Txt size="small" tone="inkMuted">
        {t.lock.always}
      </Txt>
    </Section>
  );
}

export function StatusScreen({ link, onBack }: { link: LinkState; onBack: () => void }): ReactNode {
  const mounted = useMounted();
  const online = link.connection === "online";
  const [deliveries, setDeliveries] = useState<Delivery[]>([]);
  const [serving, setServing] = useState(() => native.getHealth().serviceRunning);
  const refresh = useCallback(() => {
    setServing(native.getHealth().serviceRunning);
    native.getDeliveries().then(
      (d) => {
        if (mounted.current) setDeliveries(d);
      },
      () => {},
    );
  }, [mounted]);
  useEffect(() => {
    refresh();
    const sub = native.addListener("attention", refresh);
    return () => sub.remove();
  }, [refresh]);
  useForeground(refresh);
  const stats = useMemo(() => deliveryStats(deliveries), [deliveries]);
  const unpair = () =>
    Alert.alert(t.status.unpairTitle, t.status.unpairText, [
      { text: t.common.cancel, style: "cancel" },
      { text: t.status.unpair, style: "destructive", onPress: () => void native.unpair().catch(() => {}) },
    ]);
  const number = (label: string, value: string) => (
    <View style={styles.fill}>
      <Txt size="heading" bold style={styles.digits}>
        {value}
      </Txt>
      <Txt size="small" tone="inkMuted">
        {label}
      </Txt>
    </View>
  );
  return (
    <Screen title={t.status.title} onBack={onBack}>
      <Card>
        <View style={styles.pad}>
          <View style={[styles.line, local.computer]}>
            <Mark
              size={44}
              busy={link.connection === "connecting"}
              off={!online && link.connection !== "connecting"}
            />
            <View style={[styles.fill, local.computerText]}>
              <Txt medium>{link.host ?? t.status.computer}</Txt>
              <View style={styles.wrap}>
                <Txt size="small" tone={online ? "inkSoft" : "amber"}>
                  {t.connection[link.connection]}
                </Txt>
                {online && link.channel && (
                  <Txt size="small" tone="inkSoft">
                    {t.status.channel[link.channel]}
                  </Txt>
                )}
                <Txt size="small" tone="inkMuted" style={styles.digits}>
                  {t.status.since(stamp(link.since))}
                </Txt>
              </View>
              {link.lanFingerprint && (
                <Txt size="small" tone="inkMuted" style={styles.digits}>
                  {t.status.fingerprint(link.lanFingerprint)}
                </Txt>
              )}
            </View>
          </View>
          {link.pinMismatch && <Note tone="amber">{t.status.pinMismatch}</Note>}
          {!online && <Button label={t.status.reconnect} onPress={() => native.reconnect()} />}
        </View>
      </Card>
      {!serving && <Note tone="amber">{t.status.service}</Note>}
      <View style={local.setup}>
        <Label>{t.status.setup}</Label>
        <Checklist />
      </View>
      <AskAgain />
      {stats.count === 0 ? (
        <Section label={t.status.deliveries}>
          <Txt tone="inkMuted">{t.status.none}</Txt>
        </Section>
      ) : (
        <View style={styles.stack}>
          <Label
            action={
              <Link
                label={t.status.clear}
                onPress={() => void native.clearDeliveries().then(refresh, () => {})}
              />
            }
          >
            {t.status.deliveries}
          </Label>
          <Card>
            <View style={[styles.line, local.numbers]}>
              {number(t.status.count, String(stats.count))}
              {number(t.status.quick, `${stats.withinMinute}%`)}
              {number(t.status.slowest, t.span(stats.slowest))}
            </View>
          </Card>
          <Card>
            {stats.rows.map((r, i) => (
              <Row key={`${r.key}-${i}`} first={i === 0}>
                <View style={styles.line}>
                  <View style={styles.fill}>
                    <Txt size="small">{(t.status.types as Record<string, string | undefined>)[r.type] ?? t.status.earlier}</Txt>
                    <Txt size="small" tone="inkMuted">
                      {stamp(r.receivedAt)}
                    </Txt>
                  </View>
                  <Txt size="small" tone={r.delay > 60_000 ? "amber" : "inkSoft"}>
                    {t.span(r.delay)}
                  </Txt>
                  <Txt size="small" tone="inkMuted">
                    {r.live ? t.status.live : t.status.catchup}
                  </Txt>
                </View>
              </Row>
            ))}
          </Card>
        </View>
      )}
      <Button kind="danger" label={t.status.unpair} onPress={unpair} />
    </Screen>
  );
}

const local = StyleSheet.create({
  setup: { gap: 6, marginTop: 6 },
  after: { flexDirection: "row", flexWrap: "wrap", gap: 8, paddingVertical: 3 },
  computer: { gap: 12 },
  computerText: { gap: 2 },
  numbers: { padding: 16 },
});
