// Beautiful UI (MIT), Copyright (c) 2026 Shane Levine.
// Upstream: 44a274e598395ab61e7c96c26fda2758780253b7; see README.md for integration changes.
import { useId, useState, type ReactNode } from "react";
import { useT } from "../../i18n";

export type ToolStep = {
  id: string; icon: "think" | "write" | "run" | "read"; label: string; chip: string; mono?: boolean;
  status: "running" | "complete" | "error" | "pending" | "interrupted"; statusLabel: string; detail: ReactNode;
};

const STROKE = { fill: "none", stroke: "currentColor", strokeWidth: 2, strokeLinecap: "round", strokeLinejoin: "round" } as const;
const ICONS: Record<ToolStep["icon"], ReactNode> = {
  think: <path d="M12 2l2.4 7.2L22 12l-7.6 2.8L12 22l-2.4-7.2L2 12l7.6-2.8z" />,
  write: <g {...STROKE}><path d="M17 3a2.8 2.8 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5z" /></g>,
  run: <g {...STROKE}><path d="M4 17l6-5-6-5M12 19h8" /></g>,
  read: <g {...STROKE}><path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z" /><path d="M14 2v6h6" /></g>,
};

const Chevron = ({ open, className }: { open: boolean; className: string }) => (
  <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round" className={className} style={{ transform: open ? "rotate(0deg)" : "rotate(-90deg)" }}>
    <path d="M6 9l6 6 6-6" />
  </svg>
);

export default function ToolChips({ steps, label, defaultOpen = true, maxVisible, className = "" }: {
  steps: ToolStep[]; label: string; defaultOpen?: boolean; maxVisible?: number; className?: string;
}) {
  const contentId = useId();
  const { ariaSep: sep, toolChips: t } = useT().misc;
  const [open, setOpen] = useState(defaultOpen);
  const [openRows, setOpenRows] = useState<Record<string, boolean>>({});
  const [showAll, setShowAll] = useState(false);
  const limit = maxVisible ?? 0;
  const hidden = limit > 0 ? Math.max(steps.length - limit, 0) : 0;
  const visibleSteps = hidden > 0 && !showAll ? steps.slice(-limit) : steps;

  return (
    <div className={`w-full pb-1${className ? ` ${className}` : ""}`}>
      <button
        type="button" aria-expanded={open} aria-controls={contentId} onClick={() => setOpen((v) => !v)}
        className="-mx-1.5 flex w-fit items-center gap-1.5 rounded-control px-1.5 py-1 text-xs text-ink-2 transition-colors duration-100 hover:bg-hover-2"
      >
        <Chevron open={open} className="transition-transform duration-200" />
        <span className="tabular-nums">{label}</span>
      </button>

      <div id={contentId} inert={!open} aria-hidden={!open} className="grid transition-[grid-template-rows,opacity] duration-300" style={{ gridTemplateRows: open ? "1fr" : "0fr", opacity: open ? 1 : 0 }}>
        <div className="-mx-1 min-h-0 overflow-hidden px-1.5 pb-1">
          <div className="mt-1.5 flex flex-col gap-1">
            {hidden > 0 && (
              <button
                type="button" aria-expanded={showAll} onClick={() => setShowAll((v) => !v)}
                className="-mx-[3px] flex min-h-7 w-fit items-center rounded-control px-[3px] py-0.5 text-xs text-ink-3 transition-colors duration-100 hover:bg-hover-2 hover:text-ink-2"
              >
                {showAll ? t.showRecent(limit) : t.showEarlier(hidden)}
              </button>
            )}
            {visibleSteps.map((row) => {
              const rowOpen = openRows[row.id] ?? row.status === "error";
              return (
                <div key={row.id} style={{ animation: "fade-up 300ms cubic-bezier(0.23,1,0.32,1) both" }}>
                  <button
                    type="button" aria-expanded={rowOpen} aria-controls={`${contentId}-${row.id}`}
                    aria-label={[row.label, row.chip, row.statusLabel].join(sep)}
                    onClick={() => setOpenRows((cur) => ({ ...cur, [row.id]: !rowOpen }))}
                    className="group/row -mx-[3px] flex min-h-7 w-[calc(100%+6px)] min-w-0 flex-wrap items-center gap-x-2 gap-y-1 rounded-control px-[3px] py-0.5 text-left transition-colors duration-100 hover:bg-hover-2 sm:flex-nowrap"
                  >
                    <span className="relative flex size-4 shrink-0 items-center justify-center text-ink-3">
                      <svg width="13" height="13" viewBox="0 0 24 24" fill={row.icon === "think" ? "currentColor" : "none"} stroke="currentColor" className={`transition-opacity duration-100 group-hover/row:opacity-0 ${rowOpen ? "opacity-0" : ""}`}>
                        {ICONS[row.icon]}
                      </svg>
                      <Chevron open={rowOpen} className={`absolute transition-[opacity,transform] duration-150 group-hover/row:opacity-100 ${rowOpen ? "opacity-100" : "opacity-0"}`} />
                    </span>
                    <span className="shrink-0 text-xs font-medium text-ink">{row.label}</span>
                    <span className={`shrink-0 text-xs ${row.status === "error" ? "text-red" : "text-ink-3"}`}>{row.statusLabel}</span>
                    {row.chip && (
                      <span title={row.chip} className={`inline-flex h-[22px] max-w-full min-w-0 flex-1 basis-36 cursor-pointer items-center truncate rounded-chip border border-line bg-field px-1.5 text-xs text-ink-2 transition-colors duration-100 hover:bg-hover-2 ${row.mono ? "font-mono" : ""}`}>
                        {row.chip}
                      </span>
                    )}
                  </button>
                  <div
                    id={`${contentId}-${row.id}`} inert={!rowOpen} aria-hidden={!rowOpen}
                    className="grid transition-[grid-template-rows,opacity] duration-300"
                    style={{ gridTemplateRows: rowOpen ? "1fr" : "0fr", opacity: rowOpen ? 1 : 0, transitionTimingFunction: "cubic-bezier(0.23, 1, 0.32, 1)" }}
                  >
                    <div className="min-h-0 overflow-hidden">
                      <div className="mt-0.5 mb-1 ml-2 flex flex-col gap-0.5 border-l border-line py-0.5 pl-3.5">{row.detail}</div>
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      </div>
    </div>
  );
}
