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

/** Unwraps lazy-loaded `call_mcp_tool({ ToolName, Arguments })` records emitted by Antigravity CLI. */
export function unwrapToolCall(
  name: string,
  args?: Record<string, unknown>,
): { name: string; bare: string; args: Record<string, unknown> } {
  if (name === "call_mcp_tool" && args) {
    const innerName = typeof args.ToolName === "string" ? args.ToolName : typeof args.tool_name === "string" ? args.tool_name : "";
    if (innerName.trim()) {
      const rawInner = args.Arguments ?? args.arguments;
      let parsed: Record<string, unknown> = {};
      if (typeof rawInner === "string") {
        try {
          const doc: unknown = JSON.parse(rawInner);
          if (doc && typeof doc === "object" && !Array.isArray(doc)) parsed = doc as Record<string, unknown>;
        } catch { /* ignore */ }
      } else if (rawInner && typeof rawInner === "object" && !Array.isArray(rawInner)) {
        parsed = rawInner as Record<string, unknown>;
      }
      return { name: innerName.trim(), bare: bareToolName(innerName), args: parsed };
    }
  }
  return { name, bare: bareToolName(name), args: args ?? {} };
}
