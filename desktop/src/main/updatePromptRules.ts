import { compareSemver, parseSemver, type UpdateState } from "./updaterRules";

export function normalizeUpdateVersion(raw: string | null | undefined): string | null {
  const clean = String(raw ?? "").trim().replace(/^v/i, "");
  return clean || null;
}

/** True when `latestVersion` is equal to or older than the owner's skipped version. */
export function isVersionSkipped(
  latestVersion: string | null | undefined,
  skippedVersion: string | null | undefined,
): boolean {
  const latest = normalizeUpdateVersion(latestVersion);
  const skipped = normalizeUpdateVersion(skippedVersion);
  if (!latest || !skipped) return false;
  if (latest === skipped) return true;
  if (!parseSemver(latest) || !parseSemver(skipped)) return false;
  return compareSemver(latest, skipped) <= 0;
}

/** Session key identifying one status+version auto-prompt so skipping/closing `available` does not mute `downloaded`. */
export function updatePromptKey(state: UpdateState | null | undefined): string | null {
  if (!state) return null;
  if (state.status !== "available" && state.status !== "downloaded") return null;
  const ver = normalizeUpdateVersion(state.latestVersion);
  return ver ? `${state.status}:${ver}` : null;
}

/**
 * Whether the standalone update window should automatically open for `state`:
 * - `available`: auto-opens once per session unless skipped (`skippedVersion >= latestVersion`) or already prompted.
 * - `downloaded`: auto-opens once download completes unless already prompted for `downloaded:<ver>`.
 * - All other states never auto-open (if already open, the window updates in place).
 */
export function shouldAutoOpenUpdateWindow(
  state: UpdateState | null | undefined,
  skippedVersion: string | null | undefined,
  lastPromptedKey: string | null | undefined,
): boolean {
  const key = updatePromptKey(state);
  if (!key || key === lastPromptedKey) return false;
  if (state?.status === "downloaded") return true;
  if (state?.status === "available") {
    return !isVersionSkipped(state.latestVersion, skippedVersion);
  }
  return false;
}
