export interface GlobalShortcutApi {
  register(accelerator: string, callback: () => void): boolean;
  unregister(accelerator: string): void;
}

/** Re-registers the global summon shortcut, rolling back to `prev` if `nextRaw` fails or conflicts. */
export function updateGlobalShortcut(
  api: GlobalShortcutApi,
  prev: string,
  nextRaw: string,
  onTrigger: () => void,
): string {
  const next = nextRaw.trim();
  if (next === prev) return prev;
  if (!next || !next.includes("+") || next.length > 64) {
    throw new Error("Invalid global shortcut accelerator");
  }
  if (prev) {
    try { api.unregister(prev); } catch { /* ignore */ }
  }
  let ok = false;
  try { ok = api.register(next, onTrigger); } catch { ok = false; }
  if (!ok) {
    if (prev) {
      try { api.register(prev, onTrigger); } catch { /* ignore */ }
    }
    throw new Error(`Shortcut unavailable: ${next}`);
  }
  return next;
}
