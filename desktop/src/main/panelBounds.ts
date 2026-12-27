import type { Rectangle } from "electron";

/** To the menu bar. */
const GAP = 6;
/** To the other edges of the display. */
const MARGIN = 8;

/** Centred under the icon. The top edge does not depend on the height, so the panel only grows downwards. */
export function panelBounds(tray: Rectangle, area: Rectangle, size: { width: number; height: number }): Rectangle {
  const right = area.x + area.width - MARGIN - size.width, bottom = area.y + area.height - MARGIN;
  const x = Math.round(Math.max(area.x + MARGIN, Math.min(tray.x + (tray.width - size.width) / 2, right)));
  const y = Math.round(Math.max(area.y, tray.y + tray.height) + GAP);
  return { x, y, width: size.width, height: Math.max(1, Math.floor(Math.min(size.height, area.height - 2 * MARGIN, bottom - y))) };
}
