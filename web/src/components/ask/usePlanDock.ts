import { useMemo } from "react";
import type { ToastFn } from "../../utils/useTodoActions";
import { useT } from "../../i18n";
import type { AgentSessionController } from "../session/useAgentSession";
import type { PlanTopic } from "./usePlanApproval";
import { useQuestionDock } from "./useQuestionDock";

/** Puts the plan a session waits with above that session's own message box; what is typed there goes to the plan first. */
export function usePlanDock({ session, plan, onAnswered, onToast }: {
  session: AgentSessionController; plan: PlanTopic | null; onAnswered: () => void; onToast?: ToastFn;
}) {
  const t = useT().ask.plan;
  const plans = useMemo(() => (plan ? [plan] : []), [plan]);
  const { text, setText, submit, att } = session;
  const asked = useQuestionDock({
    question: null, plans, text, clearText: () => setText(""), hasAttachments: att.hasUserUploads,
    onPlanAnswered: onAnswered, onToast,
  });
  // The message box holds another message while one is being changed: the plan waits.
  const dock = session.edit ? { ...asked, step: null } : asked;
  const controller: AgentSessionController = {
    ...session,
    submit: async (action, suggestion, again) => {
      if (action !== "interrupt" && !suggestion && !again && !session.edit && dock.submitText()) return;
      await submit(action, suggestion, again);
    },
  };
  return { dock, controller, placeholder: dock.step && !dock.collapsed ? t.placeholder : undefined };
}
