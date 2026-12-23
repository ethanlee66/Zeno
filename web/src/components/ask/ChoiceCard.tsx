import { useState } from "react";
import { motion } from "motion/react";
import { Check, MessageSquareReply, Split } from "lucide-react";
import { useT } from "../../i18n";
import { cn } from "../../utils/cn";
import { SPRING_POP } from "../../utils/motion";
import type { ChoiceOption, ChoiceSpec } from "./choice";
import { DecisionCard, FoldButton, FoldedCard, StatusPill, type DecisionCardState } from "./DecisionCard";

export type ChoiceState = { kind: "open" } | { kind: "chosen"; id: string } | { kind: "replied" };

const CARD_STATE: Record<ChoiceState["kind"], DecisionCardState> = { open: "pending", chosen: "done", replied: "muted" };

export function ChoiceCard({
  choice, state, clickable, compact = false, foldAnswered = false, onPick,
}: {
  choice: ChoiceSpec; state: ChoiceState; clickable: boolean; compact?: boolean;
  /** Show an answered question as one row until clicked. */
  foldAnswered?: boolean; onPick: (option: ChoiceOption) => void;
}) {
  const ta = useT().ask, t = ta.choice;
  const [expanded, setExpanded] = useState(false);
  const open = state.kind === "open";
  const chosenId = state.kind === "chosen" ? state.id : null;
  const status = state.kind === "open"
    ? <StatusPill tone="pending">{t.pending}</StatusPill>
    : state.kind === "chosen"
      ? <StatusPill tone="success" icon={Check}>{t.chosen(state.id)}</StatusPill>
      : <StatusPill tone="muted" icon={MessageSquareReply}>{t.replied}</StatusPill>;

  const foldable = foldAnswered && !open;
  if (foldable && !expanded) {
    const picked = choice.options.find((o) => o.id === chosenId);
    return (
      <FoldedCard
        icon={picked ? Check : MessageSquareReply} iconClass={picked ? undefined : "text-stone-400"} title={choice.question || t.fallbackQuestion}
        meta={<span className="truncate">{picked?.label ?? t.replied}</span>} onOpen={() => setExpanded(true)}
      />
    );
  }

  return (
    <DecisionCard
      state={CARD_STATE[state.kind]}
      accent="amber"
      icon={Split}
      compact={compact}
      title={<span className="min-w-0 break-words">{choice.question || t.fallbackQuestion}</span>}
      status={foldable ? <span className="inline-flex items-center gap-1">{status}<FoldButton label={ta.message.fold} onFold={() => setExpanded(false)} /></span> : status}
    >
      <div className="mt-2.5 grid gap-1.5">
        {choice.options.map((o) => {
          const picked = chosenId === o.id;
          const enabled = open && clickable;
          return (
            <motion.button
              key={o.id}
              type="button"
              disabled={!enabled}
              whileTap={enabled ? { scale: 0.985 } : undefined}
              onClick={() => onPick(o)}
              className={cn(
                "flex w-full items-start gap-2.5 rounded-lg border px-3 py-2 text-left transition-[background-color,border-color,opacity,box-shadow] duration-200",
                picked ? "border-emerald-300 bg-emerald-50/85 shadow-[0_1px_4px_rgba(16,185,129,0.1)]" : "border-stone-200 bg-white/80",
                enabled ? "cursor-pointer hover:border-amber-300 hover:bg-amber-50/60" : "cursor-default",
                !enabled && !picked && "opacity-55",
              )}
            >
              <span className={cn("mt-px flex h-5 min-w-5 shrink-0 items-center justify-center rounded-md px-1 text-2xs font-semibold transition-colors duration-200", picked ? "bg-emerald-600 text-white" : "bg-amber-100 text-amber-800")}>
                {picked ? (
                  <motion.span
                    key="check"
                    initial={{ scale: 0.5, rotate: -18, opacity: 0 }}
                    animate={{ scale: 1, rotate: 0, opacity: 1 }}
                    transition={SPRING_POP}
                    className="inline-flex items-center justify-center"
                  >
                    <Check className="h-3 w-3 stroke-[2.8]" />
                  </motion.span>
                ) : o.id}
              </span>
              <span className="min-w-0 flex-1">
                <span className="block text-sm font-medium text-stone-900">{o.label}</span>
                {o.description && <span className="mt-0.5 block text-xs leading-relaxed text-stone-500">{o.description}</span>}
              </span>
            </motion.button>
          );
        })}
      </div>
    </DecisionCard>
  );
}
