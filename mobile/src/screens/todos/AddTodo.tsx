import { useEffect, useState, type ReactNode } from "react";
import { BackHandler, StyleSheet, TextInput, View } from "react-native";
import native from "../../../modules/zeno-link/src/ZenoLink";
import { useMounted } from "../../hooks";
import { t } from "../../i18n";
import type { Workspace } from "../../logic/model.ts";
import type { Failure, TodoStore } from "../../logic/todoStore.ts";
import { dayOf, dueChoices } from "../../logic/todoTime.ts";
import { useTheme } from "../../theme";
import { Button, Dot, Note, styles } from "../../ui";
import { Chip, WhenPicker } from "./WhenPicker";

/** Where the last one went, for as long as the app runs. */
let lastWorkspace: string | null = null;

export function AddTodo({
  todos,
  workspaces,
  now,
  at,
  only,
  shown,
  onClose,
}: {
  todos: TodoStore;
  workspaces: Workspace[];
  now: number;
  at: string;
  /** The workspace the list is limited to. */
  only: string | null;
  /** Not while the other tab is in front; what was typed stays. */
  shown: boolean;
  onClose: () => void;
}): ReactNode {
  const c = useTheme();
  const mounted = useMounted();
  const [text, setText] = useState("");
  const [picked, setPicked] = useState(only ?? lastWorkspace);
  const [due, setDue] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<Failure | null>(null);
  const domain = (workspaces.find((w) => w.id === picked) ?? workspaces[0])?.id;
  useEffect(() => {
    if (!shown) return;
    const sub = BackHandler.addEventListener("hardwareBackPress", () => {
      onClose();
      return true;
    });
    return () => sub.remove();
  }, [shown, onClose]);

  const send = async () => {
    const body = text.trim();
    if (!body || !domain || busy) return;
    setBusy(true);
    setFailed(null);
    const problem = await todos.add({ domain, text: body, due }, at);
    native.haptic(problem ? "failure" : "tick");
    if (!mounted.current) return;
    setBusy(false);
    if (problem) {
      setFailed(problem);
      return;
    }
    lastWorkspace = domain;
    onClose();
  };
  return (
    <View style={[local.form, { backgroundColor: c.card, boxShadow: c.cardShadow }]}>
      <TextInput
        value={text}
        onChangeText={setText}
        editable={!busy}
        autoFocus
        multiline
        submitBehavior="submit"
        returnKeyType="done"
        onSubmitEditing={() => void send()}
        accessibilityLabel={t.todos.addTitle}
        placeholder={t.todos.addPlaceholder}
        placeholderTextColor={c.inkMuted}
        selectionColor={c.brand}
        cursorColor={c.brand}
        style={[local.input, { color: c.ink }]}
      />
      {workspaces.length > 1 && (
        <View style={local.chips}>
          {workspaces.map((w) => (
            <Chip
              key={w.id}
              label={w.label}
              selected={w.id === domain}
              onPress={() => setPicked(w.id)}
              left={<Dot color={w.color ?? c.inkMuted} />}
            />
          ))}
        </View>
      )}
      <WhenPicker
        now={now}
        choices={dueChoices(now)}
        value={due}
        first={dayOf(new Date(now))}
        clear={null}
        onPick={(v) => setDue(v === due ? null : v)}
        onDay={setDue}
      />
      {failed && (
        <Note tone="amber">
          {failed.detail ? `${t.todos.problem[failed.problem]}\n${failed.detail}` : t.todos.problem[failed.problem]}
        </Note>
      )}
      <View style={[styles.line, local.end]}>
        <Button compact label={t.common.cancel} onPress={onClose} />
        <Button
          compact
          kind="primary"
          label={t.todos.add}
          busy={busy}
          disabled={!text.trim() || !domain}
          onPress={() => void send()}
        />
      </View>
    </View>
  );
}

const local = StyleSheet.create({
  form: { borderRadius: 12, padding: 14, gap: 14 },
  input: { minHeight: 44, maxHeight: 140, fontSize: 16, lineHeight: 23, paddingVertical: 8, paddingHorizontal: 2 },
  end: { justifyContent: "flex-end" },
  chips: { flexDirection: "row", flexWrap: "wrap", gap: 8 },
});
