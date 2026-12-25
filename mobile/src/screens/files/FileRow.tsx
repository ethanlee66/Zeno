import { useState, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import link from "../../../modules/zeno-link/src/ZenoLink";
import { useMounted } from "../../hooks";
import { t } from "../../i18n";
import { Icon, Spinner } from "../../Icons";
import { sizeText } from "../../logic/files.ts";
import { useTheme } from "../../theme";
import { Link, Press, Txt, styles } from "../../ui";
import { FETCH_MS } from "./useFile";

type State = "idle" | "opening" | "failed" | "noApp";
const PROBLEMS = { failed: t.files.openFailed, noApp: t.files.noApp } as const;

/** A file on the computer; a tap fetches it and opens it in the phone's app for it. `path`: what `fetchFile` takes, null when it cannot be fetched. */
export function FileRow({
  name,
  size,
  path,
  warning,
}: {
  name: string;
  size: number | null;
  path: string | null;
  warning?: string;
}): ReactNode {
  const c = useTheme();
  const mounted = useMounted();
  const [state, setState] = useState<State>("idle");
  const hand = async (to: "openFile" | "shareFile") => {
    if (!path || state === "opening") return;
    setState("opening");
    // Asked for each time: the phone may have dropped it since.
    const next = await link
      .fetchFile(path, FETCH_MS)
      .then((uri) => link[to](uri, name))
      .then((isTaken): State => (isTaken ? "idle" : "noApp"))
      .catch((): State => "failed");
    if (mounted.current) setState(next);
  };
  const problem = state === "failed" || state === "noApp" ? PROBLEMS[state] : null;
  const below = problem ?? (size === null ? null : sizeText(size));
  return (
    <View style={styles.line}>
      <Press onPress={path ? () => void hand("openFile") : undefined} busy={state === "opening"} style={local.shrink}>
        <View style={[styles.line, local.row]}>
          <View style={local.mark}>
            {state === "opening" ? <Spinner size={16} /> : <Icon name="clip" size={18} color={c.inkMuted} />}
          </View>
          <View style={local.shrink}>
            <Txt lines={2}>{name}</Txt>
            {below && (
              <Txt size="small" tone={problem ? "amber" : "inkMuted"} style={styles.digits}>
                {below}
              </Txt>
            )}
            {warning && (
              <Txt size="small" tone="amber">
                {warning}
              </Txt>
            )}
          </View>
        </View>
      </Press>
      {state === "noApp" && <Link label={t.files.share} onPress={() => void hand("shareFile")} />}
    </View>
  );
}

const local = StyleSheet.create({
  row: { minHeight: 44, gap: 10 },
  mark: { width: 18, alignItems: "center" },
  shrink: { flexShrink: 1 },
});
