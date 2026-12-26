export const secondsLeft = (deadline: number, now: number): number =>
  Math.max(0, Math.ceil((deadline - now) / 1000));
export const clock = (seconds: number): string =>
  `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;

/** A length of time in its largest whole unit. */
export function largestUnit(ms: number): { n: number; unit: "second" | "minute" | "hour" | "day" } {
  const s = Math.max(0, Math.floor(ms / 1000));
  if (s < 60) return { n: s, unit: "second" };
  if (s < 3600) return { n: Math.floor(s / 60), unit: "minute" };
  return s < 86_400 ? { n: Math.floor(s / 3600), unit: "hour" } : { n: Math.floor(s / 86_400), unit: "day" };
}

/** How long the app can be away before opening it asks for the fingerprint again. */
export const LOCK_AFTER = ["minute", "hour", "never"] as const;
export type LockAfter = (typeof LOCK_AFTER)[number];
export const parseLockAfter = (raw: unknown): LockAfter => LOCK_AFTER.find((v) => v === raw) ?? "hour";
const AWAY_MS = { minute: 60_000, hour: 3_600_000 };
/** `hiddenAt`: when the unlocked app was last left, `null` when it was not. A clock that went backwards locks too. */
export function mustLock(after: LockAfter, hiddenAt: number | null, now: number): boolean {
  if (after === "never") return false;
  return hiddenAt === null || now < hiddenAt || now - hiddenAt >= AWAY_MS[after];
}

const pad = (n: number) => String(n).padStart(2, "0");
export function stamp(ms: number): string {
  const d = new Date(ms);
  return `${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}
