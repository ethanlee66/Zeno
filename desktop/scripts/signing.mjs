// Code-signing identity selection for install-macos.mjs (pure, unit-tested in signing.test.mjs).

/** Preferred identity from `security find-identity -v -p codesigning` output, or null when there is none. */
export function pickSigningIdentity(findIdentityOutput) {
  const names = [...String(findIdentityOutput ?? "").matchAll(/^\s*\d+\)\s+[0-9A-F]{40}\s+"([^"]+)"/gm)].map((m) => m[1]);
  if (!names.length) return null;
  return names.find((n) => n.startsWith("Developer ID Application:")) ?? names.find((n) => n.startsWith("Apple Development:")) ?? names[0];
}

/**
 * `CSC_NAME` wins; otherwise the best installed identity; otherwise ad-hoc signing (`-`).
 * `findIdentities` is only called when `CSC_NAME` is unset.
 */
export function resolveSigningIdentity(env, findIdentities) {
  const forced = env.CSC_NAME?.trim();
  if (forced) return { identity: forced, adhoc: forced === "-" };
  const picked = pickSigningIdentity(findIdentities());
  return picked ? { identity: picked, adhoc: false } : { identity: "-", adhoc: true };
}
