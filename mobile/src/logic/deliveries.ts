import type { Delivery } from "../../modules/zeno-link/src/ZenoLink.ts";

type AlertType = Exclude<Delivery["type"], "resolved">;
const isAlert = (d: Delivery): d is Delivery & { type: AlertType } => d.type !== "resolved";
export interface DeliveryRow {
  key: string;
  type: AlertType;
  receivedAt: number;
  delay: number;
  live: boolean;
}
export interface DeliveryStats {
  count: number;
  withinMinute: number;
  slowest: number;
  rows: DeliveryRow[];
}

/** Alerts only: a `resolved` arrives while the owner is acting, usually on an awake phone, and would flatter the numbers. */
export function deliveryStats(all: readonly Delivery[], shown = 50): DeliveryStats {
  const rows = all
    .filter(isAlert)
    .map((d) => ({
      key: `${d.seq}-${d.sentAt}-${d.receivedAt}`,
      type: d.type,
      receivedAt: d.receivedAt,
      // The two clocks may differ a little; never show a negative delay.
      delay: Math.max(0, d.receivedAt - d.sentAt),
      live: d.via === "live",
    }))
    .sort((a, b) => b.receivedAt - a.receivedAt);
  const quick = rows.filter((r) => r.delay <= 60_000).length;
  return {
    count: rows.length,
    withinMinute: rows.length ? Math.floor((quick / rows.length) * 100) : 0,
    slowest: rows.reduce((m, r) => Math.max(m, r.delay), 0),
    rows: rows.slice(0, shown),
  };
}
