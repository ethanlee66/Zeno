import * as LocalAuthentication from "expo-local-authentication";

export type AuthResult = "ok" | "cancelled" | "no_lock";

/** Fingerprint or the screen lock. Guards an unlocked phone in other hands; the computer does not check it. */
export async function authenticate(message: string): Promise<AuthResult> {
  try {
    if ((await LocalAuthentication.getEnrolledLevelAsync()) === LocalAuthentication.SecurityLevel.NONE) {
      return "no_lock";
    }
    const ask = () =>
      LocalAuthentication.authenticateAsync({ promptMessage: message, biometricsSecurityLevel: "strong" });
    let result = await ask();
    if (!result.success && result.error === "app_cancel") {
      // The library still waits for a prompt whose screen Android has recreated since; the callers never ask twice at once.
      await LocalAuthentication.cancelAuthenticate();
      await new Promise((done) => setTimeout(done, 400));
      result = await ask();
    }
    if (result.success) return "ok";
    return result.error === "not_enrolled" || result.error === "passcode_not_set" ? "no_lock" : "cancelled";
  } catch {
    return "cancelled";
  }
}
