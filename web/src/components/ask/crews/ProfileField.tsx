import type { ReactNode } from "react";

/** A row of a profile: what it is, and its value. */
export function ProfileField({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="grid grid-cols-[3.5rem_minmax(0,1fr)] gap-x-4 py-3.5 sm:grid-cols-[5rem_minmax(0,1fr)]">
      <span className="pt-2 text-xs text-ink-3">{label}</span>
      <div className="min-w-0">{children}</div>
    </div>
  );
}
