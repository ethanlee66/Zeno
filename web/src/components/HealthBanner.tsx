import { ArrowRight, CircleAlert, TriangleAlert } from "lucide-react";
import { useT } from "../i18n";
import type { HealthAlert, ZenoHealth } from "../types";
import { formatShortTime } from "../utils/common";
import type { SettingsSection } from "./SettingsModal";
import { Button } from "./ui";

/** Settings page where the owner can fix an alert, if there is one. */
function fixSection(a: HealthAlert): "sources" | "brain" | null {
  if (a.kind === "brain") return "brain";
  return a.key.startsWith("source:") && a.key !== "source:zeno_sync" ? "sources" : null;
}

export function HealthBanner({ health, onOpenSection }: { health?: ZenoHealth | null; onOpenSection: (section: SettingsSection) => void }) {
  const t = useT(), th = t.shell.health;
  const alerts = Array.isArray(health?.alerts) ? health.alerts : [];
  if (alerts.length === 0) return null;
  const sorted = [...alerts].sort((a, b) => (a.level === "error" ? 0 : 1) - (b.level === "error" ? 0 : 1));
  const lastOk = health?.brain?.last_ok_at ?? health?.webhook?.last_ok_at;
  return (
    <ul className="space-y-2">
      {sorted.map((a) => {
        const isErr = a.level === "error";
        const Icon = isErr ? CircleAlert : TriangleAlert;
        const section = fixSection(a);
        const meta = [a.since && th.since(formatShortTime(a.since)), a.kind === "brain" && lastOk && th.brainLastOk(health?.brain?.label, formatShortTime(lastOk))].filter(Boolean).join(" · ");
        return (
          <li key={a.key} className={`flex items-start gap-2.5 rounded-xl border px-3.5 py-2.5 text-xs ${isErr ? "border-rose-200 bg-rose-50" : "border-amber-200 bg-amber-50"}`}>
            <Icon className={`mt-0.5 h-4 w-4 shrink-0 ${isErr ? "text-rose-600" : "text-amber-600"}`} aria-hidden="true" />
            <div className="min-w-0 flex-1">
              <p className="leading-5 font-medium break-words text-stone-800">{a.message}</p>
              {meta && <p className="mt-0.5 tabular-nums text-stone-500">{meta}</p>}
            </div>
            {section && (
              <Button variant="secondary" size="xs" className="self-center" onClick={() => onOpenSection(section)}>
                {th.fix[section]}<ArrowRight className="h-3 w-3" aria-hidden="true" />
              </Button>
            )}
          </li>
        );
      })}
    </ul>
  );
}
