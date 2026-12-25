import { useCallback, useEffect, useState, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { approvePlan, loadPlan, revisePlan } from "../../api";
import { useMounted } from "../../hooks";
import { t } from "../../i18n";
import { isLongRich, type Card } from "../../logic/model.ts";
import { NOTE_MAX, parsePlan, planVerdict, type Plan } from "../../logic/session.ts";
import type { Desk } from "../../nav";
import { Fold, Rich } from "../../Rich";
import { Link, Note, Section, Txt, styles } from "../../ui";
import type { TaskSession } from "../../useTaskSession";
import { Composer } from "../chat/Composer";
import { DecideBar, VerdictNote, type Decide, type Primary } from "../decision";

/** The plan that waits for the owner. */
export interface PlanView {
  plan: Plan | null;
  failed: boolean;
  /** Long, and not opened in this version. */
  unread: boolean;
  reload: () => void;
  markRead: () => void;
}
export function usePlan(card: Card, waits: boolean): PlanView {
  const [loaded, setLoaded] = useState<{ version: string; plan: Plan | null } | null>(null);
  const [readText, setReadText] = useState<string | null>(null);
  const [tries, setTries] = useState(0);
  const mounted = useMounted();
  const version = `${card.updatedAt}|${tries}`;
  useEffect(() => {
    if (!waits) return;
    let current = true;
    void loadPlan(card).then((reply) => {
      if (current && mounted.current) setLoaded({ version, plan: parsePlan(reply) });
    });
    return () => {
      current = false;
    };
    // `card` is a new object on every load; its version is what matters.
  }, [waits, card.id, version]);
  // A plan of an earlier version must not be approved by its look.
  const fresh = waits && loaded?.version === version ? loaded : null;
  const plan = fresh?.plan ?? null;
  return {
    plan,
    failed: fresh !== null && plan === null,
    unread: plan !== null && isLongRich(plan.text) && readText !== plan.text,
    reload: useCallback(() => setTries((n) => n + 1), []),
    markRead: () => setReadText(plan?.text ?? null),
  };
}

export function PlanSection({ view, onOpen }: { view: PlanView; onOpen: () => void }): ReactNode {
  const { plan } = view;
  if (view.failed) {
    return (
      <Note tone="amber" action={<Link label={t.common.retry} onPress={view.reload} />}>
        {t.session.planFailed}
      </Note>
    );
  }
  if (!plan?.text) return null;
  return (
    <Section label={t.session.plan}>
      <PlanWarning plan={plan} />
      <Fold closed={isLongRich(plan.text)} onOpen={onOpen}>
        <Rich text={plan.text} exact />
      </Fold>
    </Section>
  );
}

export function PlanWarning({ plan }: { plan: Plan }): ReactNode {
  return plan.warning ? <Note tone="amber">{plan.warning}</Note> : null;
}

/** Agree, or say what has to change. */
export function PlanBar({
  view,
  card,
  session,
  desk,
  decide,
  onRead,
}: {
  view: PlanView;
  card: Card;
  session: TaskSession;
  desk: Desk;
  decide: Decide;
  onRead: () => void;
}): ReactNode {
  const insets = useSafeAreaInsets();
  const [revising, setRevising] = useState(false);
  const { text, setText } = session;
  const note = text.trim();
  const tooLong = [...note].length > NOTE_MAX;

  const { plan } = view;
  const approve = () => {
    if (!plan) return;
    decide.run(
      "approve",
      t.lock.approvePrompt,
      () => approvePlan(card, plan),
      (reply) => {
        const verdict = planVerdict(reply);
        if (verdict.outcome === "changed") view.reload();
        return verdict;
      },
    );
  };
  const revise = () => {
    if (tooLong) return;
    decide.run(
      "revise",
      null,
      () => revisePlan(card, note),
      (reply) => {
        const verdict = planVerdict(reply);
        if (verdict.outcome === "started") {
          setText("");
          setRevising(false);
        }
        return verdict;
      },
    );
  };

  if (revising) {
    return (
      <Composer
        text={text}
        onText={setText}
        placeholder={t.session.planChange}
        running={false}
        sending={decide.busy !== null || decide.checking}
        onSend={revise}
      >
        <VerdictNote decide={decide} waiting desk={desk} />
        <View style={[styles.line, styles.inset, local.revise]}>
          <Txt size="small" tone={tooLong ? "amber" : "inkMuted"} style={styles.shrink}>
            {tooLong ? t.session.noteLong(NOTE_MAX) : t.session.planRevise}
          </Txt>
          <Link label={t.common.cancel} onPress={() => setRevising(false)} />
        </View>
      </Composer>
    );
  }
  const primary: Primary = view.unread
    ? { label: t.session.planRead, soft: true, onPress: onRead }
    : { label: t.session.planApprove, blocked: plan === null, onPress: approve };
  return (
    <View style={[local.bar, { paddingBottom: insets.bottom + 14 }]}>
      <VerdictNote decide={decide} waiting desk={desk} />
      {desk.canApprove ? (
        <DecideBar decide={decide} reject={t.session.planRevise} primary={primary} onReject={() => setRevising(true)} />
      ) : (
        <Txt tone="inkMuted" style={styles.centerText}>
          {t.task.viewOnly}
        </Txt>
      )}
    </View>
  );
}

const local = StyleSheet.create({
  bar: { paddingHorizontal: 16, paddingTop: 12, gap: 10 },
  revise: { minHeight: 32 },
});
