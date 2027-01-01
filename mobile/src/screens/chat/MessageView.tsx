import { memo, useEffect, useMemo, useState, type ComponentProps, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import Animated, { FadeIn, FadeInDown, FadeOut } from "react-native-reanimated";
import native from "../../../modules/zeno-link/src/ZenoLink";
import { cardState, formatTraceDuration, t, toolTitle } from "../../i18n";
import { Icon, Spinner } from "../../Icons";
import { partsOf, type Ask, type Message, type Step } from "../../logic/chat.ts";
import { attachmentPath, type Attachment } from "../../logic/files.ts";
import { pickedOptions, splitChoices, type Choice } from "../../logic/choice.ts";
import type { Child } from "../../logic/children.ts";
import { findCard, type Card, type Snapshot } from "../../logic/model.ts";
import { routeOf } from "../../logic/spawns.ts";
import { countSteps, formatStepArgs, isWaitingStep, latestPlan, visibleSteps, waitingLink, type PlanItem, type TracePlan } from "../../logic/trace.ts";
import { animateLayout } from "../../motion";
import type { Route } from "../../nav";
import { Rich, openLink } from "../../Rich";
import { useTheme } from "../../theme";
import { useReveal } from "../../useReveal";
import { Dot, ItemCard, Link, Press, Txt, styles } from "../../ui";
import { FileRow } from "../files/FileRow";
import { Pictures } from "../files/Pictures";
import { DraftBox } from "./DraftBox";
import { HtmlViews } from "./HtmlViewCard";
import { SubagentList } from "./SubagentList";

function Fact({ icon, children }: { icon?: ReactNode; children: ReactNode }) {
  return (
    <View style={[styles.line, local.fact]}>
      {icon}
      <Txt size="small" tone="inkMuted" style={local.factText}>
        {children}
      </Txt>
    </View>
  );
}

const isPicture = (file: Attachment) => file.kind === "image" && Boolean(file.id);

function Documents({ files, session }: { files: Attachment[]; session: string }) {
  return files
    .filter((f) => !isPicture(f))
    .map((f, i) => <FileRow key={i} name={f.name} size={f.size} path={attachmentPath(session, f)} />);
}

const NONE: never[] = [];
function Bubble({
  text,
  files = NONE,
  session = "",
  hint,
}: {
  text: string;
  files?: Attachment[];
  session?: string;
  hint?: string;
}) {
  const c = useTheme();
  const images = files.filter(isPicture);
  return (
    <View style={local.right}>
      {images.length > 0 && <Pictures images={images} session={session} />}
      {(text || images.length < files.length) && (
        <View style={[local.bubble, { backgroundColor: c.brandBorder }]}>
          {text ? <Txt selectable prose>{text}</Txt> : null}
          <Documents files={files} session={session} />
        </View>
      )}
      {hint && (
        <Txt size="small" tone="inkMuted" style={styles.inset}>
          {hint}
        </Txt>
      )}
    </View>
  );
}
/** Sent into a reply that is being written, not taken in yet. */
export const Adding = ({ hint, ...said }: ComponentProps<typeof Bubble>): ReactNode => {
  // Subscribe to theme/locale context so cached row elements re-evaluate `t.chat.adding` on locale change.
  useTheme();
  return <Bubble {...said} hint={hint === undefined ? t.chat.adding : hint} />;
};

function StepMark({ step }: { step: Step }) {
  const c = useTheme();
  if (step.kind === "thinking") return <Dot color={c.inkMuted} size={5} />;
  switch (step.state) {
    case "running":
      return isWaitingStep(step) ? <Dot color={c.amberDot} size={6} /> : <Spinner size={14} />;
    case "failed":
      return <Icon name="close" size={14} color={c.danger} />;
    case "stopped":
      return <Dot color={c.inkMuted} size={5} />;
    case "ok":
      return <Icon name="check" size={14} color={c.inkMuted} />;
  }
}

function PlanMark({ status }: { status: PlanItem["status"] }) {
  const c = useTheme();
  switch (status) {
    case "done":
      return <Icon name="check" size={14} color={c.live} />;
    case "active":
      return <Spinner size={14} />;
    case "cancelled":
      return <Icon name="close" size={13} color={c.inkMuted} />;
    case "pending":
      return <Dot color={c.strong} size={6} />;
  }
}

/** Single live progress checklist from `update_steps` / `TodoWrite`, expanded while running and folded once settled. */
function PlanBox({ plan, running }: { plan: TracePlan; running: boolean }) {
  const c = useTheme();
  const [open, setOpen] = useState(running);
  useEffect(() => {
    if (!running) setOpen(false);
  }, [running]);
  const done = plan.items.filter((i) => i.status === "done").length;
  const active = plan.items.find((i) => i.status === "active");
  const head = [t.chat.progress(done, plan.items.length), active?.title].filter(Boolean).join(" · ");
  const toggle = () => {
    animateLayout(220);
    setOpen(!open);
  };
  return (
    <View style={[local.planBox, { borderColor: c.line, backgroundColor: c.card }]}>
      <Press onPress={toggle} expanded={open}>
        <View style={[styles.line, local.planHead]}>
          <Icon name="plan" size={14} color={c.inkSoft} />
          <Txt size="small" medium tone="inkSoft" lines={1} style={local.factText}>
            {head}
          </Txt>
          <View style={open && local.turned}>
            <Icon name="down" size={15} color={c.inkMuted} />
          </View>
        </View>
      </Press>
      {open && (
        <View style={local.planList}>
          {plan.items.map((item, idx) => (
            <View key={idx} style={[styles.line, local.planRow]}>
              <View style={local.stepMark}>
                <PlanMark status={item.status} />
              </View>
              <Txt
                size="small"
                tone={item.status === "active" ? "ink" : "inkMuted"}
                medium={item.status === "active"}
                style={[styles.shrink, item.status === "cancelled" && local.struck]}
              >
                {item.title}
              </Txt>
            </View>
          ))}
          {plan.truncated && (
            <Txt size="small" tone="inkMuted" style={local.planNote}>
              {t.chat.planTruncated}
            </Txt>
          )}
        </View>
      )}
    </View>
  );
}

function summarizeSteps(steps: readonly Step[]): string {
  const counts = countSteps(steps);
  const parts: string[] = [];
  if (counts.commands > 0) parts.push(t.chat.buckets.commands(counts.commands));
  if (counts.reads > 0) parts.push(t.chat.buckets.reads(counts.reads));
  if (counts.edits > 0) parts.push(t.chat.buckets.edits(counts.edits));
  if (counts.searches > 0) parts.push(t.chat.buckets.searches(counts.searches));
  if (counts.actions > 0) parts.push(t.chat.buckets.actions(counts.actions));
  if (!parts.length && counts.thoughts > 0) parts.push(t.chat.buckets.thoughts(counts.thoughts));
  if (!parts.length) parts.push(t.chat.steps(steps.length));
  if (counts.failed > 0) parts.push(t.chat.failedSteps(counts.failed));
  const dur = formatTraceDuration(counts.totalDurationMs);
  if (dur) parts.push(dur);
  return parts.join(" · ");
}

function StepRow({ step }: { step: Step }) {
  const c = useTheme();
  const [open, setOpen] = useState(false);
  const isThought = step.kind === "thinking";
  const hasDetail = isThought
    ? Boolean(step.output && (step.output.includes("\n") || step.output.length > 48 || step.output !== step.detail))
    : Boolean(step.args || step.output);
  const title = isThought ? t.chat.thought : toolTitle(step.tool);
  const dur = step.durationMs ? formatTraceDuration(step.durationMs) : "";
  const args = useMemo(() => (open && step.args ? formatStepArgs(step.args) : []), [open, step.args]);
  const toggle = () => {
    if (!hasDetail) return;
    animateLayout(200);
    setOpen(!open);
  };
  return (
    <View>
      <Press onPress={hasDetail ? toggle : undefined} expanded={hasDetail ? open : undefined}>
        <View style={[styles.line, local.step]}>
          <View style={local.stepMark}>
            <StepMark step={step} />
          </View>
          <Txt size="small" tone={step.state === "failed" ? "danger" : "inkSoft"}>
            {title}
          </Txt>
          <Txt size="small" tone="inkMuted" lines={1} style={styles.shrink}>
            {step.detail}
          </Txt>
          {dur ? (
            <Txt size="small" tone="inkMuted" style={styles.digits}>
              {dur}
            </Txt>
          ) : null}
          {hasDetail && (
            <View style={open && local.turned}>
              <Icon name="down" size={13} color={c.inkMuted} />
            </View>
          )}
        </View>
      </Press>
      {open && hasDetail && (
        <View style={[local.stepDetail, { backgroundColor: c.well }]}>
          {isThought && step.output ? (
            <Rich text={step.output} selectable />
          ) : (
            <>
              {args.map(([k, v]) => (
                <View key={k} style={local.argRow}>
                  <Txt size="small" medium tone="inkMuted">
                    {k}
                  </Txt>
                  <Txt size="small" mono tone="inkSoft" selectable>
                    {v}
                  </Txt>
                </View>
              ))}
              {step.output ? (
                <View style={local.argRow}>
                  <Txt size="small" medium tone={step.state === "failed" ? "danger" : "inkMuted"}>
                    {t.chat.output}
                  </Txt>
                  <Txt size="small" mono tone={step.state === "failed" ? "danger" : "inkSoft"} selectable>
                    {step.output}
                  </Txt>
                </View>
              ) : null}
            </>
          )}
        </View>
      )}
    </View>
  );
}

/** What Zeno did for the reply: one live checklist (if any) + one summary/live line, expandable per step. */
const Steps = memo(function Steps({ steps, running, failed }: { steps: Step[]; running: boolean; failed: boolean }) {
  const c = useTheme();
  const plan = useMemo(() => latestPlan(steps, running), [steps, running]);
  const shown = useMemo(() => visibleSteps(steps, Boolean(plan)), [steps, plan]);
  const hasFailedStep = shown.some((s) => s.state === "failed");
  const [open, setOpen] = useState(false);
  useEffect(() => {
    if (failed && hasFailedStep) setOpen(true);
  }, [failed, hasFailedStep]);
  if (!plan && !shown.length) return null;
  const current = running ? shown.findLast((s) => s.state === "running") : undefined;
  const liveLine = current
    ? [toolTitle(current.tool), current.detail].filter(Boolean).join(" · ")
    : summarizeSteps(shown);
  const link = current ? waitingLink(current) : null;
  const toggle = () => {
    animateLayout(220);
    setOpen(!open);
  };
  return (
    <View style={local.traceWrap}>
      {plan && <PlanBox plan={plan} running={running} />}
      {shown.length > 0 && (
        <View>
          <View style={[styles.line, local.live]}>
            <Press onPress={toggle} expanded={open} style={link ? local.factText : styles.shrink}>
              <View style={[styles.line, local.steps]}>
                {current && <StepMark step={current} />}
                <Txt size="small" tone="inkMuted" lines={1} style={local.factText}>
                  {liveLine}
                </Txt>
                <View style={open && local.turned}>
                  <Icon name="down" size={15} color={c.inkMuted} />
                </View>
              </View>
            </Press>
            {link && <Link label={t.chat.htmlOpen} onPress={() => openLink(link)} />}
          </View>
          {open && (
            <View style={[local.stepList, { borderLeftColor: c.line }]}>
              {shown.map((s) => (
                <StepRow key={s.id} step={s} />
              ))}
            </View>
          )}
        </View>
      )}
    </View>
  );
});

/** Something that was made during the reply and has a screen of its own. */
function Made({ title, state, waiting, onPress }: { title: string; state: string; waiting: boolean; onPress: () => void }) {
  const c = useTheme();
  return (
    <ItemCard onPress={onPress}>
      <View style={styles.itemBody}>
        <Txt medium lines={2}>
          {title || t.common.untitled}
        </Txt>
        <View style={styles.line}>
          {waiting && <Dot color={c.brand} />}
          <Txt size="small" tone="inkMuted">
            {state}
          </Txt>
        </View>
      </View>
      <Icon name="next" size={18} color={c.inkMuted} />
    </ItemCard>
  );
}

/** What became of the questions of a reply: a line for each once it is answered. Before that they stand above the input
 *  (`asking`), or are only listed where nothing can be sent. */
function Asked({ choices, answer, asking }: { choices: Choice[]; answer: string | null; asking: boolean }) {
  const c = useTheme();
  const picked = useMemo(() => (answer === null ? null : pickedOptions(answer, choices)), [answer, choices]);
  if (picked) {
    return choices.map((choice, i) => {
      const labels = picked[i]?.map((o) => o.label).join(t.chat.comma);
      return (
        <Fact key={i} icon={<Icon name="check" size={14} color={c.inkMuted} />}>
          {[choice.question, labels || t.chat.choiceAnswered].filter(Boolean).join(" · ")}
        </Fact>
      );
    });
  }
  if (asking) return null;
  return choices.map((choice, i) => (
    <View key={i} style={local.listed}>
      <Txt medium>{choice.question || t.chat.choice}</Txt>
      {choice.options.map((o) => (
        <Txt key={o.id} tone="inkSoft">
          {[`${o.id}. ${o.label}`, o.description].filter(Boolean).join(" · ")}
        </Txt>
      ))}
    </View>
  ));
}

function Report({ message, session = "", onOpen }: Pick<MessageProps, "message" | "session" | "onOpen">) {
  const [open, setOpen] = useState(false);
  return (
    <View style={styles.stack}>
      <Press
        expanded={open}
        onPress={() => {
          animateLayout(220);
          setOpen(!open);
        }}
      >
        <Fact>{[t.chat.report, ...message.helpers.map((h) => h.title)].filter(Boolean).join(" · ")}</Fact>
      </Press>
      {open && (
        <View style={styles.stack}>
          {message.helpers.length > 0 && (
            <View style={styles.wrap}>
              {message.helpers.map((h) => {
                const route = routeOf(h);
                return route && <Link key={h.id} label={h.title || t.common.untitled} onPress={() => onOpen(route)} />;
              })}
            </View>
          )}
          <Rich text={message.text} images={{ session, list: message.images, pending: false }} />
        </View>
      )}
    </View>
  );
}

/** News from the computer: its headline, and the task behind it. */
function Event({ message, onOpen }: { message: Message; onOpen: (r: Route) => void }) {
  const c = useTheme();
  const { about } = message;
  const lines = message.text
    .replaceAll("**", "")
    .split("\n")
    .map((l) => l.replace(/(^|· )#{1,6} /g, "$1"))
    .filter((l) => l.trim());
  return (
    <Press onPress={about ? () => onOpen({ kind: "card", id: about }) : undefined}>
      <View style={[styles.line, styles.inset]}>
        <View style={styles.shrink}>
          <Txt size="small" tone="inkMuted" lines={1}>
            {lines[0]}
          </Txt>
          {lines.length > 1 && (
            <Txt size="small" tone="inkSoft" lines={2}>
              {lines.slice(1).join(" · ")}
            </Txt>
          )}
        </View>
        {about && <Icon name="next" size={16} color={c.inkMuted} />}
      </View>
    </Press>
  );
}

const COPIED_MS = 1600;
const RISE = FadeInDown.springify().stiffness(380).damping(32);

export interface MessageProps {
  message: Message;
  data: Snapshot | null;
  /** What the owner wrote next, which answers a question of this one. */
  answer: string | null;
  onOpen: (r: Route) => void;
  /** The questions of this message are asked above the input. */
  asking?: boolean;
  /** The child topics of the chat, for the rows of what was handed out. */
  topics?: readonly Child[];
  /** Only for the last reply: sends the owner's message once more. */
  onSend: ((text: string) => void) | null;
  /** What to send again when the reply failed. */
  question: string | null;
  /** The chat the attachments belong to. */
  session?: string;
  /** Whether the phone has `operate` scope to edit drafts or stop sub-agents. */
  canEdit?: boolean;
  /** Fills the composer without sending (e.g. from `[data-reply]` inside an inline HTML page). */
  onPickReply?: (text: string) => void;
  /** Sends the question again with its files; takes the place of `onSend` with `question`. */
  onAgain?: () => void;
  /** Just sent: it comes up from the input. */
  fresh?: boolean;
}

/** Takes the reply along, as it was written. */
function Copy({ text }: { text: string }) {
  const c = useTheme();
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), COPIED_MS);
    return () => clearTimeout(timer);
  }, [copied]);
  const copy = () => {
    native.copyText(text);
    native.haptic("tick");
    setCopied(true);
  };
  const icon = copied ? "check" : "copy";
  return (
    <Press label={copied ? t.chat.copied : t.chat.copy} onPress={copy} slop={8} style={local.copy}>
      <Animated.View key={icon} entering={FadeIn.duration(140)} exiting={FadeOut.duration(90)} style={local.copyIcon}>
        <Icon name={icon} size={17} color={copied ? c.done : c.inkMuted} />
      </Animated.View>
    </Press>
  );
}

function Reply({
  message: m,
  data,
  answer,
  asking = false,
  topics = NONE,
  onOpen,
  onSend,
  question,
  session = "",
  canEdit = false,
  onPickReply,
  onAgain,
}: MessageProps) {
  const running = m.state === "running";
  const again = onAgain ?? (onSend && question ? () => onSend(question) : undefined);
  const images = m.files.filter(isPicture);
  const shown = useReveal(m.text, running);
  const { body, choices } = useMemo(() => splitChoices(shown.text, !shown.done), [shown.text, shown.done]);
  const parts = useMemo(() => partsOf(body, m.added), [body, m.added]);
  const inText = useMemo(
    () => ({ session, list: m.images, pending: !shown.done }),
    [session, m.images, shown.done],
  );
  const busy = m.steps.some((s) => s.state === "running");
  const waits = m.asks.some((a) => a.open);
  const askCard = (a: Ask) => (
    <Made
      key={a.id}
      title={toolTitle(a.tool)}
      state={t.chat.ask}
      waiting
      onPress={() => onOpen({ kind: "permission", id: a.id })}
    />
  );
  // From before topics; the list knows what became of it since the reply was written.
  const card = (made: Card) => {
    const now = (data && findCard(data, made.id)) ?? made;
    return (
      <Made
        key={made.id}
        title={now.title}
        state={cardState(now)}
        waiting={false}
        onPress={() => onOpen({ kind: "card", id: made.id, readOnly: true })}
      />
    );
  };
  return (
    <View style={local.reply}>
      <Steps steps={m.steps} running={running} failed={m.state === "failed"} />
      {parts.map((p, i) =>
        p.kind === "added" ? (
          <Bubble key={i} text={p.text} hint={t.chat.added} />
        ) : (
          <Rich key={i} text={p.text} images={inText} selectable />
        ),
      )}
      {images.length > 0 && <Pictures images={images} session={session} />}
      <Documents files={m.files} session={session} />
      <HtmlViews steps={m.steps} session={session} isNewest={answer === null} onPickReply={onPickReply} />
      {choices.length > 0 && <Asked choices={choices} answer={answer} asking={asking} />}
      {m.cards.map(card)}
      {m.drafts.map((d) => (
        <DraftBox key={d.id} draft={d} canEdit={canEdit} />
      ))}
      {m.helpers.length > 0 && (
        <SubagentList
          helpers={m.helpers}
          topics={topics}
          session={session}
          runId={m.runId}
          data={data}
          canStop={canEdit}
          onOpen={onOpen}
        />
      )}
      {m.asks.filter((a) => a.open).map(askCard)}
      {running && !busy && !waits && (
        <View style={[styles.line, local.thinking]} accessibilityLiveRegion="polite" accessibilityLabel={t.chat.thinking}>
          <Spinner size={14} />
          {!body && (
            <Txt size="small" tone="inkMuted">
              {t.chat.thinking}
            </Txt>
          )}
        </View>
      )}
      {shown.done && body !== "" && <Copy text={body} />}
      {m.state === "stopped" && <Fact>{t.chat.stopped}</Fact>}
      {m.state === "failed" && (
        <View>
          <Txt tone="danger">{m.error ? `${t.chat.failed}\n${m.error}` : t.chat.failed}</Txt>
          {again && <Link label={t.chat.retry} onPress={again} />}
        </View>
      )}
    </View>
  );
}

export const MessageView = memo(function MessageView(props: MessageProps): ReactNode {
  // Subscribe to theme/locale context so memoized rows re-render when the console locale changes.
  useTheme();
  const { message } = props;
  switch (message.role) {
    case "user":
      return (
        <Animated.View entering={props.fresh ? RISE : undefined}>
          <Bubble
            text={message.text}
            files={message.files}
            session={props.session}
            hint={message.relayed ? t.chat.relayed : undefined}
          />
        </Animated.View>
      );
    case "report":
      return <Report message={message} session={props.session} onOpen={props.onOpen} />;
    case "event":
      return <Event message={message} onOpen={props.onOpen} />;
    case "assistant":
      return <Reply {...props} />;
  }
});

const local = StyleSheet.create({
  right: { alignItems: "flex-end", gap: 4, paddingLeft: 44 },
  bubble: { borderRadius: 19, borderBottomRightRadius: 6, borderCurve: "continuous", paddingHorizontal: 14, paddingVertical: 7, gap: 4 },
  copy: { alignSelf: "flex-start" },
  copyIcon: { width: 32, height: 28, justifyContent: "center" },
  fact: { gap: 6, minHeight: 28, paddingHorizontal: 4 },
  factText: { flexShrink: 1 },
  reply: { gap: 8, paddingHorizontal: 4 },
  steps: { gap: 6, minHeight: 28 },
  live: { gap: 14 },
  traceWrap: { gap: 6 },
  planBox: { borderRadius: 12, borderCurve: "continuous", borderWidth: StyleSheet.hairlineWidth, paddingHorizontal: 10, paddingVertical: 6 },
  planHead: { gap: 6, minHeight: 24 },
  planList: { paddingTop: 4, gap: 4 },
  planRow: { gap: 8, alignItems: "flex-start" },
  planNote: { paddingLeft: 22 },
  struck: { textDecorationLine: "line-through" },
  turned: { transform: [{ rotate: "180deg" }] },
  stepList: { borderLeftWidth: 1, marginLeft: 6, paddingLeft: 12, paddingBottom: 4, gap: 2 },
  step: { minHeight: 26, gap: 6 },
  stepMark: { width: 14, alignItems: "center", paddingTop: 2 },
  stepDetail: { borderRadius: 10, borderCurve: "continuous", paddingHorizontal: 10, paddingVertical: 8, marginBottom: 6, gap: 6 },
  argRow: { gap: 2 },
  listed: { gap: 3 },
  thinking: { minHeight: 28 },
});
