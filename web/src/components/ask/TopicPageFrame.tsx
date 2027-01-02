import type { ReactNode } from "react";
import { ArrowLeft } from "lucide-react";
import { useT } from "../../i18n";
import { Tooltip } from "../ui";

export const Notice = ({ children }: { children: ReactNode }) => <p className="py-8 text-center text-sm text-ink-3">{children}</p>;

/** A topic shown instead of the chat: its title bar, and the page below. */
export function PageFrame({ title, logo, meta, back, actions, children }: {
  title: string; logo?: ReactNode; meta?: ReactNode; back: ReactNode; actions?: ReactNode; children: ReactNode;
}) {
  return (
    <section aria-label={title} className="flex min-h-0 flex-1 flex-col">
      <header className="flex shrink-0 flex-wrap items-center gap-x-3 gap-y-1.5 border-b border-line bg-surface px-4 py-2 sm:px-6">
        <div className="flex min-w-0 flex-1 basis-60 items-center gap-2.5">
          {logo}
          <div className="min-w-0 flex-1">
            <div className="flex min-w-0 items-center gap-2">
              <h2 className="min-w-0 truncate text-base font-semibold text-ink" title={title}>{title}</h2>
              {meta}
            </div>
            {back}
          </div>
        </div>
        {actions && <div className="flex shrink-0 flex-wrap items-center gap-1.5">{actions}</div>}
      </header>
      {children}
    </section>
  );
}

export function BackLink({ label, onClick }: { label: string; onClick: () => void }) {
  const t = useT().ask.topics;
  return (
    <Tooltip content={t.backTip}>
      <button type="button" onClick={onClick} className="inline-flex max-w-full items-center gap-1 rounded text-xs text-ink-3 transition hover:text-ink focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none">
        <ArrowLeft className="h-3 w-3 shrink-0" aria-hidden="true" /><span className="truncate">{label}</span>
      </button>
    </Tooltip>
  );
}
