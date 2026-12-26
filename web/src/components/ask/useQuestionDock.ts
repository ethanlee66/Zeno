import { useState } from "react";
import { useT } from "../../i18n";
import type { ToastFn } from "../../utils/useTodoActions";
import { choiceAnswerText, isApprovalWord, type ChoiceAnswer, type ChoiceSpec } from "./choice";
import { usePlanApproval, type PlanTopic } from "./usePlanApproval";

export type PlanAction = "approve" | "rethink" | "later";
export const PLAN_ACTIONS: PlanAction[] = ["approve", "rethink", "later"];

export type DockStep =
  | { kind: "choice"; key: string; index: number; spec: ChoiceSpec }
  | { kind: "plan"; key: string; topic: PlanTopic };

export interface QuestionDockOptions {
  /** The latest unanswered questions of the reply `id`. */
  question: { id: string; specs: ChoiceSpec[] } | null;
  plans: PlanTopic[];
  /** Content of the message box below the panel; it is sent along with the picked options. */
  text: string;
  clearText: () => void;
  hasAttachments?: boolean;
  /** Something in the message box is not ready to be sent yet. */
  blocked?: boolean;
  sendReply?: (text: string) => void;
  /** A plan was approved or sent back. */
  onPlanAnswered: () => void;
  onToast?: ToastFn;
}

interface Answers { id: string; list: ChoiceAnswer[]; done: Set<number>; }

const freshAnswers = (id: string, specs: ChoiceSpec[]): Answers =>
  ({ id, list: specs.map((s) => ({ ids: s.options.filter((o) => o.selected).map((o) => o.id), note: "" })), done: new Set() });

const planKey = (id: string) => `plan:${id}`;
const choiceKey = (id: string, index: number) => `choice:${id}:${index}`;

/** What waits for the owner above the message box: the questions of the latest reply, then plans to approve; one at a time. */
export function useQuestionDock({
  question, plans, text, clearText, hasAttachments = false, blocked = false, sendReply, onPlanAnswered, onToast,
}: QuestionDockOptions) {
  const t = useT().ask.plan;
  const [stored, setStored] = useState<Answers | null>(null);
  const [stepKey, setStepKey] = useState<string | null>(null);
  const [collapsed, setCollapsed] = useState(false);
  /** Plans answered or left for later; one that comes back as a new plan is shown again. */
  const [aside, setAside] = useState<string[]>([]);
  const [hint, setHint] = useState<string | null>(null);

  if (aside.some((id) => !plans.some((p) => p.id === id))) setAside(aside.filter((id) => plans.some((p) => p.id === id)));

  const answers = question ? (stored?.id === question.id ? stored : freshAnswers(question.id, question.specs)) : null;
  const steps: DockStep[] = [
    ...(question?.specs ?? []).map((spec, index): DockStep => ({ kind: "choice", key: choiceKey(question!.id, index), index, spec })),
    ...plans.filter((p) => !aside.includes(p.id)).map((topic): DockStep => ({ kind: "plan", key: planKey(topic.id), topic })),
  ];
  const firstOpen = steps.find((s) => s.kind === "plan" || !answers?.done.has(s.index));
  const step = steps.find((s) => s.key === stepKey) ?? firstOpen ?? null;
  const at = step ? steps.indexOf(step) : -1;
  const approval = usePlanApproval(step?.kind === "plan" ? step.topic : null, onToast);

  const go = (key: string | null) => { setStepKey(key); setHint(null); };

  /** Records the answer to question `index`; the last one sends them all. */
  const answer = (index: number, given: ChoiceAnswer) => {
    if (!question || !answers || blocked) return;
    const list = answers.list.map((a, i) => (i === index ? given : a));
    const done = new Set(answers.done).add(index);
    const next = question.specs.findIndex((_, i) => !done.has(i));
    setStored({ id: question.id, list, done });
    if (next === -1) { go(null); sendReply?.(choiceAnswerText(question.specs, list)); return; }
    clearText();
    go(choiceKey(question.id, next));
  };

  const toggle = (index: number, id: string) => {
    if (!question || !answers) return;
    const list = answers.list.map((a, i) => (i !== index ? a : { ...a, ids: a.ids.includes(id) ? a.ids.filter((x) => x !== id) : [...a.ids, id] }));
    setStored({ ...answers, list });
  };

  const settlePlan = (id: string) => { setAside((prev) => [...prev, id]); go(null); };
  const revise = async (topic: PlanTopic, note: string, typed: boolean) => {
    if (!(await approval.revise(note))) return;
    if (typed) clearText();
    settlePlan(topic.id);
    onPlanAnswered();
  };

  const planAction = async (action: PlanAction) => {
    if (step?.kind !== "plan" || approval.busy) return;
    const note = text.trim();
    setHint(null);
    if (action === "later") { settlePlan(step.topic.id); return; }
    if (action === "rethink") { await revise(step.topic, note && !isApprovalWord(note) ? note : t.rethinkNote, Boolean(note)); return; }
    if (!(await approval.approve(isApprovalWord(note) ? "" : note))) return;
    if (note) clearText();
    settlePlan(step.topic.id);
    onPlanAnswered();
  };

  /** Clicked or pressed option `id` of the current step. */
  const pick = (id: string) => {
    if (step?.kind === "plan") { void planAction(id as PlanAction); return; }
    if (step?.kind !== "choice") return;
    if (step.spec.multi) toggle(step.index, id);
    else answer(step.index, { ids: [id], note: text.trim() });
  };

  /** Sends the ticked options together with the typed text. */
  const confirm = () => {
    if (step?.kind === "choice" && answers) answer(step.index, { ids: answers.list[step.index].ids, note: text.trim() });
  };

  /** The message box was submitted; false = nothing is asked, send it as a normal message. */
  const submitText = (): boolean => {
    const note = text.trim();
    if (!step || collapsed || !note) return false;
    if (step.kind === "choice") {
      if (step.spec.multi) confirm();
      else answer(step.index, { ids: [], note });
      return true;
    }
    if (isApprovalWord(note)) setHint(t.typedApproval);
    else if (hasAttachments) setHint(t.textOnly);
    else if (!approval.busy) void revise(step.topic, note, true);
    return true;
  };

  /** Brings the plan of a child topic up, also one that was left for later. */
  const showPlan = (id: string) => {
    setAside((prev) => prev.filter((x) => x !== id));
    setCollapsed(false);
    go(planKey(id));
  };

  return {
    step, index: at, total: steps.length, collapsed, setCollapsed, hint, approval, blocked,
    picked: step?.kind === "choice" ? answers?.list[step.index].ids ?? [] : [],
    /** Another question follows this one before anything is sent. */
    more: step?.kind === "choice" && Boolean(question?.specs.some((_, i) => i !== step.index && !answers?.done.has(i))),
    move: (by: 1 | -1) => { const next = steps[at + by]; if (next) go(next.key); },
    pick, confirm, submitText, showPlan,
  };
}

export type QuestionDock = ReturnType<typeof useQuestionDock>;
