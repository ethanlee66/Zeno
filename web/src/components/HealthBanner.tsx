import { CircleAlert, TriangleAlert } from "lucide-react";
import { useT } from "../i18n";
import type { ZenoHealth } from "../types";

function formatShortTime(ts?: string) {
  if (!ts) return "—";
  const m = ts.match(/(\d{2}-\d{2})[T ](\d{2}:\d{2})/);
  return m ? `${m[1]} ${m[2]}` : ts.slice(0, 16).replace("T", " ");
}

function formatHHMM(ts?: string | null) {
  if (!ts) return "—";
  const m = ts.match(/[T ](\d{2}:\d{2})/);
  return m ? m[1] : ts.slice(0, 16).replace("T", " ");
}

export function HealthBanner({ health, className }: { health?: ZenoHealth | null; className?: string }) {
  const t = useT();
  const alerts = Array.isArray(health?.alerts) ? health.alerts : [];
  if (alerts.length === 0) return null;
  const sorted = [...alerts].sort((a, b) => (a.level === "error" ? 0 : 1) - (b.level === "error" ? 0 : 1));
  const hasError = sorted.some((a) => a.level === "error");
  return (
    <div
      className={`${className ?? "mb-4"} rounded-xl px-3.5 py-2.5 text-xs ring-1 ring-inset ${
        hasError ? "bg-rose-50 ring-rose-200" : "bg-amber-50 ring-amber-200"
      }`}
    >
      <ul className="space-y-1">
        {sorted.map((a) => {
          const isErr = a.level === "error";
          const Icon = isErr ? CircleAlert : TriangleAlert;
          return (
            <li
              key={a.key}
              className={`flex items-start gap-1.5 ${isErr ? "text-rose-700" : "text-amber-700"}`}
            >
              <Icon className="mt-0.5 h-3.5 w-3.5 shrink-0" />
              <span className="font-medium">{a.message}</span>
              {a.since && <span className="shrink-0 font-mono text-xs opacity-70">{formatShortTime(a.since)}</span>}
            </li>
          );
        })}
      </ul>
      <div className="mt-1.5 text-xs text-stone-500">
        {t.shell.health.brainLastOk(health?.brain?.label, formatHHMM(health?.brain?.last_ok_at ?? health?.webhook?.last_ok_at))}
      </div>
    </div>
  );
}
