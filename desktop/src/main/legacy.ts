// Compatibility with the project's former name ("Jarvis"); see docs/MIGRATING.md. Keep every legacy spelling here
// (except the `jarvisRoot` desktop-config key, still read as a fallback for `dataRoot` in config.ts, and the app/bundle ids,
// which must not change).
const LEGACY_ENV_PREFIX = "JARVIS_";
const warned = new Set<string>();

/** Reads `ZENO_<suffix>`, falling back to the legacy `JARVIS_<suffix>` with a one-time deprecation warning. */
export function envCompat(env: NodeJS.ProcessEnv, suffix: string): string | undefined {
  const value = env[`ZENO_${suffix}`]?.trim();
  if (value) return value;
  const legacyName = `${LEGACY_ENV_PREFIX}${suffix}`;
  const legacy = env[legacyName]?.trim();
  if (legacy && !warned.has(legacyName)) {
    warned.add(legacyName);
    console.warn(`[zeno] env ${legacyName} is deprecated; set ZENO_${suffix} instead`);
  }
  return legacy || undefined;
}

/** Former default checkout directory name (`~/jarvis`), still probed after `~/zeno`. */
export const LEGACY_CODE_DIR_NAME = "jarvis";
