import { useEffect, useRef, useState, type ReactNode } from "react";
import { Check, ExternalLink } from "lucide-react";
import { useT } from "../../i18n";
import { errMsg } from "../../utils/common";

export type StatusMsg = { ok: boolean; text: string } | null;

export function useAuthState() {
  const [statusMsg, setStatusMsg] = useState<StatusMsg>(null);
  const [busy, setBusy] = useState(false);
  const timerRef = useRef<number | null>(null);
  useEffect(() => () => { if (timerRef.current) window.clearTimeout(timerRef.current); }, []);
  const run = async (fn: () => Promise<void>, fallback: string, onErr?: (msg: string, err: unknown) => void) => {
    setBusy(true);
    setStatusMsg(null);
    try { await fn(); }
    catch (e) { const msg = errMsg(e, fallback); onErr?.(msg, e); setStatusMsg({ ok: false, text: msg }); }
    finally { setBusy(false); }
  };
  return { statusMsg, setStatusMsg, busy, setBusy, timerRef, run };
}

export function ExtLink({ href, label, className = "text-indigo-600 hover:text-indigo-700" }: {
  href: string; label: string; className?: string;
}) {
  return (
    <a href={href} target="_blank" rel="noopener noreferrer" className={`inline-flex shrink-0 items-center gap-1 font-medium ${className}`}>
      {label}<ExternalLink className="h-3 w-3" />
    </a>
  );
}

/** How to get a Slack token; shown in the source settings and in the chat setup card. */
export function SlackSetupSteps() {
  const tk = useT().settings.domains.auth;
  return (
    <ol className="list-decimal space-y-1 rounded-md border border-stone-200/80 bg-white px-5 py-2 text-xs leading-relaxed text-stone-600">
      <li>{tk.slack1}</li>
      <li>{tk.slack2}</li>
      <li>{tk.slack3}</li>
    </ol>
  );
}

export function StatusLine({ msg }: { msg: StatusMsg }) {
  return msg ? <div className={`text-xs ${msg.ok ? "text-emerald-700" : "text-rose-600"}`}>{msg.text}</div> : null;
}

export function ConnectedBar({ title, subtitle, actions, statusMsg }: {
  title: ReactNode; subtitle: ReactNode; actions: ReactNode; statusMsg: StatusMsg;
}) {
  return (
    <div className="space-y-1.5">
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-emerald-200/80 bg-emerald-50/70 px-4 py-2.5">
        <div className="flex items-center gap-2 text-xs font-medium text-emerald-800">
          <Check className="h-3.5 w-3.5 text-emerald-600" />
          <span>{title}</span>
          <span className="font-normal text-emerald-700/75">{subtitle}</span>
        </div>
        <div className="flex items-center gap-1">{actions}</div>
      </div>
      <StatusLine msg={statusMsg} />
    </div>
  );
}

export function PendingLinkBox({ text, url, linkLabel, note }: {
  text: ReactNode; url: string; linkLabel: string; note?: string;
}) {
  return (
    <div className="space-y-1 rounded-md border border-indigo-200 bg-indigo-50/70 px-2.5 py-2 text-xs text-indigo-900">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span>{text}</span>
        <ExtLink href={url} label={linkLabel} className="text-indigo-700 underline" />
      </div>
      {note && <div className="text-xs text-indigo-700/80">{note}</div>}
    </div>
  );
}
