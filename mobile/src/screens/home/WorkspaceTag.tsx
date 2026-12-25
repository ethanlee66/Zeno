import type { ReactNode } from "react";
import { View } from "react-native";
import { t } from "../../i18n";
import type { Snapshot } from "../../logic/model.ts";
import { useTheme } from "../../theme";
import { Dot, Txt, styles } from "../../ui";

export const colorOf = (data: Snapshot, id: string) => data.workspaces.find((w) => w.id === id)?.color ?? null;
/** The workspace with its colour; nothing when there is only one to choose from. */
export function WorkspaceTag({ data, id }: { data: Snapshot; id: string }): ReactNode {
  const c = useTheme();
  if (data.workspaces.length < 2) return null;
  const w = data.workspaces.find((x) => x.id === id);
  return (
    <View style={styles.line}>
      <Dot color={w?.color ?? c.inkMuted} />
      <Txt size="small" tone="inkMuted">
        {id === "all" ? t.group.several : (w?.label ?? id)}
      </Txt>
    </View>
  );
}
