import { useState, type ReactNode } from "react";
import { ScrollView, StyleSheet, View, useWindowDimensions } from "react-native";
import native from "../../../modules/zeno-link/src/ZenoLink";
import { t } from "../../i18n";
import { Icon } from "../../Icons";
import { answerOf, joinAnswers, preselected, type Asked, type Choice, type Option } from "../../logic/choice.ts";
import { animateLayout } from "../../motion";
import { useTheme } from "../../theme";
import { Link, Press, Txt, styles } from "../../ui";

/** The part of the screen the options may take; the rest scrolls, so the input below them stays in view. */
const SHARE = 0.36;

export interface AskRow {
  key: string;
  mark: string;
  label: string;
  description?: string;
  /** Set when several can be checked. */
  checked?: boolean;
  onPress: () => void;
}

/** A question above the input. */
export function AskPanel({
  question,
  hint,
  rows,
  held,
  onFold,
  children,
}: {
  question: string;
  /** What kind of question it is, and which one of several. */
  hint: string;
  rows: AskRow[];
  held?: boolean;
  onFold?: () => void;
  /** Between the question and the options. */
  children?: ReactNode;
}): ReactNode {
  const c = useTheme();
  const { height } = useWindowDimensions();
  return (
    <View style={[local.panel, { backgroundColor: c.float, borderColor: c.floatLine, boxShadow: c.floatShadow }]}>
      <View style={[styles.line, local.head]}>
        <View style={styles.shrink}>
          <Txt medium lines={3}>
            {question}
          </Txt>
          {hint ? (
            <Txt size="small" tone="inkMuted" style={styles.digits}>
              {hint}
            </Txt>
          ) : null}
        </View>
        {onFold && (
          <Press label={t.chat.fold} onPress={onFold} slop={8}>
            <Icon name="down" size={20} color={c.inkMuted} />
          </Press>
        )}
      </View>
      {children}
      <ScrollView style={{ maxHeight: height * SHARE, flexGrow: 0 }} keyboardShouldPersistTaps="handled" nestedScrollEnabled>
        {rows.map((row, i) => (
          <Press key={row.key} onPress={row.onPress} disabled={held} selected={row.checked} flat>
            {(pressed) => (
              <View
                style={[
                  local.row,
                  { backgroundColor: pressed ? c.held : "transparent" },
                  i > 0 && { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: c.line },
                ]}
              >
                <View style={[local.mark, { backgroundColor: row.checked ? c.brand : c.well }]}>
                  <Txt size="small" medium style={[styles.digits, { color: row.checked ? c.onBrand : c.inkSoft }]}>
                    {row.mark}
                  </Txt>
                </View>
                <View style={styles.fill}>
                  <Txt medium>{row.label}</Txt>
                  {row.description ? (
                    <Txt size="small" tone="inkMuted">
                      {row.description}
                    </Txt>
                  ) : null}
                </View>
                {row.checked && <Icon name="check" size={18} color={c.brandInk} />}
              </View>
            )}
          </Press>
        ))}
      </ScrollView>
    </View>
  );
}

/** A question that was put aside, in one line. */
export function AskFolded({ text, label, onOpen }: { text: string; label: string; onOpen: () => void }): ReactNode {
  const c = useTheme();
  return (
    <View style={[styles.line, local.folded, { backgroundColor: c.float, borderColor: c.floatLine, boxShadow: c.cardShadow }]}>
      <Txt size="small" tone="inkSoft" lines={1} style={styles.shrink}>
        {text}
      </Txt>
      <Link label={label} onPress={onOpen} />
    </View>
  );
}

export interface Questions {
  choice: Choice;
  /** Which of `count` is asked now, from 0. */
  index: number;
  count: number;
  picked: ReadonlySet<string>;
  folded: boolean;
  fold: (folded: boolean) => void;
  pick: (option: Option) => void;
  /** Goes on with what is checked and typed; the last question sends the answers. */
  submit: () => void;
}
interface Progress {
  id: string;
  index: number;
  answers: string[];
  picked: ReadonlySet<string>;
  folded: boolean;
}

const NONE: Choice[] = [];
/** The questions of a reply, one at a time. `asked` null: nothing can be answered now; how far the owner got is kept for
 *  the time after. `held`: nothing can go out this moment. */
export function useQuestions(
  asked: Asked | null,
  held: boolean,
  text: string,
  setText: (text: string) => void,
  send: (answer: string) => void,
): Questions | null {
  const choices = asked?.choices ?? NONE;
  const id = asked?.key ?? "";
  const [progress, setProgress] = useState<Progress | null>(null);
  const start: Progress = { id, index: 0, answers: [], picked: preselected(choices[0]), folded: false };
  const now = progress?.id === id ? progress : start;
  const choice = choices[now.index];
  if (!choice) return null;
  const go = (picked: ReadonlySet<string>) => {
    const answer = answerOf(choice, picked, text, t.chat);
    if (!answer || held) return;
    const answers = [...now.answers, answer];
    const next = choices[now.index + 1];
    if (next) {
      animateLayout(200);
      setText("");
      setProgress({ ...now, index: now.index + 1, answers, picked: preselected(next) });
      return;
    }
    // Were it not to arrive, the whole answer comes back into the input and goes out from there.
    setProgress({ ...start, folded: true });
    send(joinAnswers(choices, answers, t.chat));
  };
  return {
    choice,
    index: now.index,
    count: choices.length,
    picked: now.picked,
    folded: now.folded,
    fold: (folded) => {
      animateLayout(200);
      setProgress({ ...now, folded });
    },
    pick: (option) => {
      if (!choice.multi) {
        go(new Set([option.id]));
        return;
      }
      native.haptic("tick");
      const picked = new Set(now.picked);
      if (!picked.delete(option.id)) picked.add(option.id);
      setProgress({ ...now, picked });
    },
    submit: () => go(now.picked),
  };
}

export function QuestionPanel({ questions: q }: { questions: Questions }): ReactNode {
  const { choice } = q;
  const question = choice.question || t.chat.choice;
  if (q.folded) return <AskFolded text={question} label={t.chat.unfold} onOpen={() => q.fold(false)} />;
  return (
    <AskPanel
      question={question}
      hint={[choice.multi ? t.chat.choiceMany : "", q.count > 1 ? t.chat.choiceStep(q.index + 1, q.count) : ""]
        .filter(Boolean)
        .join(" · ")}
      rows={choice.options.map((o) => ({
        key: o.id,
        mark: o.id,
        label: o.label,
        description: o.description,
        checked: choice.multi ? q.picked.has(o.id) : undefined,
        onPress: () => q.pick(o),
      }))}
      onFold={() => q.fold(true)}
    />
  );
}
/** What the input does while a question is open above it. */
export function questionInput(q: Questions | null): { placeholder: string; action: string | undefined; ready: boolean; onSend: () => void } | null {
  if (!q || q.folded) return null;
  const count = q.choice.multi ? q.picked.size : 0;
  return {
    placeholder: t.chat.choiceOwn,
    action: count > 0 ? t.chat.choiceStart(count) : undefined,
    ready: count > 0,
    onSend: q.submit,
  };
}

const local = StyleSheet.create({
  panel: { borderRadius: 22, borderCurve: "continuous", borderWidth: StyleSheet.hairlineWidth, overflow: "hidden", paddingBottom: 4 },
  head: { alignItems: "flex-start", paddingHorizontal: 14, paddingTop: 11, paddingBottom: 7 },
  row: { flexDirection: "row", alignItems: "center", gap: 11, minHeight: 46, paddingHorizontal: 14, paddingVertical: 7 },
  mark: { minWidth: 24, height: 24, borderRadius: 8, borderCurve: "continuous", paddingHorizontal: 6, alignItems: "center", justifyContent: "center" },
  folded: { minHeight: 38, borderRadius: 19, borderWidth: StyleSheet.hairlineWidth, paddingLeft: 14, paddingRight: 14 },
});
