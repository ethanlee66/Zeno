import { joinDraftText } from "../ask/chatAttachments";

export interface ComposerContent<A> { text: string; attachments: A[]; }

export type EditTarget =
  | { kind: "queued"; id: string }
  | {
      kind: "sent";
      /** The message in Ask Zeno, or the session of the turn. */
      id: string;
      /** Its stored number in Ask Zeno, or its turn. */
      place: number;
      /** Its stored time. */
      at: string;
      /** What would be removed handed out work, wrote drafts or changed files; those stay. */
      keepsWork: boolean;
    };

/** A queued or sent message that is being changed in the message box. */
export interface MessageEdit<A> {
  target: EditTarget;
  original: ComposerContent<A>;
  /** What was in the message box before; it comes back afterwards. */
  aside: ComposerContent<A>;
}

/** Another edit that is still open keeps what it had put aside. */
export const beginEdit = <A>(shown: ComposerContent<A>, open: MessageEdit<A> | undefined, target: EditTarget, original: ComposerContent<A>): MessageEdit<A> =>
  ({ target, original, aside: open?.aside ?? shown });

export const isQueuedEditGone = (edit: MessageEdit<unknown> | undefined, queueIds: string[]): boolean =>
  edit?.target.kind === "queued" && !queueIds.includes(edit.target.id);

const keysOf = (list: { key: string }[]) => list.map((a) => a.key).join("\n");

/** The message box when its message can no longer be changed: what was written stays, in front of the earlier draft. */
export function contentWithoutTarget<A extends { key: string }>(shown: ComposerContent<A>, { original, aside }: MessageEdit<A>): { content: ComposerContent<A>; kept: boolean } {
  if (shown.text.trim() === original.text.trim() && keysOf(shown.attachments) === keysOf(original.attachments)) return { content: aside, kept: false };
  return {
    content: {
      text: joinDraftText(shown.text, aside.text),
      attachments: [...shown.attachments, ...aside.attachments.filter((a) => !shown.attachments.some((b) => b.key === a.key))],
    },
    kept: true,
  };
}
