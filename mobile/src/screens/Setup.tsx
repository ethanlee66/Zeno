import { useCallback, useRef, useState, type ReactNode } from "react";
import { Linking, StyleSheet, View } from "react-native";
import link from "../../modules/zeno-link/src/ZenoLink";
import { useForeground, useMounted } from "../hooks";
import { t } from "../i18n";
import { Screen } from "../Screen";
import { Button, Card, Txt, styles } from "../ui";

/** `null`: Android does not say. */
function stateText(state: boolean | null): string {
  if (state === null) return t.setup.unknown;
  return state ? t.setup.on : t.setup.off;
}

/** What the phone needs to allow so alerts arrive while it is locked. */
export function Checklist(): ReactNode {
  const [health, setHealth] = useState(() => link.getHealth());
  const refused = useRef(false);
  const mounted = useMounted();
  const refresh = useCallback(() => setHealth(link.getHealth()), []);
  useForeground(refresh);
  const allowNotifications = async () => {
    const ok = await link.requestNotifications().catch(() => false);
    // Android stops asking after a refusal; from then on only the settings page helps.
    if (!ok && refused.current) void Linking.openSettings();
    refused.current = !ok;
    if (mounted.current) refresh();
  };
  const row = (label: string, state: boolean | null, action: string, onPress: () => void) => (
    <View style={[styles.line, local.row]}>
      <View style={styles.fill}>
        <Txt medium>{label}</Txt>
        <Txt size="small" tone={state === false ? "amber" : "inkMuted"}>
          {stateText(state)}
        </Txt>
      </View>
      {state !== true && <Button compact kind="soft" label={action} onPress={onPress} />}
    </View>
  );
  return (
    <Card>
      {row(
        t.setup.notifications,
        health.notificationsAllowed,
        t.setup.allow,
        () => void allowNotifications(),
      )}
      {row(t.setup.battery, health.batteryUnrestricted, t.setup.open, () => link.openBatterySettings())}
      {row(t.setup.autostart, null, t.setup.open, () => link.openAutostartSettings())}
    </Card>
  );
}

export function SetupScreen({ onDone }: { onDone: () => void }): ReactNode {
  return (
    <Screen
      title={t.setup.title}
      footer={
        <View style={styles.line}>
          <Button flex={1} label={t.setup.later} onPress={onDone} />
          <Button flex={2} kind="primary" label={t.setup.done} onPress={onDone} />
        </View>
      }
    >
      <Checklist />
    </Screen>
  );
}

const local = StyleSheet.create({ row: { paddingHorizontal: 16, paddingVertical: 8, minHeight: 54 } });
