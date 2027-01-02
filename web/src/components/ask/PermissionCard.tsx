import { useEffect, useRef, useState } from "react";
import { Check, FilePen, FileSearch, Globe, HelpCircle, Search, ShieldQuestion, Terminal, X } from "lucide-react";
import { useT } from "../../i18n";
import type { AskUserQuestionSpec, ChatPermissionDecision } from "../../types";
import { Button, Input } from "../ui";
import { CardChip, DecisionCard, StatusPill } from "./DecisionCard";
import type { AskPermission } from "./useAskZeno";

export type PermissionDecideExtra = { answers?: Record<string, string> };

const ICONS: Record<string, typeof Terminal> = {
  Bash: Terminal, Edit: FilePen, Write: FilePen, MultiEdit: FilePen,
  Read: FileSearch, Glob: FileSearch, Grep: FileSearch, WebFetch: Globe, WebSearch: Search,
  AskUserQuestion: HelpCircle,
};

function AskQuestionBody({ questions, busy, onSubmit, onSkip }: {
  questions: AskUserQuestionSpec[]; busy: boolean;
  onSubmit: (answers: Record<string, string>) => void; onSkip: () => void;
}) {
  const t = useT().ask.permission;
  const [selected, setSelected] = useState<Record<string, string[]>>({});
  const [custom, setCustom] = useState<Record<string, string>>({});

  const toggle = (q: AskUserQuestionSpec, label: string) => {
    setSelected((prev) => {
      const cur = prev[q.question] ?? [];
      if (q.multiSelect) {
        return { ...prev, [q.question]: cur.includes(label) ? cur.filter((x) => x !== label) : [...cur, label] };
      }
      return { ...prev, [q.question]: [label] };
    });
  };

  const buildAnswers = () => {
    const out: Record<string, string> = {};
    for (const q of questions) {
      const picked = selected[q.question] ?? [];
      const extra = (custom[q.question] ?? "").trim();
      const combined = [...picked, ...(extra ? [extra] : [])];
      if (combined.length > 0) out[q.question] = combined.join(", ");
    }
    return out;
  };
  const answers = buildAnswers();
  const ready = questions.every((q) => Boolean(answers[q.question]));

  return (
    <div className="mt-2.5 space-y-3">
      {questions.map((q) => {
        const picked = selected[q.question] ?? [];
        return (
          <div key={q.question} className="space-y-1.5">
            <div className="text-sm font-medium text-stone-800">{q.question}</div>
            {!!q.options?.length && (
              <div className="flex flex-col gap-1.5">
                {q.options.map((opt) => {
                  const active = picked.includes(opt.label);
                  return (
                    <button
                      key={opt.label} type="button" disabled={busy}
                      aria-pressed={active}
                      onClick={() => toggle(q, opt.label)}
                      className={`flex items-start gap-2 rounded-lg border px-2.5 py-2 text-left text-xs transition ${
                        active ? "border-stone-900 bg-stone-50 text-stone-900" : "border-stone-200 bg-white text-stone-700 hover:bg-stone-50"
                      }`}
                    >
                      {q.multiSelect ? (
                        <span
                          aria-hidden="true"
                          className={`mt-0.5 flex size-3.5 shrink-0 items-center justify-center rounded border ${
                            active ? "border-stone-900 bg-stone-900 text-white" : "border-stone-300 bg-white"
                          }`}
                        >
                          {active && <Check className="h-2.5 w-2.5" />}
                        </span>
                      ) : (
                        <span aria-hidden="true" className={`mt-1 size-2 shrink-0 rounded-full ${active ? "bg-stone-900" : "border border-stone-300"}`} />
                      )}
                      <span className="min-w-0 flex-1">
                        <span className="block font-medium text-stone-800">{opt.label}</span>
                        {opt.description && <span className="mt-0.5 block text-xs text-stone-500">{opt.description}</span>}
                      </span>
                    </button>
                  );
                })}
              </div>
            )}
            <Input
              value={custom[q.question] ?? ""}
              disabled={busy}
              onChange={(e) => setCustom((prev) => ({ ...prev, [q.question]: e.target.value }))}
              placeholder={t.customAnswerPlaceholder}
              className="text-sm"
            />
          </div>
        );
      })}
      <div className="flex flex-wrap items-center justify-end gap-2">
        <Button variant="ghost" size="sm" disabled={busy} onClick={onSkip}>{t.skipQuestion}</Button>
        <Button variant="primary" size="sm" disabled={busy || !ready} onClick={() => onSubmit(answers)}>{t.submitAnswers}</Button>
      </div>
    </div>
  );
}

export function PermissionCard({ permission: p, onDecide }: {
  permission: AskPermission; onDecide: (requestId: string, decision: ChatPermissionDecision, extra?: PermissionDecideExtra) => void;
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
      {p.kind === "ask_user_question" && p.questions?.length ? (
        <AskQuestionBody
          questions={p.questions}
          busy={busy}
          onSubmit={(answers) => onDecide(p.request_id, "allow_once", { answers })}
          onSkip={() => onDecide(p.request_id, "deny")}
        />
      ) : (
        <>
          <pre className="mt-2.5 max-h-48 overflow-auto whitespace-pre-wrap break-all rounded-lg border border-stone-200/80 bg-white px-3 py-2 font-mono text-xs leading-relaxed text-stone-800">{p.full_input || t.noArgs}</pre>
          <div className="mt-3 flex flex-wrap items-center justify-end gap-2">
            <Button variant="ghost" size="sm" disabled={busy} onClick={() => onDecide(p.request_id, "deny")}>{t.deny}</Button>
            {p.allow_session_available && <Button variant="secondary" size="sm" disabled={busy} onClick={() => onDecide(p.request_id, "allow_session")}>{p.allow_session_label || t.allowSession}</Button>}
            <Button variant="primary" size="sm" disabled={busy} onClick={() => onDecide(p.request_id, "allow_once")}>{t.allowOnce}</Button>
          </div>
        </>
      )}
    </DecisionCard>
  );
}
