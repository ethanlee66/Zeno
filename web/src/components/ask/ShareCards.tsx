import { Check, CornerDownRight, Layers, PenLine, Trash2 } from "lucide-react";
import { tr } from "../../i18n";
import type { Draft } from "../../types";
import { MarkdownBody } from "../MarkdownBody";
import { CardChip, DecisionCard, StatusPill } from "./DecisionCard";
import type { LegacyRow } from "./legacyRows";
import type { AskSteer } from "./useAskZeno";

/** Code-point offset (what the server counts) → UTF-16 index, snapped forward to a line start outside any code fence. */
export function steerCut(text: string, at: number): number {
  let i = 0;
  for (let n = 0; i < text.length && n < at; n++) i += (text.codePointAt(i) ?? 0) > 0xffff ? 2 : 1;
  if (i > 0 && i < text.length && text[i - 1] !== "\n") { const nl = text.indexOf("\n", i); i = nl === -1 ? text.length : nl + 1; }
  const fences = (s: string) => s.split("\n").filter((l) => l.trimStart().startsWith("```")).length;
  if (fences(text.slice(0, i)) % 2 === 1) {
    const close = text.slice(i).search(/^\s*```.*$/m);
    if (close === -1) return text.length;
    const nl = text.indexOf("\n", i + close);
    return nl === -1 ? text.length : nl + 1;
  }
  return i;
}

/** Rows of work handed out by a reply; `heading` names the group, old tasks carry their mark on each row. */
export function ShareTopicRows({ rows, heading, mark, domainShort }: {
  rows: Array<Pick<LegacyRow, "id" | "domain" | "title" | "status">>; heading?: string; mark?: string; domainShort: (id: string) => string | undefined;
}) {
  const t = tr().ask.topics;
  if (!rows.length) return null;
  return (
    <div className="rounded-xl border border-stone-200/90 bg-white">
      {heading && (
        <div className="flex items-center gap-2 border-b border-stone-100 px-3 py-2 text-xs font-medium text-stone-600">
          <Layers className="h-3.5 w-3.5 shrink-0 text-stone-400" />
          <span>{heading}</span>
        </div>
      )}
      <ul className="divide-y divide-stone-100">
        {rows.map((r) => (
          <li key={r.id} className="flex items-center gap-2 px-3 py-1.5 text-xs">
            {mark ? <span className="shrink-0 text-stone-400">{mark}</span> : <span className="size-1.5 shrink-0 rounded-full bg-stone-400" />}
            <span className="min-w-0 flex-1 truncate text-stone-800">{r.title}</span>
            <CardChip>{domainShort(r.domain) ?? r.domain}</CardChip>
            {r.status && <span className="shrink-0 text-stone-500">{t.state[r.status]}</span>}
          </li>
        ))}
      </ul>
    </div>
  );
}

export function ShareDraftCard({ draft, domainShort }: { draft: Draft; domainShort: (id: string) => string | undefined }) {
  const ta = tr().ask, td = ta.draft;
  const channel = td.channel[draft.channel] ?? td.channel.other;
  const dom = domainShort(draft.domain) ?? draft.domain;
  const chips = <><CardChip>{channel}</CardChip>{dom && <CardChip>{dom}</CardChip>}</>;
  if (draft.status === "discarded") {
    return (
      <DecisionCard state="muted" accent="amber" icon={PenLine} compact title={td.title} chips={chips} status={<StatusPill tone="muted" icon={Trash2}>{td.discarded}</StatusPill>}>
        <div className="mt-1.5 truncate text-xs text-stone-500">{td.toPrefix(draft.to || td.counterpart)}{draft.text}</div>
      </DecisionCard>
    );
  }
  const copied = draft.status === "copied";
  return (
    <DecisionCard
      state={copied ? "done" : "pending"} accent="amber" icon={PenLine} compact title={td.title} chips={chips}
      status={copied ? <StatusPill tone="success" icon={Check}>{ta.copied}</StatusPill> : <StatusPill tone="pending">{td.needsSend}</StatusPill>}
    >
      <div className="mt-2 space-y-1.5">
        <div className="text-xs text-stone-600"><span className="text-stone-400">{td.recipient}</span><span className="font-medium text-stone-900">{draft.to || td.unspecified}</span></div>
        <div className="whitespace-pre-wrap break-words rounded-lg border border-stone-200/80 bg-white px-3 py-2 text-sm leading-relaxed text-stone-800">{draft.text}</div>
        {draft.intent?.trim() && <div className="text-xs text-stone-500">{td.intent}{draft.intent}</div>}
      </div>
    </DecisionCard>
  );
}

/** Renders assistant Markdown body with any mid-reply inserted user steers drawn in place. */
export function ShareReplyBody({ body, steers }: { body: string; steers?: AskSteer[] }) {
  const ts = tr().ask.steer;
  const delivered = (steers ?? [])
    .filter((s) => s.status === "delivered")
    .map((s) => ({ s, cut: steerCut(body, s.at ?? 0) }))
    .sort((a, b) => a.cut - b.cut);
  if (!delivered.length) return body.trim() ? <MarkdownBody markdown={body} plain className="leading-[1.75] text-stone-800" /> : null;
  const parts: Array<{ text: string; marks: AskSteer[] }> = [];
  let pos = 0;
  for (const { s, cut } of delivered) {
    if (cut > pos || !parts.length) parts.push({ text: body.slice(pos, cut), marks: [] });
    parts[parts.length - 1].marks.push(s);
    pos = Math.max(pos, cut);
  }
  parts.push({ text: body.slice(pos), marks: [] });
  return (
    <div className="min-w-0">
      {parts.map((p, i) => (
        <div key={i}>
          {p.text.trim() && <MarkdownBody markdown={p.text} plain className="leading-[1.75] text-stone-800" />}
          {p.marks.map((s) => (
            <div key={s.key} className="my-2.5 flex justify-end">
              <div className="max-w-[85%] rounded-xl border border-stone-200/80 bg-white px-3 py-1.5">
                <div className="mb-0.5 flex items-center gap-1 text-xs text-stone-400">
                  <CornerDownRight className="h-3 w-3" />{ts.inserted}
                </div>
                <div className="whitespace-pre-wrap break-words text-sm leading-relaxed text-stone-900">{s.text}</div>
              </div>
            </div>
          ))}
        </div>
      ))}
    </div>
  );
}
