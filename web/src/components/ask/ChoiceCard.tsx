import { useState } from "react";
import { Check, CircleHelp, MessageSquareReply, Split } from "lucide-react";
import { useT } from "../../i18n";
import { cn } from "../../utils/cn";
import { chosenOptionIds, type ChoiceSpec } from "./choice";
import { DecisionCard, FoldButton, FoldedCard, StatusPill, type DecisionCardState } from "./DecisionCard";

export type ChoiceState = { kind: "open" } | { kind: "chosen"; ids: string[] } | { kind: "replied" };

/** The first message of the owner after the questions decides what was picked. */
export function choiceStateOf(specs: ChoiceSpec[], index: number, replyText?: string): ChoiceState {
  if (replyText === undefined) return { kind: "open" };
  const ids = chosenOptionIds(replyText, specs, index);
  return ids.length ? { kind: "chosen", ids } : { kind: "replied" };
}

const CARD_STATE: Record<ChoiceState["kind"], DecisionCardState> = { open: "pending", chosen: "done", replied: "muted" };

/** A question as it stands in the reply. It is answered in the panel above the message box (`QuestionPanel`). */
export function ChoiceCard({ choice, state, compact = false, fold = false }: {
  choice: ChoiceSpec; state: ChoiceState; compact?: boolean;
  /** Show the question as one row until clicked. */
  fold?: boolean;
}) {
  const ta = useT().ask, t = ta.choice;
  const [expanded, setExpanded] = useState(false);
  const chosen = state.kind === "chosen" ? state.ids : [];
  const picked = choice.options.filter((o) => chosen.includes(o.id));
  const title = choice.question || t.fallbackQuestion;

  if (fold && !expanded) {
    const [Icon, iconClass] = state.kind === "open" ? [CircleHelp, "text-amber-700"] as const : picked.length ? [Check, undefined] as const : [MessageSquareReply, "text-stone-400"] as const;
    const meta = state.kind === "open" ? t.pending : picked.length ? picked.map((o) => o.label).join(" · ") : t.replied;
    return <FoldedCard icon={Icon} iconClass={iconClass} title={title} meta={<span className="truncate" title={meta}>{meta}</span>} onOpen={() => setExpanded(true)} />;
  }

  const status = state.kind === "open"
    ? <StatusPill tone="pending">{t.pending}</StatusPill>
    : picked.length
      ? <StatusPill tone="success" icon={Check}>{t.chosen(chosen)}</StatusPill>
      : <StatusPill tone="muted" icon={MessageSquareReply}>{t.replied}</StatusPill>;
  return (
    <DecisionCard
      state={CARD_STATE[state.kind]}
      accent="amber"
      icon={Split}
      compact={compact}
      title={<span className="min-w-0 break-words">{title}</span>}
      status={fold ? <span className="inline-flex items-center gap-1">{status}<FoldButton label={ta.message.fold} onFold={() => setExpanded(false)} /></span> : status}
    >
      <ul className="mt-2.5 grid gap-1.5">
        {choice.options.map((o) => {
          const on = chosen.includes(o.id);
          return (
            <li
              key={o.id}
              className={cn(
                "flex w-full items-start gap-2.5 rounded-lg border px-3 py-2",
                on ? "border-emerald-300 bg-emerald-50/85" : "border-stone-200 bg-white/80",
                !on && state.kind !== "open" && "opacity-55",
              )}
            >
              <span className={cn("mt-px flex h-5 min-w-5 shrink-0 items-center justify-center rounded-md px-1 text-2xs font-semibold", on ? "bg-emerald-600 text-white" : "bg-amber-100 text-amber-800")}>
                {on ? <Check className="h-3 w-3 stroke-[2.8]" aria-hidden="true" /> : o.id}
              </span>
              <span className="min-w-0 flex-1">
                <span className="block text-sm font-medium text-stone-900">{o.label}</span>
                {o.description && <span className="mt-0.5 block text-xs leading-relaxed text-stone-500">{o.description}</span>}
              </span>
            </li>
          );
        })}
      </ul>
    </DecisionCard>
  );
}
