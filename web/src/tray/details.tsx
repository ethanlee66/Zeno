import { useState, type ReactNode } from "react";
import { approveDesign, decideChatPermission, fetchDesign, markChildSeen } from "../api";
import type { ChoiceOption } from "../components/ask/choice";
import { formatElapsedClock } from "../components/sessionDetailHelpers";
import { stripNextInput } from "../components/session/nextInput";
import { Skeleton } from "../components/ui";
import { useT } from "../i18n";
import { errMsg } from "../utils/common";
import { dismissHandoff } from "../utils/replySeen";
import { usePolling, type PollWhen } from "../utils/usePolling";
import {
  answerQuestion, fetchPendingPermissions, fetchQuestions, fetchTurn, fitsWhole, setTodoDone, type PendingPermission,
} from "./actions";
import { notify, settle } from "./store";
import type { WaitingItem } from "./types";

/** `active`: unfolded on screen, so worth asking the service about. */
export interface DetailProps { item: WaitingItem; active: boolean }

const PERMISSION_POLL_MS = 2_000;
/** A question whose options are this short is answered with a row of buttons, a longer one with a list. */
const SHORT_OPTION = 12;

const idOf = ({ action }: WaitingItem): string => (typeof action === "object" && "id" in action ? action.id : "");
const openItem = (item: WaitingItem) => window.zenoDesktop?.panel?.open(item.action);

function useDetail<T>(load: (signal: AbortSignal) => Promise<T>, when: PollWhen, key: string) {
  const [data, setData] = useState<T | null>(null);
  const [failed, setFailed] = useState(false);
  const [tries, setTries] = useState(0);
  usePolling(async (signal) => {
    try {
      const next = await load(signal);
      if (!signal.aborted) { setData(next); setFailed(false); }
    } catch { if (!signal.aborted) setFailed(true); }
  }, when, `${key}:${tries}`);
  return { data, setData, failed: failed && data === null, retry: () => { setFailed(false); setTries((n) => n + 1); } };
}

/** Runs one answer at a time and says when it did not go through. */
function useAnswer(item: WaitingItem) {
  const t = useT().tray;
  const [busy, setBusy] = useState(false);
  const answer = async (send: () => Promise<unknown>, done?: () => void) => {
    if (busy) return;
    setBusy(true);
    try {
      await send();
      if (done) done(); else settle(item);
    } catch (err) { notify(errMsg(err, t.actionFailed), { tone: "error" }); } finally { setBusy(false); }
  };
  return { busy, answer };
}

function Act({ main, disabled, onClick, children }: { main?: boolean; disabled?: boolean; onClick: () => void; children: ReactNode }) {
  return <button type="button" className="tray-button text-sub" data-main={main} disabled={disabled} onClick={onClick}>{children}</button>;
}
const Acts = ({ children }: { children: ReactNode }) => <div className="flex flex-wrap items-center gap-1.5 pt-2.5 pb-3">{children}</div>;
const Loading = () => <div className="space-y-1.5 pt-1 pb-3"><Skeleton className="h-3.5 w-4/5" /><Skeleton className="h-3.5 w-1/2" /></div>;
function Failed({ onRetry }: { onRetry: () => void }) {
  const t = useT().tray;
  return <p className="flex items-center gap-2 pb-3 text-xs text-stone-500">{t.loadFailed}<button type="button" className="font-medium text-brand-ink" onClick={onRetry}>{t.retry}</button></p>;
}

export function PermissionDetail({ item, active }: DetailProps) {
  const t = useT().tray.permission;
  const chat = idOf(item);
  const { data, setData, failed, retry } = useDetail(
    async (signal) => (await fetchPendingPermissions(signal)).permissions.filter((p) => p.session_id === chat), active ? PERMISSION_POLL_MS : null, chat,
  );
  const { busy, answer } = useAnswer(item);
  if (failed) return <Failed onRetry={retry} />;
  if (!data) return <Loading />;
  const ask = data[0];
  if (!ask) return <Acts><Act main onClick={() => openItem(item)}>{t.open}</Act></Acts>;

  const decide = (p: PendingPermission, decision: "allow_once" | "allow_session" | "deny") => answer(
    () => decideChatPermission({ session_id: p.session_id, request_id: p.request_id, decision }),
    () => {
      const rest = data.filter((x) => x.request_id !== p.request_id);
      if (rest.length) setData(rest); else settle(item);
    },
  );
  const whole = fitsWhole(ask.full_input);
  return (
    <>
      <p className="text-sub text-stone-600">{ask.title}</p>
      {ask.full_input && <p className={`mt-1 font-mono text-xs wrap-anywhere whitespace-pre-wrap text-stone-700 ${whole ? "" : "line-clamp-4"}`}>{ask.full_input}</p>}
      <Acts>
        {whole ? <Act main disabled={busy} onClick={() => decide(ask, "allow_once")}>{t.allow}</Act> : <Act main onClick={() => openItem(item)}>{t.readAll}</Act>}
        <Act disabled={busy} onClick={() => decide(ask, "deny")}>{t.deny}</Act>
        {whole && ask.allow_session_available && <Act disabled={busy} onClick={() => decide(ask, "allow_session")}>{ask.allow_session_label || t.allowSession}</Act>}
        <span className="text-xs text-stone-500 tabular-nums">{t.timeLeft(formatElapsedClock(ask.expires_in_seconds))}</span>
      </Acts>
    </>
  );
}

export function QuestionDetail({ item, active }: DetailProps) {
  const t = useT().tray.question;
  const chat = idOf(item);
  const { data: specs, failed, retry } = useDetail(() => fetchQuestions(chat), active ? "once" : null, `${chat}:${item.at}`);
  const { busy, answer } = useAnswer(item);
  if (failed) return <Failed onRetry={retry} />;
  if (!specs) return <Loading />;
  const spec = specs.length === 1 && !specs[0].multi ? specs[0] : null;
  if (!spec) {
    return (
      <>
        {specs.map((s, i) => <p key={i} className="text-sub text-stone-600">{s.question}</p>)}
        <Acts><Act main onClick={() => openItem(item)}>{t.open}</Act></Acts>
      </>
    );
  }
  const pick = (option: ChoiceOption) => answer(() => answerQuestion(chat, item.domain, spec, option));
  const own = <Act onClick={() => openItem(item)}>{t.own}</Act>;
  const short = spec.options.every((o) => o.label.length <= SHORT_OPTION && !o.description);
  return (
    <>
      {spec.question && spec.question !== item.title && <p className="text-sub text-stone-600">{spec.question}</p>}
      {short ? <Acts>{spec.options.map((o) => <Act key={o.id} disabled={busy} onClick={() => pick(o)}>{o.label}</Act>)}{own}</Acts> : (
        <>
          <div className="space-y-1.5 pt-2.5">
            {spec.options.map((o) => (
              <button key={o.id} type="button" className="tray-button h-auto! w-full py-1.5 text-left text-sub" disabled={busy} onClick={() => pick(o)}>
                {o.label}
                {o.description && <span className="block text-xs font-normal text-stone-500">{o.description}</span>}
              </button>
            ))}
          </div>
          <Acts>{own}</Acts>
        </>
      )}
    </>
  );
}

export function PlanDetail({ item, active }: DetailProps) {
  const t = useT().tray;
  const { proposalId: id, domain } = item;
  const { data: design, failed, retry } = useDetail(() => fetchDesign(domain, id ?? ""), active && id ? "once" : null, `${domain}:${id}:${item.at}`);
  const { busy, answer } = useAnswer(item);
  if (failed) return <Failed onRetry={retry} />;
  if (id && !design) return <Loading />;
  const plan = design?.plan?.trim() ?? "", hash = design?.plan_hash;
  const whole = Boolean(id && plan && hash && !design?.design_warning && fitsWhole(plan));
  return (
    <>
      {design?.design_warning && <p className="mb-1 text-xs text-amber-800">{design.design_warning}</p>}
      {plan && <p className={`text-sub whitespace-pre-wrap text-stone-600 ${whole ? "" : "line-clamp-4"}`}>{whole ? plan : plainText(plan)}</p>}
      <Acts>
        {whole && hash && id && (
          <Act main disabled={busy} onClick={() => answer(() => approveDesign(domain, id, { expected_hash: hash }), () => { settle(item); notify(t.plan.approved); })}>{t.plan.approve}</Act>
        )}
        <Act main={!whole} onClick={() => openItem(item)}>{t.plan.read}</Act>
      </Acts>
    </>
  );
}

/** Markdown read as a few lines of text. */
function plainText(raw: string): string {
  return stripNextInput(raw).replace(/```[^\n]*\n?/g, "").replace(/\[([^\]\n]+)\]\([^)\s]+\)/g, "$1").replace(/^\s{0,3}(?:#{1,6}|>)\s+/gm, "")
    .replace(/\*\*|~~|`/g, "").replace(/\n{2,}/g, "\n").trim();
}

function useTurn({ item, active }: DetailProps) {
  const { domain, proposalId } = item;
  return useDetail(async () => ({ turn: proposalId ? await fetchTurn(domain, proposalId) : null }), active ? "once" : null, `${domain}:${proposalId}:${item.at}`);
}

/** What the owner can do with work that ended: take note of it, or for a to-do also tick it off. */
function EndedActs({ item, see }: { item: WaitingItem; see: string }) {
  const t = useT().tray.finished;
  const { busy, answer } = useAnswer(item);
  const { action } = item;
  if (typeof action !== "object") return null;
  const todo = action.open === "todo" ? { domain: action.domain, id: action.id } : null;
  const undo = (id: string, domain: string) => void setTodoDone(domain, id, false)
    .then(() => window.zenoDesktop?.panel?.refresh(), (err) => notify(errMsg(err, t.undo), { tone: "error" }));
  return (
    <Acts>
      <Act main onClick={() => openItem(item)}>{see}</Act>
      {todo ? (
        <>
          <Act disabled={busy} onClick={() => answer(() => setTodoDone(todo.domain, todo.id, true), () => {
            settle(item);
            notify(t.isDone, { action: { label: t.undo, run: () => undo(todo.id, todo.domain) } });
          })}>{t.done}</Act>
          <Act disabled={busy} onClick={() => { dismissHandoff(todo, { open_draft_count: 0, ...item.turn }); settle(item); }}>{t.back}</Act>
        </>
      ) : <Act disabled={busy} onClick={() => answer(() => markChildSeen(idOf(item)))}>{t.got}</Act>}
    </Acts>
  );
}

export function FinishedDetail(props: DetailProps) {
  const t = useT().tray.finished;
  const { data, failed } = useTurn(props);
  const summary = plainText(data?.turn?.receipt?.result_summary ?? "");
  return (
    <>
      {!data && !failed ? <Loading /> : summary && <p className="line-clamp-4 text-sub whitespace-pre-line text-stone-600">{summary}</p>}
      <EndedActs item={props.item} see={t.see} />
    </>
  );
}

export function FailedDetail(props: DetailProps) {
  const t = useT().tray.failed;
  const { data, failed } = useTurn(props);
  const reason = plainText(data?.turn?.last_error || data?.turn?.receipt?.result_summary || "");
  return (
    <>
      {!data && !failed ? <Loading /> : reason && <p className="line-clamp-4 text-sub whitespace-pre-line text-stone-600">{reason}</p>}
      <EndedActs item={props.item} see={t.see} />
    </>
  );
}
