import { useT, type Messages } from "../../i18n";
import type { Draft } from "../../types";

function voiceText({ voice, unvoiced }: Draft, t: Messages["ask"]["draft"]): string | null {
  if (unvoiced) return t.unvoiced;
  switch (voice?.level) {
    case "person": return t.voicePerson(voice.chat, voice.turns);
    case "mixed": return t.voiceMixed(voice.chat, voice.turns);
    case "workspace": return t.voiceWorkspace(voice.turns);
    default: return null;
  }
}

/** One quiet line under a draft: which of the owner's chats its tone comes from, or that rewriting it failed. */
export function DraftVoiceNote({ draft }: { draft: Draft }) {
  const text = voiceText(draft, useT().ask.draft);
  return text ? <p className="text-xs text-ink-3">{text}</p> : null;
}
