import type { ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import { t } from "../../i18n";
import { Spinner } from "../../Icons";
import type { Queue } from "../../logic/chat.ts";
import { Card, Link, Row, Txt, styles } from "../../ui";

/** Messages waiting for what runs now to end, or joining the running reply. `why`: what holds them up while they are paused. */
export function QueueCard({
  queue,
  why,
  onResume,
  onRemove,
}: {
  queue: Queue;
  why: string | undefined;
  onResume: () => void;
  /** `edit`: the text goes back into the input. */
  onRemove: (id: string, edit: boolean) => void;
}): ReactNode {
  if (!queue.items.length) return null;
  const onlySteering = !queue.paused && queue.items.every((item) => item.steering);
  const header = queue.paused && why ? why : onlySteering ? t.chat.steering : t.chat.queue;
  return (
    <Card>
      <Row first>
        <View style={styles.line}>
          <Txt size="small" tone={queue.paused ? "amber" : "inkMuted"} style={styles.shrink}>
            {header}
          </Txt>
          {queue.paused && <Link label={t.chat.resume} onPress={onResume} />}
        </View>
      </Row>
      {queue.items.map((item) => {
        const names = item.files.map((f) => f.name).join("、");
        return (
          <Row key={item.id}>
            <View style={[styles.line, local.item]}>
              <View style={styles.shrink}>
                <Txt lines={2}>{item.text || names}</Txt>
                {item.text && names ? (
                  <Txt size="small" tone="inkMuted" lines={1}>
                    {names}
                  </Txt>
                ) : null}
              </View>
              {item.steering ? (
                <View style={local.steering} accessibilityLiveRegion="polite">
                  <Spinner size={13} />
                  <Txt size="small" tone="inkMuted">
                    {t.chat.adding}
                  </Txt>
                </View>
              ) : (
                <>
                  <Link label={t.chat.edit} onPress={() => onRemove(item.id, true)} />
                  <Link label={t.chat.remove} onPress={() => onRemove(item.id, false)} />
                </>
              )}
            </View>
          </Row>
        );
      })}
    </Card>
  );
}

const local = StyleSheet.create({
  item: { gap: 14 },
  steering: { flexDirection: "row", alignItems: "center", gap: 6 },
});
