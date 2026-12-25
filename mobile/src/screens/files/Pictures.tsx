import { useEffect, useState, type ReactNode } from "react";
import { ActivityIndicator, AppState, Image, Modal, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import link from "../../../modules/zeno-link/src/ZenoLink";
import { t } from "../../i18n";
import { Icon, Spinner } from "../../Icons";
import { attachmentPath, type Attachment } from "../../logic/files.ts";
import { useTheme } from "../../theme";
import { Press, Txt } from "../../ui";
import { useFile } from "./useFile";

const PAPER = "#ffffff";

function RoundButton({ icon, label, onPress }: { icon: "close" | "open"; label: string; onPress: () => void }) {
  return (
    <Press onPress={onPress} label={label}>
      <View style={local.round}>
        <Icon name={icon} size={22} color={PAPER} />
      </View>
    </Press>
  );
}

/** One picture on the whole screen. The gallery, a tap away, can zoom. */
function Viewer({ uri, name, onClose }: { uri: string; name: string; onClose: () => void }) {
  const insets = useSafeAreaInsets();
  const [noApp, setNoApp] = useState(false);
  const [front, setFront] = useState(true);
  // It lies above the app's own cover.
  useEffect(() => {
    const sub = AppState.addEventListener("change", (s) => setFront(s === "active"));
    return () => sub.remove();
  }, []);
  const open = () =>
    void link.openFile(uri, name).then(
      (isTaken) => setNoApp(!isTaken),
      () => setNoApp(true),
    );
  return (
    <Modal visible transparent animationType="fade" statusBarTranslucent navigationBarTranslucent onRequestClose={onClose}>
      <View style={local.stage}>
        {front && (
          <Image
            source={{ uri }}
            resizeMode="contain"
            resizeMethod="resize"
            accessibilityLabel={t.files.image(name)}
            style={local.full}
          />
        )}
        <View style={[local.bar, { top: insets.top + 4 }]}>
          <RoundButton icon="close" label={t.common.back} onPress={onClose} />
          <RoundButton icon="open" label={t.files.openElsewhere} onPress={open} />
        </View>
        {noApp && (
          <View style={[local.notice, { bottom: insets.bottom + 20 }]}>
            <Txt style={local.white}>{t.files.noApp}</Txt>
          </View>
        )}
      </View>
    </Modal>
  );
}

function Picture({ image, path, edge }: { image: Attachment; path: string | null; edge: number }) {
  const c = useTheme();
  const file = useFile(path);
  const [open, setOpen] = useState(false);
  // The line keeps a white screenshot apart from the page.
  const box = [local.thumb, local.edged, { width: edge, height: edge, backgroundColor: c.pill, borderColor: c.line }];
  if (file.failed) {
    return (
      <Press onPress={file.retry} label={`${t.files.image(image.name)}, ${t.files.loadFailed}, ${t.common.retry}`}>
        <View style={box}>
          <Icon name="warn" size={20} color={c.inkMuted} />
          <Txt size="small" tone="brandInk" medium>
            {t.common.retry}
          </Txt>
        </View>
      </Press>
    );
  }
  if (!file.uri) {
    return (
      <View style={box} accessibilityLabel={t.files.image(image.name)}>
        <Spinner size={16} />
      </View>
    );
  }
  return (
    <>
      <Press onPress={() => setOpen(true)} label={t.files.image(image.name)}>
        <Image source={{ uri: file.uri }} resizeMethod="resize" onError={file.lost} style={box} />
      </Press>
      {open && <Viewer uri={file.uri} name={image.name} onClose={() => setOpen(false)} />}
    </>
  );
}

/** The pictures of a message. */
export function Pictures({ images, session }: { images: Attachment[]; session: string }): ReactNode {
  const edge = images.length === 1 ? 200 : 112;
  return (
    <View style={local.wrap}>
      {images.map((image) => (
        <Picture key={image.id} image={image} path={attachmentPath(session, image)} edge={edge} />
      ))}
    </View>
  );
}

/** A small picture in the input; `uri` null: it is on the computer. */
export function Thumb({ uri, path, busy, failed }: { uri: string | null; path: string | null; busy: boolean; failed: boolean }): ReactNode {
  const c = useTheme();
  const file = useFile(uri ? null : path);
  const shown = uri ?? file.uri;
  return (
    <View style={[local.thumb, local.small, { backgroundColor: c.pill }]}>
      {shown && <Image source={{ uri: shown }} resizeMethod="resize" style={StyleSheet.absoluteFill} />}
      {(busy || failed) && <View style={[StyleSheet.absoluteFill, local.dim]} />}
      {busy && <ActivityIndicator size="small" color={PAPER} />}
      {failed && <Icon name="warn" size={20} color={PAPER} />}
    </View>
  );
}

const local = StyleSheet.create({
  wrap: { flexDirection: "row", flexWrap: "wrap", justifyContent: "flex-end", gap: 6 },
  thumb: { borderRadius: 12, overflow: "hidden", alignItems: "center", justifyContent: "center", gap: 4 },
  edged: { borderWidth: 1 },
  small: { width: 60, height: 60 },
  dim: { backgroundColor: "rgba(0, 0, 0, 0.45)" },
  stage: { flex: 1, backgroundColor: "#000000" },
  full: { flex: 1 },
  bar: { position: "absolute", left: 8, right: 8, flexDirection: "row", justifyContent: "space-between" },
  round: { width: 48, height: 48, borderRadius: 24, alignItems: "center", justifyContent: "center", backgroundColor: "rgba(0, 0, 0, 0.4)" },
  notice: { position: "absolute", left: 20, right: 20, alignItems: "center" },
  white: { color: PAPER },
});
