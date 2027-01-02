import { useState } from "react";
import { fetchTalk, sendTalk } from "../../../crewsApi";
import type { Crew, TalkLine } from "../../../crewTypes";
import { useT } from "../../../i18n";
import { errMsg } from "../../../utils/common";
import { usePolling } from "../../../utils/usePolling";
import type { ToastFn } from "../../../utils/useTodoActions";

/** What is said with one member. `lines`: null until read; `sending`: the message it is answering. */
interface Talk { lines: TalkLine[] | null; text: string; sending: string | null }
const NONE: Talk = { lines: null, text: "", sending: null };

export interface MemberTalk extends Talk {
  setText: (next: (prev: string) => string) => void;
  send: () => void;
}

/** The talk with the member shown. An answer that is on its way, and a message not sent yet, outlive its page. */
export function useMemberTalk({ crewId, memberId, onCrew, onWork, onToast }: {
  crewId: string | null; memberId: string;
  /** As it is after the message: the duty may have changed. */
  onCrew: (crew: Crew) => void;
  /** The message was work: its child topic. */
  onWork: (crewId: string, memberId: string, childId: string) => Promise<void>;
  onToast: ToastFn;
}): MemberTalk {
  const t = useT().crews;
  const [talks, setTalks] = useState<Record<string, Talk>>({});
  const key = crewId && `${crewId}/${memberId}`;
  const edit = (of: string, change: (talk: Talk) => Partial<Talk>) => setTalks((all) => { const talk = all[of] ?? NONE; return { ...all, [of]: { ...talk, ...change(talk) } }; });

  usePolling(async (signal) => {
    const { lines } = await fetchTalk(crewId!, memberId, signal);
    if (!signal.aborted) edit(key!, () => ({ lines }));
  }, key ? "focus" : null, key ?? "");

  const talk = (key && talks[key]) || NONE;
  const send = async () => {
    const text = talk.text.trim();
    if (!crewId || !key || !text || talk.sending !== null) return;
    edit(key, () => ({ text: "", sending: text }));
    try {
      const res = await sendTalk(crewId, memberId, text);
      onCrew(res.crew);
      if (res.child_id) await onWork(crewId, memberId, res.child_id);
      edit(key, () => ({ lines: res.lines }));
    } catch (err) {
      // Nothing was noted: it can be sent again.
      edit(key, (now) => ({ text: now.text.trim() ? now.text : text }));
      onToast(errMsg(err, t.talkFailed), { tone: "error" });
    } finally {
      edit(key, () => ({ sending: null }));
    }
  };
  return { ...talk, setText: (next) => { if (key) edit(key, (now) => ({ text: next(now.text) })); }, send: () => void send() };
}
