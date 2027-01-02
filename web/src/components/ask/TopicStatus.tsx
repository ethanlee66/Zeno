import { useT } from "../../i18n";
import { cn } from "../../utils/cn";
import { RunningSpinner } from "../ui";
import type { TopicStatus } from "./childTopics";

const DOT: Record<Exclude<TopicStatus, "running">, string> = {
  queued: "border border-stone-400 bg-transparent", needs_owner: "bg-amber-500", result: "bg-emerald-500", done: "bg-stone-300",
  failed: "bg-rose-500", stopped: "bg-stone-400", expired: "bg-stone-300",
};
const TEXT: Record<TopicStatus, string> = {
  queued: "text-stone-500", running: "text-brand-ink", needs_owner: "font-medium text-amber-800", result: "font-medium text-emerald-700",
  done: "text-stone-400", failed: "font-medium text-rose-700", stopped: "text-stone-400", expired: "text-stone-400",
};

/** Decorative: the state is always written next to it, or given as the `label` of a dot that stands alone. */
export function TopicDot({ status, label, className }: { status: TopicStatus; label?: string; className?: string }) {
  const name = useT().ask.topics.state[status];
  if (status === "running") return <RunningSpinner label={label ?? name} size="sm" className={className} />;
  return <span {...(label ? { role: "img", "aria-label": label } : { "aria-hidden": true })} className={cn("inline-flex size-2 shrink-0 rounded-full", DOT[status], className)} />;
}

/** `text`: says more than the name of the status. */
export function TopicStateText({ status, text, className }: { status: TopicStatus; text?: string | null; className?: string }) {
  const name = useT().ask.topics.state[status];
  return <span className={cn("shrink-0 whitespace-nowrap text-xs", TEXT[status], className)}>{text ?? name}</span>;
}
