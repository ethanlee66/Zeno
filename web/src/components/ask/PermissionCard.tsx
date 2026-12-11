import { useEffect, useRef, useState } from "react";
import { Check, FilePen, FileSearch, Globe, Search, ShieldQuestion, Terminal, X } from "lucide-react";
import { useT } from "../../i18n";
import type { ChatPermissionDecision } from "../../types";
import { Button } from "../ui";
import { CardChip, DecisionCard, StatusPill } from "./DecisionCard";
import type { AskPermission } from "./useAskZeno";

const ICONS: Record<string, typeof Terminal> = {
  Bash: Terminal, Edit: FilePen, Write: FilePen, MultiEdit: FilePen,
  Read: FileSearch, Glob: FileSearch, Grep: FileSearch, WebFetch: Globe, WebSearch: Search,
};

export function PermissionCard({ permission: p, onDecide }: {
  permission: AskPermission; onDecide: (requestId: string, decision: ChatPermissionDecision) => void;
}) {
  const t = useT().ask.permission;
  const pending = p.status === "pending" || p.status === "deciding", busy = p.status === "deciding";
  const [now, setNow] = useState(() => Date.now());
  const totalSecRef = useRef<number | null>(null);
  if (pending && totalSecRef.current === null) {
    totalSecRef.current = Math.max(1, Math.round((p.expiresAt - Date.now()) / 1000));
  }
  useEffect(() => {
    if (!pending) return;
    const id = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, [pending]);

  const secondsLeft = Math.max(0, Math.round((p.expiresAt - now) / 1000));
  const remainPct = Math.max(0, Math.min(100, (secondsLeft / (totalSecRef.current || 1)) * 100));
  const urgent = secondsLeft <= 30;
  const Icon = ICONS[p.tool] ?? ShieldQuestion;
  const chips = <CardChip className="font-mono">{p.tool}</CardChip>;

  if (!pending) {
    const allowed = p.status === "allow_once" || p.status === "allow_session";
    return (
      <DecisionCard state={allowed ? "done" : "muted"} accent="amber" icon={Icon} compact className="py-2.5" title={p.title} chips={chips} status={<StatusPill tone={allowed ? "success" : "muted"} icon={allowed ? Check : X}>{t.resolved[p.status] ?? p.status}</StatusPill>}>
        {p.full_input && <code className="mt-1.5 block truncate font-mono text-2xs text-stone-500" title={p.full_input}>{p.full_input}</code>}
      </DecisionCard>
    );
  }

  return (
    <DecisionCard
      state="pending" accent="amber" icon={Icon} compact title={p.title} chips={chips}
      status={
        <div className="flex items-center gap-2">
          <span className={`text-2xs tabular-nums transition-colors duration-300 ${urgent ? "font-medium text-rose-600" : "text-stone-400"}`}>{t.autoDeny(`${Math.floor(secondsLeft / 60)}:${String(secondsLeft % 60).padStart(2, "0")}`)}</span>
          <StatusPill tone="pending">{t.pending}</StatusPill>
        </div>
      }
      bottomBar={
        <div aria-hidden="true" className="pointer-events-none absolute inset-x-0 bottom-0 h-[2px] bg-amber-200/40">
          <div
            className={`h-full transition-[width,background-color] duration-1000 ease-linear motion-reduce:transition-none ${urgent ? "bg-rose-500/80" : "bg-amber-500/75"}`}
            style={{ width: `${remainPct}%` }}
          />
        </div>
      }
    >
      <pre className="mt-2.5 max-h-48 overflow-auto whitespace-pre-wrap break-all rounded-lg border border-stone-200/80 bg-white px-3 py-2 font-mono text-xs leading-relaxed text-stone-800">{p.full_input || t.noArgs}</pre>
      <div className="mt-3 flex flex-wrap items-center justify-end gap-2">
        <Button variant="ghost" size="sm" disabled={busy} onClick={() => onDecide(p.request_id, "deny")}>{t.deny}</Button>
        {p.allow_session_available && <Button variant="secondary" size="sm" disabled={busy} onClick={() => onDecide(p.request_id, "allow_session")}>{p.allow_session_label || t.allowSession}</Button>}
        <Button variant="primary" size="sm" disabled={busy} onClick={() => onDecide(p.request_id, "allow_once")}>{t.allowOnce}</Button>
      </div>
    </DecisionCard>
  );
}
