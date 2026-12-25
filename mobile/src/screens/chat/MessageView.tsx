import { memo, useEffect, useMemo, useState, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import Animated, { FadeIn, FadeInDown, FadeOut } from "react-native-reanimated";
import native from "../../../modules/zeno-link/src/ZenoLink";
import { cardState, groupState, t, toolTitle } from "../../i18n";
import { Icon, Spinner } from "../../Icons";
import { partsOf, type Ask, type Message, type Step } from "../../logic/chat.ts";
import { attachmentPath, type Attachment } from "../../logic/files.ts";
import { chosenOption, splitChoice, type Choice } from "../../logic/choice.ts";
import { findCard, isWaiting, type Card, type Group, type Snapshot } from "../../logic/model.ts";
import { animateLayout } from "../../motion";
import type { Route } from "../../nav";
import { Rich } from "../../Rich";
import { useTheme } from "../../theme";
import { useReveal } from "../../useReveal";
import { Dot, ItemCard, Link, Press, Txt, styles } from "../../ui";
import { FileRow } from "../files/FileRow";
import { Pictures } from "../files/Pictures";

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
export const Adding = ({ text, hint = t.chat.adding }: { text: string; hint?: string }): ReactNode => (
  <Bubble text={text} hint={hint} />
);

function StepMark({ step }: { step: Step }) {
  const c = useTheme();
  switch (step.state) {
    case "running":
      return <Spinner size={14} />;
    case "failed":
      return <Icon name="close" size={14} color={c.danger} />;
    case "stopped":
      return <Dot color={c.inkMuted} size={5} />;
    case "ok":
      return <Icon name="check" size={14} color={c.inkMuted} />;
  }
}

/** What Zeno did for the reply: one line, the single steps on demand. */
function Steps({ steps, running }: { steps: Step[]; running: boolean }) {
  const c = useTheme();
  const [open, setOpen] = useState(false);
  if (!steps.length) return null;
  const current = running ? steps.findLast((s) => s.state === "running") : undefined;
  const failed = steps.filter((s) => s.state === "failed").length;
  const total = [t.chat.steps(steps.length), failed > 0 && t.chat.failedSteps(failed)].filter(Boolean).join(" · ");
  const toggle = () => {
    animateLayout(220);
    setOpen(!open);
  };
  return (
    <View>
      <Press onPress={toggle} expanded={open}>
        <View style={[styles.line, local.steps]}>
          {current && <Spinner size={14} />}
          <Txt size="small" tone="inkMuted" lines={1} style={local.factText}>
            {current ? toolTitle(current.tool) : total}
          </Txt>
          <View style={open && local.turned}>
            <Icon name="down" size={15} color={c.inkMuted} />
          </View>
        </View>
      </Press>
      {open && (
        <View style={[local.stepList, { borderLeftColor: c.line }]}>
          {steps.map((s) => (
            <View key={s.id} style={[styles.line, local.step]}>
              <View style={local.stepMark}>
                <StepMark step={s} />
              </View>
              <Txt size="small" tone="inkSoft">
                {toolTitle(s.tool)}
              </Txt>
              <Txt size="small" tone="inkMuted" lines={1} style={styles.shrink}>
                {s.detail}
              </Txt>
            </View>
          ))}
        </View>
      )}
    </View>
  );
}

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

function Options({ choice, answer, onPick }: { choice: Choice; answer: string | null; onPick: ((text: string) => void) | null }) {
  const c = useTheme();
  const picked = answer === null ? null : chosenOption(answer, choice);
  return (
    <View style={styles.stack}>
      <Txt medium>{choice.question || t.chat.choice}</Txt>
      {choice.options.map((o) => {
        const isPicked = o.id === picked;
        const pick = onPick && (() => onPick(t.chat.choiceReply(o.id, o.label)));
        return (
          <Press key={o.id} onPress={pick ?? undefined} selected={isPicked}>
            {(pressed) => (
              <View
                style={[
                  local.option,
                  { backgroundColor: pressed ? c.held : c.card, borderColor: isPicked ? c.brand : c.line },
                  !pick && !isPicked && local.faded,
                ]}
              >
                <Txt tone="inkMuted" medium>
                  {o.id}
                </Txt>
                <View style={styles.fill}>
                  <Txt medium>{o.label}</Txt>
                  {o.description ? (
                    <Txt size="small" tone="inkMuted">
                      {o.description}
                    </Txt>
                  ) : null}
                </View>
                {isPicked && <Icon name="check" size={18} color={c.brandInk} />}
              </View>
            )}
          </Press>
        );
      })}
    </View>
  );
}

function Report({ message }: { message: Message }) {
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
      {open && <Rich text={message.text} />}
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
  /** The owner's next message, which answers a question of this one. */
  answer: string | null;
  onOpen: (r: Route) => void;
  /** Only for the last reply: picks an option, or sends the owner's message once more. */
  onSend: ((text: string) => void) | null;
  /** What to send again when the reply failed. */
  question: string | null;
  /** The chat the attachments belong to. */
  session?: string;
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

function Reply({ message: m, data, answer, onOpen, onSend, question, session = "", onAgain }: MessageProps) {
  const running = m.state === "running";
  const again = onAgain ?? (onSend && question ? () => onSend(question) : undefined);
  const images = m.files.filter(isPicture);
  const shown = useReveal(m.text, running);
  const { body, choice } = useMemo(() => splitChoice(shown.text, !shown.done), [shown.text, shown.done]);
  const parts = useMemo(() => partsOf(body, m.added), [body, m.added]);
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
  // The list knows what became of a card since the reply was written.
  const card = (made: Card) => {
    const now = (data && findCard(data, made.id)) ?? made;
    return (
      <Made
        key={made.id}
        title={now.title}
        state={cardState(now)}
        waiting={isWaiting(now)}
        onPress={() => onOpen({ kind: "card", id: made.id })}
      />
    );
  };
  const group = (made: Group) => {
    const now = data?.groups.find((g) => g.id === made.id) ?? made;
    return (
      <Made
        key={made.id}
        title={now.title}
        state={`${t.group.count(now.children.length)} · ${groupState(now.status)}`}
        waiting={now.status === "pending"}
        onPress={() => onOpen({ kind: "group", id: made.id })}
      />
    );
  };
  return (
    <View style={local.reply}>
      <Steps steps={m.steps} running={running} />
      {parts.map((p, i) =>
        p.kind === "added" ? <Bubble key={i} text={p.text} hint={t.chat.added} /> : <Rich key={i} text={p.text} selectable />,
      )}
      {images.length > 0 && <Pictures images={images} session={session} />}
      <Documents files={m.files} session={session} />
      {choice && <Options choice={choice} answer={answer} onPick={answer === null ? onSend : null} />}
      {m.groups.map(group)}
      {m.cards.map(card)}
      {m.drafts.map((d) => (
        <View key={d.id} style={local.draft}>
          <Txt size="small" tone="inkMuted">
            {`${t.chat.draft(d.to)} · ${t.chat.draftHint}`}
          </Txt>
          <Txt selectable prose>{d.text}</Txt>
        </View>
      ))}
      {m.helpers.map((h) => (
        <Made
          key={h.id}
          title={h.title}
          state={t.chat.helper}
          waiting={false}
          onPress={() => onOpen({ kind: "card", id: h.id })}
        />
      ))}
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
  const { message } = props;
  switch (message.role) {
    case "user":
      return (
        <Animated.View entering={props.fresh ? RISE : undefined}>
          <Bubble text={message.text} files={message.files} session={props.session} />
        </Animated.View>
      );
    case "report":
      return <Report message={message} />;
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
  turned: { transform: [{ rotate: "180deg" }] },
  stepList: { borderLeftWidth: 1, marginLeft: 6, paddingLeft: 12, paddingBottom: 4 },
  step: { minHeight: 26 },
  stepMark: { width: 14, alignItems: "center" },
  option: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    minHeight: 46,
    borderRadius: 16,
    borderCurve: "continuous",
    borderWidth: 1,
    paddingHorizontal: 14,
    paddingVertical: 8,
  },
  faded: { opacity: 0.55 },
  draft: { gap: 4 },
  thinking: { minHeight: 28 },
});
