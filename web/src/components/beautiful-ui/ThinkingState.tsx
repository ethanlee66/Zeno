// Beautiful UI (MIT), Copyright (c) 2026 Shane Levine.
// Upstream: 44a274e598395ab61e7c96c26fda2758780253b7; see README.md for integration changes.
import { useId, type ReactNode } from "react";
import { useT } from "../../i18n";

export default function ThinkingState({
  title, summary, working = false, expanded, onOpenChange, icon, children, className = "",
}: {
  title: string; summary?: string; working?: boolean; expanded: boolean;
  onOpenChange: (open: boolean) => void; icon?: ReactNode; children: ReactNode; className?: string;
}) {
  const contentId = useId();
  const sep = useT().misc.ariaSep;
  return (
    <div className={`flex w-full flex-col ${className}`}>
      <button
        type="button" aria-expanded={expanded} aria-label={`${title}${summary ? `${sep}${summary}` : ""}`}
        aria-controls={contentId} onClick={() => onOpenChange(!expanded)}
        className="-mx-1.5 flex w-fit max-w-full items-center gap-2 rounded-control px-1.5 py-1 transition-colors duration-100 hover:bg-hover-2"
      >
        {icon ? (
          <span className="flex shrink-0 transition-colors duration-200" style={{ color: working ? "var(--ink-2)" : "var(--ink-3)" }}>{icon}</span>
        ) : (
          <svg className="shrink-0" width="15" height="15" viewBox="0 0 24 24" fill={working ? "var(--ink-2)" : "var(--ink-3)"}>
            <path d="M12 2l2.4 7.2L22 12l-7.6 2.8L12 22l-2.4-7.2L2 12l7.6-2.8z" />
          </svg>
        )}
        <span role="status" className="contents">
          {working ? (
            <span
              className="bg-clip-text text-sm font-medium whitespace-nowrap text-transparent"
              style={{ backgroundImage: "linear-gradient(90deg, var(--ink-3) 35%, var(--ink) 50%, var(--ink-3) 65%)", backgroundSize: "200% 100%", animation: "shimmer-text 1.4s linear infinite" }}
            >
              {title}
            </span>
          ) : (
            <span className="text-sm font-medium whitespace-nowrap text-ink-2" style={{ animation: "fade-in 350ms ease-out both" }}>{title}</span>
          )}
        </span>
        {summary && <span className="truncate text-xs tabular-nums text-ink-3">{summary}</span>}
        <svg
          width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="var(--ink-3)" strokeWidth="2.2"
          strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" className="shrink-0 transition-transform duration-300"
          style={{ transform: expanded ? "rotate(180deg)" : "rotate(0)" }}
        >
          <path d="M6 9l6 6 6-6" />
        </svg>
      </button>

      <div
        id={contentId} inert={!expanded} aria-hidden={!expanded}
        className="grid transition-[grid-template-rows,opacity] duration-300"
        style={{ gridTemplateRows: expanded ? "1fr" : "0fr", opacity: expanded ? 1 : 0, transitionTimingFunction: "cubic-bezier(0.23, 1, 0.32, 1)" }}
      >
        <div className="min-h-0 overflow-hidden">
          <div className="relative mt-1 ml-[5px] pl-4">
            <span aria-hidden className="absolute bottom-1 left-[3px] top-[-6px] w-px bg-line" />
            <div className="flex flex-col gap-1.5 py-1">{children}</div>
          </div>
        </div>
      </div>
    </div>
  );
}
