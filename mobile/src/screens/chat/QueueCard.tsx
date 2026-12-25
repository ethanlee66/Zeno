import type { ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import { t } from "../../i18n";
import type { Queue } from "../../logic/chat.ts";
import { Card, Link, Row, Txt, styles } from "../../ui";

/** Messages waiting for what runs now to end. `why`: what holds them up while they are paused. */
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
  return (
    <Card>
      <Row first>
        <View style={styles.line}>
          <Txt size="small" tone={queue.paused ? "amber" : "inkMuted"} style={styles.shrink}>
            {queue.paused && why ? why : t.chat.queue}
          </Txt>
          {queue.paused && <Link label={t.chat.resume} onPress={onResume} />}
        </View>
      </Row>
      {queue.items.map((item) => (
        <Row key={item.id}>
          <View style={[styles.line, local.item]}>
            <Txt lines={2} style={styles.shrink}>
              {item.text || item.files.map((f) => f.name).join("、")}
            </Txt>
            <Link label={t.chat.edit} onPress={() => onRemove(item.id, true)} />
            <Link label={t.chat.remove} onPress={() => onRemove(item.id, false)} />
          </View>
        </Row>
      ))}
    </Card>
  );
}

const local = StyleSheet.create({
  item: { gap: 14 },
});
