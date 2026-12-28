import { useEffect, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import { StyleSheet, TextInput, View } from "react-native";
import native from "../../../modules/zeno-link/src/ZenoLink";
import { updateOutboxDraft } from "../../api";
import { t } from "../../i18n";
import { newestDraft, rememberDraft, watchDrafts, type OutboxDraft } from "../../logic/drafts.ts";
import { useTheme } from "../../theme";
import { Card, Link, Txt, styles } from "../../ui";

function voiceLine(draft: OutboxDraft): string | null {
  if (draft.unvoiced) return t.chat.unvoiced;
  if (!draft.voice) return null;
  switch (draft.voice.level) {
    case "person":
      return t.chat.voicePerson(draft.voice.chat, draft.voice.turns);
    case "mixed":
      return t.chat.voiceMixed(draft.voice.chat, draft.voice.turns);
    case "workspace":
      return t.chat.voiceWorkspace(draft.voice.turns);
  }
}

/** Interactive outbox draft card shared by Ask Zeno and to-do details: edit, copy, discard + reply-voice note.
 *  `bare`: what it is and for whom stands above it already. */
export function DraftBox({ draft: given, canEdit, bare }: { draft: OutboxDraft; canEdit: boolean; bare?: boolean }): ReactNode {
  const c = useTheme();
  const draft = useSyncExternalStore(watchDrafts, () => newestDraft(given));
  /** What the owner typed and the computer does not have yet. A chat that is read again leaves it alone. */
  const [typed, setTyped] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  const [copiedNow, setCopiedNow] = useState(false);
  const text = typed ?? draft.text;
  const latest = useRef({ draft, text });
  latest.current = { draft, text };
  /** Leaving the input saves, and the tap that left it may want something too: one after the other. */
  const line = useRef<Promise<unknown>>(Promise.resolve());

  useEffect(() => {
    if (!copiedNow) return;
    const timer = setTimeout(() => setCopiedNow(false), 1600);
    return () => clearTimeout(timer);
  }, [copiedNow]);

  if (draft.status === "discarded") {
    return (
      <View style={[local.discarded, { backgroundColor: c.well }]}>
        <Txt size="small" tone="inkMuted">
          {`${t.chat.draft(draft.to)} · ${t.chat.draftDiscarded}`}
        </Txt>
      </View>
    );
  }

  const isDirty = text.trim() !== "" && text.trim() !== draft.text.trim();
  const channel = t.chat.draftChannel[draft.channel] ?? draft.channel;
  const status = t.chat.draftStatus[draft.status] ?? draft.status;
  const voice = voiceLine(draft);

  const update = async (patch: Parameters<typeof updateOutboxDraft>[1]): Promise<boolean> => {
    const updated = await updateOutboxDraft(latest.current.draft.id, patch);
    setFailed(!updated);
    if (!updated) return false;
    rememberDraft(updated);
    latest.current = { ...latest.current, draft: updated };
    // Typed on meanwhile: that stays in the input.
    setTyped((now) => (now === null || now.trim() === updated.text.trim() ? null : now));
    return true;
  };
  const inLine = (job: () => Promise<unknown>) => {
    line.current = line.current.then(job, job);
  };
  const saveNow = async (): Promise<boolean> => {
    const next = latest.current.text.trim();
    if (!canEdit || !next || next === latest.current.draft.text.trim()) return true;
    return update({ text: next });
  };
  const save = () => inLine(saveNow);
  const copy = () => {
    native.copyText(text.trim() || draft.text);
    native.haptic("tick");
    setCopiedNow(true);
    if (!canEdit) return;
    inLine(async () => {
      if ((await saveNow()) && latest.current.draft.status !== "copied") await update({ status: "copied" });
    });
  };
  const discard = () =>
    inLine(async () => {
      if (await update({ status: "discarded" })) native.haptic("tick");
    });

  return (
    <Card>
      <View style={local.box}>
        {!bare && (
          <View style={[styles.wrap, local.head]}>
            <Txt size="small" medium tone="amber">
              {channel}
            </Txt>
            <Txt size="small" medium style={styles.shrink} lines={1}>
              {t.chat.draft(draft.to)}
            </Txt>
            <Txt size="small" tone={draft.status === "copied" ? "live" : "inkMuted"}>
              {status}
            </Txt>
          </View>
        )}
        {draft.intent && !bare ? (
          <Txt size="small" tone="inkMuted">
            {draft.intent}
          </Txt>
        ) : null}
        {canEdit ? (
          <TextInput
            value={text}
            onChangeText={setTyped}
            onBlur={save}
            multiline
            style={[local.input, { backgroundColor: c.well, color: c.ink }]}
          />
        ) : (
          <Txt selectable prose>
            {draft.text}
          </Txt>
        )}
        {voice ? (
          <Txt size="small" tone="inkMuted">
            {voice}
          </Txt>
        ) : null}
        {failed && (
          <Txt size="small" tone="danger">
            {t.chat.draftFailed}
          </Txt>
        )}
        <View style={[styles.line, local.actions]}>
          <Link label={copiedNow ? t.chat.copied : t.chat.copy} onPress={copy} />
          {canEdit && isDirty && <Link label={t.chat.draftSave} onPress={save} />}
          {canEdit && <Link label={t.chat.draftDiscard} onPress={discard} />}
          <Txt size="small" tone="inkMuted" style={local.hint}>
            {t.chat.draftHint}
          </Txt>
        </View>
      </View>
    </Card>
  );
}

const local = StyleSheet.create({
  box: { padding: 14, gap: 8 },
  head: { alignItems: "center" },
  input: {
    borderRadius: 12,
    borderCurve: "continuous",
    paddingHorizontal: 12,
    paddingVertical: 10,
    fontSize: 15,
    lineHeight: 22,
    minHeight: 72,
    textAlignVertical: "top",
  },
  actions: { gap: 14, flexWrap: "wrap" },
  hint: { marginLeft: "auto" },
  discarded: {
    borderRadius: 12,
    borderCurve: "continuous",
    paddingHorizontal: 12,
    paddingVertical: 8,
  },
});
