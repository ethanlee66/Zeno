import { Fragment, useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { StyleSheet, Text, View } from "react-native";
import Animated, { FadeIn } from "react-native-reanimated";
import { loadTodoCard } from "../../api";
import { t } from "../../i18n";
import { Icon, Spinner } from "../../Icons";
import { actionTarget, cardLead, cardParts, cardTime, type CardAction, type TodoCard } from "../../logic/todoCard.ts";
import { pieces } from "../../logic/todoText.ts";
import { sourceId, todoKey, type Todo } from "../../logic/todos.ts";
import { animateLayout } from "../../motion";
import { Pieces, openLink } from "../../Rich";
import { useTheme } from "../../theme";
import { Press, Txt, styles } from "../../ui";
import { DraftBox } from "../chat/DraftBox";

export interface TodoCardState {
  card: TodoCard | null;
  reload: () => void;
}
/** The card of a to-do; it is read again when `stamp` changes. */
export function useTodoCard(todo: Todo | null, stamp: unknown): TodoCardState {
  const key = todo && sourceId(todo) ? todoKey(todo) : "";
  const domain = todo?.domain ?? "";
  const id = todo?.id ?? "";
  const [held, setHeld] = useState<{ key: string; card: TodoCard | null }>({ key: "", card: null });
  /** Only the answer to the newest request counts. */
  const latest = useRef(0);
  const reload = useCallback(() => {
    const mine = ++latest.current;
    if (!key) return;
    void loadTodoCard(domain, id).then((card) => {
      if (card !== undefined && mine === latest.current) setHeld({ key, card });
    });
  }, [key, domain, id]);
  useEffect(() => {
    reload();
    return () => void latest.current++;
  }, [reload, stamp]);
  const card = held.key === key ? held.card : null;
  return { card, reload };
}

/** Who asked, where and when. */
function Meta({ card, now }: { card: TodoCard; now: number }) {
  const c = useTheme();
  const { sender, when, chat, direct, url } = cardLead(card, now);
  const place = direct ? t.todos.card.direct : chat;
  const parts = [
    sender !== "" && <Text style={[styles.medium, { color: c.inkSoft }]}>{`@${sender}`}</Text>,
    place !== "" && (
      <Text
        accessibilityRole={url ? "link" : undefined}
        onPress={url ? () => openLink(url) : undefined}
        style={url !== null && [styles.medium, { color: c.brandInk }]}
      >
        {place}
      </Text>
    ),
    when !== "" && <Text style={styles.digits}>{when}</Text>,
  ].filter(Boolean);
  if (!parts.length) return null;
  return (
    <Txt size="small" tone="inkMuted" selectable>
      {parts.map((part, i) => (
        <Fragment key={i}>
          {i > 0 && " · "}
          {part}
        </Fragment>
      ))}
    </Txt>
  );
}

/** A tap on the button starts it; the arrow beside it only shows what it would send. */
function ActionRow({ action, disabled, starting, onStart }: {
  action: CardAction;
  disabled: boolean;
  starting: boolean;
  onStart: () => void;
}) {
  const c = useTheme();
  const [open, setOpen] = useState(false);
  const { repo, files } = actionTarget(action);
  const toggle = () => {
    animateLayout(180);
    setOpen(!open);
  };
  return (
    <View>
      <View style={local.row}>
        <Press flat disabled={disabled || action.used} busy={starting} onPress={onStart} style={local.action}>
          {(pressed) => (
            <View style={[local.start, { borderColor: c.line, backgroundColor: action.used ? "transparent" : pressed ? c.held : c.card }]}>
              <View style={local.mark}>
                {starting ? (
                  <Spinner size={16} />
                ) : (
                  <Icon name={action.used ? "check" : "send"} size={16} color={action.used ? c.inkMuted : c.brandInk} />
                )}
              </View>
              <View style={local.label}>
                <Txt tone={action.used ? "inkMuted" : "ink"}>{action.text}</Txt>
                {repo !== "" && (
                  <Txt size="small" tone="inkMuted">
                    {[repo, files.join(", ")].filter(Boolean).join(" · ")}
                  </Txt>
                )}
              </View>
            </View>
          )}
        </Press>
        {action.prompt !== "" && (
          <Press flat onPress={toggle} label={t.todos.card.prompt} expanded={open}>
            {(pressed) => (
              <View style={[local.more, pressed && { backgroundColor: c.held }]}>
                <View style={open && local.turned}>
                  <Icon name="down" size={16} color={c.inkMuted} />
                </View>
              </View>
            )}
          </Press>
        )}
      </View>
      {open && (
        <Txt size="small" tone="inkSoft" selectable style={local.prompt}>
          {action.prompt}
        </Txt>
      )}
    </View>
  );
}

/** What is asked, what Zeno can take over and the reply it has ready. */
export function TodoCardView({ card, now, canSend, running, busy, problem, onAction }: {
  card: TodoCard;
  now: number;
  canSend: boolean;
  /** Zeno works on the to-do; the card is written again when it is done. */
  running: boolean;
  /** A message to Zeno is on its way. */
  busy: boolean;
  /** Why the last action did not start. */
  problem: ReactNode;
  onAction: (id: string) => Promise<void>;
}): ReactNode {
  const c = useTheme();
  const words = t.todos.card;
  const parts = cardParts(card);
  const body = useMemo(() => pieces(card.body), [card.body]);
  const written = cardTime(card.writtenAt, now);
  const footer = running ? words.updates : written && words.updated(written);
  const [starting, setStarting] = useState("");
  const start = async (id: string) => {
    setStarting(id);
    await onAction(id);
    setStarting("");
  };
  return (
    <Animated.View entering={FadeIn.duration(220)} style={[local.bubble, { backgroundColor: c.well }]}>
      <View style={local.asked}>
        <Meta card={card} now={now} />
        <Txt prose selectable>
          <Pieces pieces={body} />
        </Txt>
      </View>
      {parts.actions && canSend && (
        <View style={local.part}>
          <Txt bold>{words.actions}</Txt>
          <View style={local.part}>
            {card.actions.map((a) => (
              <ActionRow
                key={a.id}
                action={a}
                disabled={busy}
                starting={busy && starting === a.id}
                onStart={() => void start(a.id)}
              />
            ))}
          </View>
          {problem}
        </View>
      )}
      {parts.reply && card.draft && (
        <View style={local.part}>
          <Txt bold>{words.reply(card.draft.to.trim() || card.lead.sender.trim())}</Txt>
          <DraftBox key={card.draft.id} draft={card.draft} canEdit={canSend} bare />
        </View>
      )}
      {parts.replied && <Txt tone="inkMuted">{words.replied(card.replied)}</Txt>}
      {footer !== "" && (
        <Txt size="small" tone="inkMuted" style={styles.digits}>
          {footer}
        </Txt>
      )}
    </Animated.View>
  );
}

const local = StyleSheet.create({
  bubble: { borderRadius: 18, borderCurve: "continuous", padding: 16, gap: 16 },
  part: { gap: 8 },
  asked: { gap: 6 },
  row: { flexDirection: "row", alignItems: "center" },
  action: { flexShrink: 1 },
  start: {
    minHeight: 44,
    flexDirection: "row",
    gap: 10,
    paddingHorizontal: 14,
    paddingVertical: 10,
    borderWidth: StyleSheet.hairlineWidth,
    borderRadius: 14,
    borderCurve: "continuous",
  },
  label: { flexShrink: 1 },
  /** As high as the first line of the label beside it. */
  mark: { width: 16, height: 22, justifyContent: "center" },
  more: { width: 44, height: 44, borderRadius: 10, borderCurve: "continuous", alignItems: "center", justifyContent: "center" },
  turned: { transform: [{ rotate: "180deg" }] },
  prompt: { paddingTop: 8, paddingHorizontal: 14 },
});
