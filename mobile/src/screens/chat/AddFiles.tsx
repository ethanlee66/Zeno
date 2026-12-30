import { useState, type ReactNode } from "react";
import { Keyboard, Linking, Pressable, StyleSheet, View } from "react-native";
import { useMounted } from "../../hooks";
import { t } from "../../i18n";
import { Icon } from "../../Icons";
import { attachmentPath, sizeText, type Tray, type TrayItem, type TrayState } from "../../logic/files.ts";
import { Sheet } from "../../Sheet";
import { useTheme } from "../../theme";
import { Link, Note, Press, Txt, styles } from "../../ui";
import { Thumb } from "../files/Pictures";
import { pick, type Source } from "./pick";

const SOURCES = [
  { source: "album", icon: "photo", label: () => t.files.album },
  { source: "camera", icon: "camera", label: () => t.files.camera },
  { source: "file", icon: "clip", label: () => t.files.file },
] as const;

function Choice({ onPick }: { onPick: (source: Source) => void }) {
  const c = useTheme();
  return (
    <View style={local.choice}>
      {SOURCES.map(({ source, icon, label }) => (
        <Press key={source} onPress={() => onPick(source)} style={styles.fill}>
          {(pressed) => (
            <View style={[local.source, { backgroundColor: pressed ? c.strong : c.well }]}>
              <Icon name={icon} size={27} color={c.brandInk} />
              <Txt size="small" medium>
                {label()}
              </Txt>
            </View>
          )}
        </Press>
      ))}
    </View>
  );
}

function Chip({ item, session, onRemove }: { item: TrayItem; session: string; onRemove: () => void }) {
  const c = useTheme();
  const isBusy = item.state === "loading";
  const status = isBusy ? t.files.uploading : item.size !== null && sizeText(item.size);
  return (
    <View style={local.chip} accessibilityLabel={item.kind === "image" ? t.files.image(item.name) : undefined}>
      {item.kind === "image" ? (
        <Thumb
          uri={item.uri}
          path={item.stored && attachmentPath(session, item.stored)}
          busy={isBusy}
          failed={item.state === "failed"}
        />
      ) : (
        <View style={[local.file, { backgroundColor: c.pill }]}>
          <Icon name={item.state === "failed" ? "warn" : "clip"} size={18} color={c.inkMuted} />
          <View style={local.shrink}>
            <Txt size="small" lines={1}>
              {item.name}
            </Txt>
            <Txt size="small" tone="inkMuted" lines={1} style={styles.digits}>
              {item.state === "failed" ? t.files.uploadFailed : status}
            </Txt>
          </View>
        </View>
      )}
      <Pressable
        accessibilityRole="button"
        accessibilityLabel={t.files.remove(item.name)}
        onPress={onRemove}
        hitSlop={11}
        style={[local.remove, { backgroundColor: c.inkSoft }]}
      >
        <Icon name="close" size={14} color={c.card} />
      </Pressable>
    </View>
  );
}

/** Why a file is not there yet, or what the computer can't read in it. */
function Problem({ item, onRetry }: { item: TrayItem; onRetry: () => void }) {
  const failed = item.state === "failed";
  if (!failed && !item.detail) return null;
  const why = item.detail || (item.canRetry ? t.files.uploadFailed : t.files.unreadable);
  return (
    <View style={[styles.line, local.problem]} accessibilityLiveRegion="polite">
      <Txt size="small" tone={failed ? "amber" : "inkMuted"} style={styles.shrink}>
        {`${item.name} · ${why}`}
      </Txt>
      {failed && item.canRetry && <Link label={t.common.retry} onPress={onRetry} />}
    </View>
  );
}

type Trouble = "denied" | "failed" | null;
export interface AddFiles {
  /** For the slots of `Composer`. */
  left: ReactNode;
  inside: ReactNode;
  above: ReactNode;
}
/** The button that adds files to a message, and the files added so far. */
export function useAddFiles(tray: Tray, files: TrayState): AddFiles {
  const c = useTheme();
  const mounted = useMounted();
  const [open, setOpen] = useState(false);
  const [trouble, setTrouble] = useState<Trouble>(null);
  const choose = async (source: Source) => {
    setTrouble(null);
    setOpen(false);
    const picked = await pick(source);
    // The app may have locked meanwhile and closed this screen; the tray outlives it.
    if (typeof picked !== "string" && picked.length) tray.add(picked);
    if (!mounted.current) return;
    if (typeof picked === "string") setTrouble(picked);
  };
  const { items, refused } = files;
  const left = (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={t.files.add}
      accessibilityState={{ expanded: open }}
      onPress={() => {
        Keyboard.dismiss();
        setOpen(true);
      }}
      hitSlop={4}
      style={({ pressed }) => [local.plus, { backgroundColor: pressed ? c.held : "transparent" }]}
    >
      <Icon name="plus" size={24} color={c.inkSoft} />
    </Pressable>
  );
  const inside = items.length > 0 && (
    <View style={local.inside}>
      <View style={local.items}>
        {items.map((item) => (
          <Chip key={item.key} item={item} session={tray.session} onRemove={() => tray.remove(item.key)} />
        ))}
      </View>
      {items.map((item) => (
        <Problem key={item.key} item={item} onRetry={() => tray.retry(item.key)} />
      ))}
    </View>
  );
  const above = (
    <>
      <Sheet open={open} onClose={() => setOpen(false)}>
        <Choice onPick={(source) => void choose(source)} />
      </Sheet>
      {refused && <Note tone="amber">{t.files.refused[refused.why](refused.name)}</Note>}
      {trouble === "failed" && <Note tone="amber">{t.files.pickFailed}</Note>}
      {trouble === "denied" && (
        <Note tone="amber" action={<Link label={t.files.allow} onPress={() => void Linking.openSettings()} />}>
          {t.files.cameraDenied}
        </Note>
      )}
    </>
  );
  return { left, inside, above };
}

const local = StyleSheet.create({
  plus: { width: 38, height: 38, borderRadius: 19, alignItems: "center", justifyContent: "center" },
  inside: { padding: 6, gap: 8 },
  items: { flexDirection: "row", flexWrap: "wrap", gap: 12, paddingTop: 6, paddingRight: 6 },
  chip: { maxWidth: "100%" },
  file: {
    flexDirection: "row",
    alignItems: "center",
    gap: 8,
    height: 60,
    maxWidth: 220,
    borderRadius: 12,
    paddingLeft: 12,
    paddingRight: 18,
  },
  shrink: { flexShrink: 1 },
  remove: {
    position: "absolute",
    top: -7,
    right: -7,
    width: 22,
    height: 22,
    borderRadius: 11,
    alignItems: "center",
    justifyContent: "center",
  },
  problem: { paddingHorizontal: 6 },
  choice: { flexDirection: "row", gap: 10 },
  source: { minHeight: 84, borderRadius: 18, borderCurve: "continuous", alignItems: "center", justifyContent: "center", gap: 8 },
});
