import type { ReactNode } from "react";
import { useRef } from "react";
import type { TalkLine } from "../../../crewTypes";
import { useT } from "../../../i18n";
import type { ToastFn } from "../../../utils/useTodoActions";
import { SessionDictation } from "../../voice/VoiceControls";
import { ZenoLogo } from "../../ZenoLogo";
import { ZenoComposerBox } from "../ZenoComposerBox";
import { useBot } from "./crewLooks";
import type { MemberTalk } from "./useMemberTalk";

const Mine = ({ children }: { children: ReactNode }) => <div className="flex justify-end"><div className="bui-user-bubble">{children}</div></div>;

function Answer({ children }: { children?: string }) {
  const { look } = useBot(), t = useT().crews, busy = children === undefined;
  return (
    <div className="flex items-start gap-2.5 sm:gap-3" role={busy ? "status" : undefined} aria-label={busy ? t.answering : undefined}>
      <div className="shrink-0 pt-0.5"><ZenoLogo size={28} look={look} animated={busy} busy={busy} trackCursor={false} /></div>
      {!busy && <p className="min-w-0 flex-1 pt-1 text-sm leading-relaxed whitespace-pre-wrap text-ink">{children}</p>}
    </div>
  );
}

/** What was said, and the message that is being answered. */
export function TalkLines({ lines, sending = null }: { lines: TalkLine[]; sending?: string | null }) {
  return (
    <>
      {lines.map((l, i) => (l.owner ? <Mine key={i}>{l.text}</Mine> : <Answer key={i}>{l.text}</Answer>))}
      {sending !== null && <><Mine>{sending}</Mine><Answer /></>}
    </>
  );
}

/** Ready to write in when it appears. */
const focusInput = (el: HTMLDivElement | null) => el?.querySelector("textarea")?.focus({ preventScroll: true });

/** The message box for a member that has no session to write to. */
export function TalkBox({ talk, placeholder, onToast }: { talk: MemberTalk; placeholder: string; onToast: ToastFn }) {
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const has = Boolean(talk.text.trim()), sending = talk.sending !== null;
  return (
    <div ref={focusInput} className="shrink-0 px-4 pt-2 pb-4 sm:px-6">
      <div className="mx-auto max-w-[680px]">
        <ZenoComposerBox
          value={talk.text} onChange={(next) => talk.setText(() => next)} onSubmit={talk.send} placeholder={placeholder} ariaLabel={placeholder} inputRef={inputRef}
          hasContent={has} canSend={has && !sending} uploading={false} sending={sending} running={false} onStop={() => {}} actionOf={() => "send"} onEditLast={() => false}
          rightExtra={<SessionDictation setText={talk.setText} onFocusInput={() => inputRef.current?.focus()} onToast={onToast} />}
        />
      </div>
    </div>
  );
}

/** The chat of a member before its first work. */
export function FirstTalk({ talk, name, duty, onToast }: { talk: MemberTalk; name: string; duty: string; onToast: ToastFn }) {
  const t = useT().crews, { look } = useBot();
  const started = Boolean(talk.lines?.length) || talk.sending !== null;
  return (
    <>
      {/* The newest line stays in sight. */}
      <div className="flex min-h-0 flex-1 flex-col-reverse overflow-y-auto px-4 py-6 sm:px-6">
        {started ? <div className="mx-auto mb-auto w-full max-w-[680px] space-y-5"><TalkLines lines={talk.lines ?? []} sending={talk.sending} /></div> : talk.lines && (
          <div className="m-auto flex flex-col items-center gap-3">
            <ZenoLogo size={60} look={look} />
            <h3 className="text-xl font-semibold tracking-tight text-ink">{duty ? t.welcome : t.askDuty}</h3>
          </div>
        )}
      </div>
      <TalkBox talk={talk} placeholder={duty || started ? t.toMember(name) : t.sayDuty} onToast={onToast} />
    </>
  );
}
