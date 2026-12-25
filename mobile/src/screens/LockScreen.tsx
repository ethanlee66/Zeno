import type { ReactNode } from "react";
import { Linking, View } from "react-native";
import type { Lock } from "../hooks";
import { t } from "../i18n";
import { Mark } from "../Mark";
import { useTheme } from "../theme";
import { Button, Txt, styles } from "../ui";

export function LockScreen({ lock }: { lock: Lock }): ReactNode {
  const c = useTheme();
  const missing = lock.problem === "no_lock";
  return (
    <View style={[styles.center, { backgroundColor: c.shell }]}>
      <Mark size={84} />
      {missing && (
        <Txt tone="inkSoft" style={styles.centerText}>
          {t.lock.needed}
        </Txt>
      )}
      {missing && (
        <Button
          label={t.lock.settings}
          onPress={() =>
            void Linking.sendIntent("android.settings.SECURITY_SETTINGS").catch(() => Linking.openSettings())
          }
        />
      )}
      {lock.problem && (
        <Button kind="primary" label={missing ? t.common.retry : t.lock.unlock} onPress={lock.unlock} />
      )}
    </View>
  );
}
