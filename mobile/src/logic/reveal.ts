/** Text arrives in lumps; it is shown at an even pace a moment behind. */

/** What has arrived is on screen after about this long. */
const CATCH_UP_MS = 260;
/** Slow enough to read along when little is left. */
const LEAST_PER_SECOND = 48;

const isLead = (code: number): boolean => code >= 0xd800 && code <= 0xdbff;

/** How many UTF-16 units to show `ms` after `shown` of them were. Never ends inside a character. */
export function nextShown(text: string, shown: number, ms: number): number {
  const left = text.length - shown;
  if (left <= 0) return text.length;
  const pace = Math.max(left / CATCH_UP_MS, LEAST_PER_SECOND / 1000);
  const next = Math.min(text.length, shown + Math.max(1, Math.round(pace * ms)));
  return next < text.length && isLead(text.charCodeAt(next - 1)) ? next + 1 : next;
}

/** Where to go on when the text was replaced: only a longer version of the same text continues. */
export const keptShown = (before: string, now: string, shown: number): number =>
  now.startsWith(before.slice(0, shown)) ? shown : now.length;
