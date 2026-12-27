import { CameraView, useCameraPermissions } from "expo-camera";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { BackHandler, Linking, Platform, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import link, { type LinkState } from "../../modules/zeno-link/src/ZenoLink";
import { linkErrorCode } from "../logic/linkErrors";
import { useMounted } from "../hooks";
import { t } from "../i18n";
import { Mark } from "../Mark";
import { useTheme } from "../theme";
import { Button, Note, Txt, styles } from "../ui";

const deviceName = (): string => (Platform.OS === "android" && Platform.constants.Model) || "Android";

export function Pairing({
  revoked,
  onPaired,
}: {
  revoked: boolean;
  onPaired: (state: LinkState) => void;
}): ReactNode {
  const c = useTheme();
  const insets = useSafeAreaInsets();
  const mounted = useMounted();
  const [permission, requestPermission] = useCameraPermissions();
  const [step, setStep] = useState<"idle" | "scanning" | "pairing">("idle");
  const [problem, setProblem] = useState<string | null>(null);
  const [foreign, setForeign] = useState(false);
  const [cameraRefused, setCameraRefused] = useState(false);
  // The camera reports the same code many times; only the first may be used, it works once.
  const taken = useRef(false);

  useEffect(() => {
    if (step !== "scanning") return;
    const sub = BackHandler.addEventListener("hardwareBackPress", () => {
      setStep("idle");
      return true;
    });
    return () => sub.remove();
  }, [step]);

  const scan = async () => {
    setProblem(null);
    const granted = permission?.granted ? permission : await requestPermission().catch(() => null);
    if (!mounted.current) return;
    setCameraRefused(!granted?.granted);
    if (!granted?.granted) {
      if (granted && !granted.canAskAgain && cameraRefused) void Linking.openSettings();
      return;
    }
    taken.current = false;
    setForeign(false);
    setStep("scanning");
  };
  const scanned = (text: string) => {
    if (taken.current) return;
    if (!text.startsWith("zeno://pair")) {
      setForeign(true);
      return;
    }
    taken.current = true;
    setStep("pairing");
    link.pair(text, deviceName()).then(
      (state) => {
        if (mounted.current) onPaired(state);
      },
      (e: unknown) => {
        if (mounted.current) {
          setProblem(t.pair.errors[linkErrorCode(e)]);
          setStep("idle");
        }
      },
    );
  };

  if (step === "scanning") {
    return (
      <View style={[styles.fill, local.camera]}>
        <CameraView
          style={StyleSheet.absoluteFill}
          facing="back"
          barcodeScannerSettings={{ barcodeTypes: ["qr"] }}
          onBarcodeScanned={(r) => scanned(r.data)}
          onMountError={() => {
            setProblem(t.pair.cameraFailed);
            setStep("idle");
          }}
        />
        <View style={[local.overCamera, { bottom: insets.bottom + 24 }]}>
          {foreign && <Note>{t.pair.notZeno}</Note>}
          <Button label={t.common.cancel} onPress={() => setStep("idle")} />
        </View>
      </View>
    );
  }
  const message = problem ?? (cameraRefused ? t.pair.camera : null);
  let scanLabel = t.pair.scan;
  if (problem) scanLabel = t.pair.again;
  else if (cameraRefused) scanLabel = t.pair.cameraSettings;
  return (
    <View style={[styles.center, { backgroundColor: c.shell }]}>
      <Mark size={84} busy={step === "pairing"} />
      {step === "pairing" ? (
        <Txt tone="inkSoft">{t.pair.pairing}</Txt>
      ) : (
        <>
          <Txt tone="inkSoft" style={styles.centerText}>
            {revoked ? t.pair.revoked : t.pair.intro}
          </Txt>
          {message && <Note tone="amber">{message}</Note>}
          <Button kind="primary" label={scanLabel} onPress={() => void scan()} />
        </>
      )}
    </View>
  );
}

const local = StyleSheet.create({
  camera: { backgroundColor: "#000000" },
  overCamera: { position: "absolute", left: 16, right: 16, gap: 12, alignItems: "center" },
});
