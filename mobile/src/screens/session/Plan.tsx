import { useCallback, useEffect, useState, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { approvePlan, loadPlan, revisePlan } from "../../api";
import { useMounted } from "../../hooks";
import { t } from "../../i18n";
import { Spinner } from "../../Icons";
import { isLongRich } from "../../logic/model.ts";
import { NOTE_MAX, isApproval, parsePlan, planVerdict, type Plan, type PlanAt } from "../../logic/session.ts";
import type { Reply, Verdict } from "../../logic/results.ts";
import type { Desk } from "../../nav";
import { Fold, Rich } from "../../Rich";
import { Sheet } from "../../Sheet";
import { Link, Note, Section, Txt, styles } from "../../ui";
import { AskPanel } from "../chat/AskPanel";
import { Composer } from "../chat/Composer";
import { DecideMark, VerdictNote, type Decide } from "../decision";

/** The plan that waits for the owner. */
export interface PlanView {
  plan: Plan | null;
  failed: boolean;
  /** Long, and not opened in this version. */
  unread: boolean;
  reload: () => void;
  /** Shown in full. */
  isOpen: boolean;
  open: () => void;
  close: () => void;
}
/** `stamp`: changes when there may be another plan. */
export function usePlan(at: PlanAt, stamp: string, waits: boolean): PlanView {
  const [loaded, setLoaded] = useState<{ version: string; plan: Plan | null } | null>(null);
  const [readText, setReadText] = useState<string | null>(null);
  const [isOpen, setOpen] = useState(false);
  const [tries, setTries] = useState(0);
  const mounted = useMounted();
  const { domain, id } = at;
  const version = `${stamp}|${tries}`;
  useEffect(() => {
    if (!waits) return;
    let current = true;
    void loadPlan({ domain, id }).then((reply) => {
      if (current && mounted.current) setLoaded({ version, plan: parsePlan(reply) });
    });
    return () => {
      current = false;
    };
  }, [waits, domain, id, version, mounted]);
  // A plan of an earlier version must not be approved by its look.
  const fresh = waits && loaded?.version === version ? loaded : null;
  const plan = fresh?.plan ?? null;
  return {
    plan,
    failed: fresh !== null && plan === null,
    unread: plan !== null && isLongRich(plan.text) && readText !== plan.text,
    reload: useCallback(() => setTries((n) => n + 1), []),
    isOpen: isOpen && plan !== null,
    open: () => {
      setReadText(plan?.text ?? null);
      setOpen(true);
    },
    close: useCallback(() => setOpen(false), []),
  };
}

const PlanFailed = ({ view }: { view: PlanView }) => (
  <Note tone="amber" action={<Link label={t.common.retry} onPress={view.reload} />}>
    {t.session.planFailed}
  </Note>
);
const PlanWarning = ({ plan }: { plan: Plan }) => (plan.warning ? <Note tone="amber">{plan.warning}</Note> : null);

/** The plan among the messages. */
export function PlanSection({ view }: { view: PlanView }): ReactNode {
  const { plan } = view;
  if (view.failed) return <PlanFailed view={view} />;
  if (!plan?.text) return null;
  return (
    <Section label={t.session.plan}>
      <PlanWarning plan={plan} />
      <Fold closed={isLongRich(plan.text)} onOpen={view.open}>
        <Rich text={plan.text} exact />
      </Fold>
    </Section>
  );
}
/** The whole plan above the page. */
export function PlanSheet({ view, active }: { view: PlanView; active: boolean }): ReactNode {
  const { plan } = view;
  return (
    <Sheet open={view.isOpen && active} onClose={view.close} title={t.session.plan} tall>
      {plan && (
        <>
          <PlanWarning plan={plan} />
          <Rich text={plan.text} selectable exact />
        </>
      )}
    </Sheet>
  );
}

/** Agree, ask for another one, or leave it. What is typed is a change to the plan, never a "yes". */
export function PlanBar({
  view,
  at,
  title,
  step,
  text,
  setText,
  desk,
  decide,
  brief,
  onLater,
  onFold,
}: {
  view: PlanView;
  at: PlanAt;
  title: string;
  /** Which one of several. */
  step?: string;
  text: string;
  setText: (text: string) => void;
  desk: Desk;
  decide: Decide;
  /** Shows the beginning of the plan here, for a page that does not show it itself. */
  brief?: boolean;
  onLater: () => void;
  onFold?: () => void;
}): ReactNode {
  const insets = useSafeAreaInsets();
  const [saidYes, setSaidYes] = useState(false);
  const { plan } = view;
  const note = text.trim();
  const tooLong = [...note].length > NOTE_MAX;
  const held = decide.busy !== null || decide.checking;

  const read = (reply: Reply): Verdict => {
    const verdict = planVerdict(reply);
    if (verdict.outcome === "changed") view.reload();
    if (verdict.outcome === "started") setText("");
    return verdict;
  };
  const approve = () => {
    if (!plan) return;
    // A long plan is opened before it can be agreed to.
    if (view.unread) view.open();
    else decide.run("approve", t.lock.approvePrompt, () => approvePlan(at, plan), read);
  };
  const revise = (change: string) => {
    if ([...change].length <= NOTE_MAX) decide.run("revise", null, () => revisePlan(at, change), read);
  };
  const type = (next: string) => {
    setSaidYes(false);
    setText(next);
  };
  const send = () => {
    if (isApproval(note)) setSaidYes(true);
    else revise(note);
  };

  if (decide.stage !== "idle") {
    return (
      <View style={[local.bar, { paddingBottom: insets.bottom + 14 }]}>
        <DecideMark decide={decide} />
      </View>
    );
  }
  let about: ReactNode = null;
  if (brief && view.failed) about = <PlanFailed view={view} />;
  else if (brief && !plan) about = <Spinner size={16} />;
  else if (brief && plan) {
    about = (
      <>
        <PlanWarning plan={plan} />
        <Txt size="small" tone="inkSoft" lines={4}>
          {plan.text}
        </Txt>
        <Link label={t.session.planShow} onPress={view.open} />
      </>
    );
  }
  const agree = { key: "approve", mark: "1", label: t.session.planApprove, onPress: approve };
  const rows = [
    { ...agree, description: view.unread ? t.session.planUnread : t.session.planApproveHint },
    {
      key: "other",
      mark: "2",
      label: t.session.planOther,
      description: t.session.planOtherHint,
      onPress: () => revise([t.session.planOtherNote, note].filter(Boolean).join("\n")),
    },
    { key: "later", mark: "3", label: t.session.planLater, description: t.session.planLaterHint, onPress: onLater },
  ];
  return (
    <Composer
      text={text}
      onText={type}
      placeholder={t.session.planChange}
      running={false}
      sending={held}
      held={tooLong}
      onSend={send}
      blocked={desk.canApprove ? null : t.task.viewOnly}
    >
      <VerdictNote decide={decide} waiting desk={desk} />
      {saidYes && <Note tone="amber">{t.session.planTyped}</Note>}
      {tooLong && <Note tone="amber">{t.session.noteLong(NOTE_MAX)}</Note>}
      <AskPanel
        question={t.session.planAsk(title)}
        hint={step ?? ""}
        rows={desk.canApprove ? rows : rows.slice(2)}
        held={held}
        onFold={onFold}
      >
        {about && <View style={local.about}>{about}</View>}
      </AskPanel>
    </Composer>
  );
}

const local = StyleSheet.create({
  bar: { paddingHorizontal: 16, paddingTop: 12 },
  about: { paddingHorizontal: 14, paddingBottom: 6, gap: 4 },
});
