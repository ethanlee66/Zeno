import { useRef, useState } from "react";
import { Check, FileText, KeyRound, Pencil, Shield, type LucideIcon } from "lucide-react";
import { ChannelIcon } from "../BrandIcons";
import { useInViewOnce } from "../../hooks/useInViewOnce";
import type { SiteCopy } from "../../i18n/copy";
import { cn } from "../../utils/cn";

const PILLAR_ICONS = [FileText, Shield, KeyRound];

function PillarRow({
  pillar,
  icon: Icon,
}: {
  pillar: SiteCopy["control"]["pillars"][number];
  icon: LucideIcon;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const lit = useInViewOnce(ref, "0px 0px -30% 0px");

  return (
    <div
      ref={ref}
      className={cn(
        "grid gap-3 py-8 transition-opacity duration-500 motion-reduce:transition-none lg:grid-cols-2 lg:gap-12 lg:py-10",
        !lit && "motion-safe:opacity-[.28]"
      )}
    >
      <div className="flex items-start gap-3">
        <Icon className="mt-1 h-6 w-6 shrink-0 text-brand" aria-hidden="true" />
        <h3 className="section-heading text-2xl font-semibold text-ink">{pillar.title}</h3>
      </div>
      <p className="text-base text-ink-secondary">{pillar.body}</p>
    </div>
  );
}

export function ControlSection({ copy }: { copy: SiteCopy["control"] }) {
  const [approved, setApproved] = useState(false);
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(copy.gateDraft);

  // Reset local preview draft if locale switches
  const activeText = editing ? draft : copy.gateDraft;

  return (
    <section id="security" className="border-b border-line-subtle">
      <div className="mx-auto max-w-6xl px-4 py-16 sm:px-8 sm:py-24">
        <div className="max-w-2xl">
          <h2 className="section-heading text-2xl font-bold text-ink sm:text-3xl">
            {copy.heading}
          </h2>
          <p className="mt-3 text-base text-ink-secondary">{copy.subheading}</p>
        </div>

        {/* Interactive Approval Gate Card (Single bordered stage) */}
        <div className="mt-10 rounded-2xl border border-app-draft-border bg-app-draft p-5 sm:p-7">
          <div className="flex flex-wrap items-center justify-between gap-2 border-b border-app-draft-border pb-3.5">
            <div className="flex items-center gap-2 text-sm font-semibold text-ink">
              <ChannelIcon kind="feishu" size={16} />
              <span>{copy.gateTitle}</span>
            </div>
            <span
              className={cn(
                "inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-xs font-medium",
                approved
                  ? "border border-ok-border bg-ok-bg text-ok"
                  : "border border-warn-border bg-warn-bg text-warn"
              )}
            >
              <span
                className={cn(
                  "h-1.5 w-1.5 rounded-full",
                  approved ? "bg-ok" : "bg-warn"
                )}
                aria-hidden="true"
              />
              {approved ? copy.gateDone : copy.gateChannel}
            </span>
          </div>

          {editing ? (
            <div className="mt-3.5">
              <label htmlFor="gate-draft-input" className="sr-only">
                {copy.gateTitle}
              </label>
              <textarea
                id="gate-draft-input"
                rows={3}
                value={draft}
                onChange={(e) => {
                  setDraft(e.target.value);
                  setApproved(false);
                }}
                className="w-full rounded-xl border border-line-strong bg-elevated p-3 text-sm text-ink"
              />
            </div>
          ) : (
            <p className="mt-3.5 text-base leading-relaxed text-ink">
              {activeText}
            </p>
          )}

          <div className="mt-5 flex flex-wrap items-center justify-between gap-3 border-t border-app-draft-border pt-3.5">
            <span className="text-xs text-ink-muted">{copy.gateWaiting}</span>

            <div className="flex flex-wrap items-center gap-2">
              <button
                type="button"
                onClick={() => {
                  if (!editing) setDraft(copy.gateDraft);
                  setEditing((prev) => !prev);
                  setApproved(false);
                }}
                className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-line bg-elevated px-3 text-xs font-medium text-ink-secondary transition-colors hover:bg-pill hover:text-ink"
              >
                <Pencil className="h-3.5 w-3.5" aria-hidden="true" />
                <span>{copy.gateSecondary}</span>
              </button>

              <button
                type="button"
                onClick={() => {
                  setEditing(false);
                  setApproved((prev) => !prev);
                }}
                className={cn(
                  "inline-flex h-8 items-center gap-1.5 rounded-lg px-3.5 text-xs font-medium transition-colors",
                  approved
                    ? "bg-ok text-on-brand"
                    : "bg-brand text-on-brand hover:bg-brand-hover"
                )}
              >
                <Check className="h-3.5 w-3.5" aria-hidden="true" />
                <span>{copy.gatePrimary}</span>
                <kbd className="ml-0.5 font-mono text-xs opacity-85">⌘⇧C</kbd>
              </button>
            </div>
          </div>
        </div>

        <div className="mt-12 divide-y divide-line border-y border-line">
          {copy.pillars.map((pillar, idx) => (
            <PillarRow key={pillar.title} pillar={pillar} icon={PILLAR_ICONS[idx] ?? Shield} />
          ))}
        </div>
      </div>
    </section>
  );
}
