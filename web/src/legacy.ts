// Compatibility with the project's former name ("Jarvis"); see docs/MIGRATING.md. Keep every legacy spelling here.
const LEGACY_PREFIX = "jarvis";

/** One-time copy of console preferences saved under legacy `jarvis.*` localStorage keys to `zeno.*` (old keys kept). */
export function migrateLegacyStorage(): void {
  try {
    const store = window.localStorage;
    for (let i = 0; i < store.length; i++) {
      const key = store.key(i);
      if (!key?.startsWith(`${LEGACY_PREFIX}.`)) continue;
      const next = `zeno.${key.slice(LEGACY_PREFIX.length + 1)}`;
      const value = store.getItem(key);
      if (value !== null && store.getItem(next) === null) store.setItem(next, value);
    }
  } catch { /* storage unavailable */ }
}

/** Bare MCP tool name; chat history recorded before the rename still carries `mcp__jarvis__` / `jarvis_` prefixes. */
export const bareToolName = (name: string): string =>
  name.trim().toLowerCase().replace(/^mcp__(zeno|jarvis)__/, "").replace(/^(zeno|jarvis)_/, "");
