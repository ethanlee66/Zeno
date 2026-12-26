import { useEffect, useState, type ReactNode } from "react";
import { t } from "../../i18n";
import { plansOf, type Child } from "../../logic/children.ts";
import type { Desk, Route } from "../../nav";
import { useDecide } from "../decision";
import { PlanBar, PlanSheet, usePlan } from "../session/Plan";
import { AskFolded } from "./AskPanel";

type Waiting = ReturnType<typeof plansOf>[number];
/** Plans the owner has left for later or decided on; they do not open by themselves again. */
const putAside = new Set<string>();
const keyOf = (c: Child): string => `${c.id}|${c.updatedAt}`;

export interface ChatPlans {
  /** The one that is asked about now. */
  open: Waiting | null;
  waiting: Waiting[];
  show: (child: Child | null) => void;
  /** Goes on to the next one. */
  leave: (child: Child) => void;
}
/** The plans of a chat's child topics. One opens by itself, but never in place of what the owner is `writing`, and not
 *  before a running reply or an open question is `over`. */
export function useChatPlans(children: readonly Child[], writing: boolean, over: boolean): ChatPlans {
  const waiting = plansOf(children);
  const [open, setOpen] = useState<Waiting | null>(null);
  const next = waiting.find((c) => !putAside.has(keyOf(c)));
  const nextKey = next ? keyOf(next) : "";
  useEffect(() => {
    if (!next || open) return;
    // It stays a line above the input, also once the input is empty again.
    if (writing) putAside.add(keyOf(next));
    else if (over) setOpen(next);
    // `next` is a new object on every render.
  }, [nextKey, open, writing, over]);
  return {
    open: open && (waiting.find((c) => c.id === open.id) ?? open),
    waiting,
    show: (child) => setOpen(child ? (waiting.find((c) => c.id === child.id) ?? null) : null),
    leave: (child) => {
      putAside.add(keyOf(child));
      setOpen(null);
    },
  };
}

export const PlansFolded = ({ plans }: { plans: ChatPlans }): ReactNode =>
  plans.waiting.map((c) => (
    <AskFolded key={c.id} text={t.session.planAsk(c.title)} label={t.chat.viewPlan} onOpen={() => plans.show(c)} />
  ));

/** Decides on the plan of a child topic without leaving the chat. */
export function ChatPlan({
  child,
  plans,
  desk,
  route,
  active,
  onDecided,
}: {
  child: Waiting;
  plans: ChatPlans;
  desk: Desk;
  route: Route;
  active: boolean;
  /** Something about it changed on the computer. */
  onDecided: () => void;
}): ReactNode {
  const at = { domain: child.domain, id: child.taskId };
  const view = usePlan(at, child.updatedAt, true);
  const decide = useDecide(desk, route);
  const [text, setText] = useState("");
  const { verdict, stage, busy } = decide;
  const { close } = view;
  useEffect(() => {
    if (!verdict) return;
    close();
    onDecided();
  }, [verdict, close, onDecided]);
  const index = plans.waiting.findIndex((c) => c.id === child.id);
  const isOver = verdict?.outcome === "started" || index < 0;
  useEffect(() => {
    // The answer first plays to its end.
    if (isOver && stage === "idle" && busy === null) plans.leave(child);
    // `plans` is new on every render.
  }, [isOver, stage, busy]);
  return (
    <>
      <PlanBar
        view={view}
        at={at}
        title={child.title || t.chat.newTopic}
        step={plans.waiting.length > 1 && index >= 0 ? t.chat.choiceStep(index + 1, plans.waiting.length) : undefined}
        text={text}
        setText={setText}
        desk={desk}
        decide={decide}
        brief
        onLater={() => plans.leave(child)}
        onFold={() => plans.leave(child)}
      />
      <PlanSheet view={view} active={active} />
    </>
  );
}
