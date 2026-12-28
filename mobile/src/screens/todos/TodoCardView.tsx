import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { StyleSheet, Text, View } from "react-native";
import Animated, { FadeIn } from "react-native-reanimated";
import native from "../../../modules/zeno-link/src/ZenoLink";
import { loadTodoCard, sendCardFeedback } from "../../api";
import { t } from "../../i18n";
import { Icon, Spinner } from "../../Icons";
import { REASONS, cardLead, cardParts, type Feedback, type TodoCard } from "../../logic/todoCard.ts";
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
  vote: (next: Feedback | null) => void;
}
/** The card of a to-do; it is read again when `stamp` changes. */
export function useTodoCard(todo: Todo | null, stamp: unknown): TodoCardState {
  const key = todo && sourceId(todo) ? todoKey(todo) : "";
  const domain = todo?.domain ?? "";
  const id = todo?.id ?? "";
  const [held, setHeld] = useState<{ key: string; card: TodoCard | null }>({ key: "", card: null });
  /** Only the answer to the newest request counts, and none from before a vote. */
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
  const vote = (next: Feedback | null) => {
    if (!card) return;
    latest.current++;
    setHeld({ key, card: { ...card, feedback: next } });
    // The answer to the reload shows what the computer really has.
    void sendCardFeedback(domain, id, next).then((saved) => {
      if (!saved) native.haptic("failure");
      reload();
    });
  };
  return { card, reload, vote };
}

function LeadLine({ card, now }: { card: TodoCard; now: number }) {
  const c = useTheme();
  const { sender, when, chat, direct, url } = cardLead(card, now);
  const words = t.todos.card;
  const body = useMemo(() => pieces(card.body), [card.body]);
  const place = direct ? words.direct : chat;
  return (
    <Txt prose selectable>
      {sender !== "" && <Text style={[styles.medium, { color: c.brandInk }]}>{`@${sender} `}</Text>}
      {when !== "" && <Text style={styles.digits}>{`${when} `}</Text>}
      {place !== "" && (
        <>
          {words.chatOpen}
          <Text
            accessibilityRole={url ? "link" : undefined}
            onPress={url ? () => openLink(url) : undefined}
            style={[styles.medium, url !== null && { color: c.brandInk }]}
          >
            {place}
          </Text>
          {words.chatClose}
        </>
      )}
      <Pieces pieces={body} />
    </Txt>
  );
}

function Votes({ feedback, onVote }: { feedback: Feedback | null; onVote: (next: Feedback | null) => void }) {
  const c = useTheme();
  const words = t.todos.card;
  const [asking, setAsking] = useState(false);
  const say = (next: Feedback | null) => {
    native.haptic("tick");
    if (asking) animateLayout(180);
    setAsking(false);
    onVote(next);
  };
  const up = feedback?.vote === "up";
  const down = feedback?.vote === "down";
  return (
    <View style={local.votes}>
      <View style={[styles.line, local.thumbs]}>
        <Press onPress={() => say(up ? null : { vote: "up", reason: null })} label={words.voteUp} selected={up} slop={10}>
          <Icon name="thumbUp" size={18} color={up ? c.brandInk : c.inkMuted} />
        </Press>
        <Press
          onPress={() => {
            animateLayout(180);
            setAsking(!asking);
          }}
          label={words.voteDown}
          selected={down}
          expanded={asking}
          slop={10}
        >
          <Icon name="thumbDown" size={18} color={down ? c.brandInk : c.inkMuted} />
        </Press>
      </View>
      {asking && (
        <View style={[styles.wrap, local.reasons]}>
          {REASONS.map((reason) => {
            const chosen = down && feedback?.reason === reason;
            return (
              <Press key={reason} selected={chosen} slop={3} onPress={() => say(chosen ? null : { vote: "down", reason })}>
                {(pressed) => (
                  <View style={[local.reason, { backgroundColor: pressed ? c.held : c.card }]}>
                    <Txt size="small" medium={chosen} tone={chosen ? "brandInk" : "inkSoft"}>
                      {words.reasons[reason]}
                    </Txt>
                  </View>
                )}
              </Press>
            );
          })}
        </View>
      )}
    </View>
  );
}

/** What is asked, what Zeno can take over and the reply it has ready. */
export function TodoCardView({ card, now, canSend, busy, problem, onAction, onVote }: {
  card: TodoCard;
  now: number;
  canSend: boolean;
  /** A message to Zeno is on its way. */
  busy: boolean;
  /** Why the last action did not start. */
  problem: ReactNode;
  onAction: (id: string) => Promise<void>;
  onVote: (next: Feedback | null) => void;
}): ReactNode {
  const c = useTheme();
  const words = t.todos.card;
  const parts = cardParts(card);
  const [starting, setStarting] = useState("");
  const start = async (id: string) => {
    setStarting(id);
    await onAction(id);
    setStarting("");
  };
  return (
    <Animated.View entering={FadeIn.duration(220)} style={[local.bubble, { backgroundColor: c.well }]}>
      <LeadLine card={card} now={now} />
      {parts.actions && canSend && (
        <View style={local.part}>
          <Txt bold>{words.actions}</Txt>
          {card.actions.map((a) => (
            <Press key={a.id} disabled={busy || a.used} onPress={() => void start(a.id)} style={local.action}>
              {(pressed) => (
                <View
                  style={[
                    styles.line,
                    local.button,
                    { borderColor: c.line, backgroundColor: a.used ? "transparent" : pressed ? c.held : c.card },
                  ]}
                >
                  <Txt tone={a.used ? "inkMuted" : "ink"} style={local.label}>
                    {a.text}
                  </Txt>
                  {busy && starting === a.id ? (
                    <Spinner size={16} />
                  ) : (
                    <Icon name={a.used ? "check" : "next"} size={16} color={c.inkMuted} />
                  )}
                </View>
              )}
            </Press>
          ))}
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
      {canSend && <Votes feedback={card.feedback} onVote={onVote} />}
    </Animated.View>
  );
}

const local = StyleSheet.create({
  bubble: { borderRadius: 18, borderCurve: "continuous", padding: 16, gap: 16 },
  part: { gap: 8 },
  action: { alignSelf: "flex-start", maxWidth: "100%" },
  button: {
    minHeight: 44,
    borderWidth: StyleSheet.hairlineWidth,
    borderRadius: 14,
    borderCurve: "continuous",
    paddingHorizontal: 14,
    paddingVertical: 9,
    gap: 10,
  },
  label: { flexShrink: 1 },
  votes: { gap: 10 },
  thumbs: { gap: 18 },
  reasons: { columnGap: 8, rowGap: 8 },
  reason: { borderRadius: 12, borderCurve: "continuous", paddingHorizontal: 12, paddingVertical: 8 },
});
