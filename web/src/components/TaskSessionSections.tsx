import { useEffect, useRef, useState } from "react";
import { AlertCircle, Check, Download, FileText, FileWarning, Inbox, ListChecks, Package, Paperclip, Plus, X } from "lucide-react";
import { deliverableUrl, fetchTodoArtifact } from "../api";
import { useDomains } from "../domains";
import { useT } from "../i18n";
import type { ActionProposal, AttachmentNote, TaskInputRef } from "../types";
import { errMsg } from "../utils/common";
import { formatWhen } from "../utils/todoMeta";
import { formatBytes } from "./ask/chatAttachments";
import { MarkdownBody } from "./MarkdownBody";
import { Badge, Button, Input, Skeleton, Tooltip } from "./ui";

/** Backend caps (`task_session::MAX_ACCEPTANCE` / `MAX_INPUTS`). */
export const MAX_ACCEPTANCE = 7;
export const MAX_INPUTS = 20;
/** Marks a local file the owner just added: name / size are resolved server-side on approval. */
export const UNCHECKED_SIZE = -1;

const sameInput = (a: TaskInputRef, b: TaskInputRef) => a.kind === b.kind && (a.path ?? "") === (b.path ?? "") && (a.session ?? "") === (b.session ?? "") && (a.id ?? "") === (b.id ?? "")
  && (a.source_id ?? "") === (b.source_id ?? "") && (a.attachment_id ?? "") === (b.attachment_id ?? "");
const inputKey = (it: TaskInputRef) => `${it.kind}|${it.path ?? ""}|${it.session ?? ""}|${it.id ?? ""}|${it.source_id ?? ""}|${it.attachment_id ?? ""}|${it.proposal ?? ""}|${it.index ?? ""}`;
/** Collected source-message attachments (third-party content) are listed apart from the owner's own inputs. */
export const isThirdParty = (it: TaskInputRef) => it.kind === "source_attachment" || Boolean(it.third_party);
const baseName = (p: string) => p.replace(/\/+$/, "").split("/").pop() || p;
/** Trimmed, de-duplicated checklist as the approve endpoint expects it. */
export const cleanAcceptance = (items: string[]) => Array.from(new Set(items.map((s) => s.trim()).filter(Boolean))).slice(0, MAX_ACCEPTANCE);
/** `[文件] 标题` is how WeChat attachments appear in message text. */
export const mentionsSourceFiles = (text: string) => text.includes("[文件]"); // i18n-ignore: matches the collector's attachment marker

function SectionLabel({ icon: Icon, label, extra }: { icon: typeof ListChecks; label: string; extra?: string }) {
  return (
    <div className="flex items-center gap-1.5 text-xs font-medium text-stone-500">
      <Icon className="h-3.5 w-3.5 text-stone-400" /><span>{label}</span>
      {extra && <span className="font-normal tabular-nums text-stone-400">{extra}</span>}
    </div>
  );
}

export function AcceptanceEditor({ items, onChange, disabled }: { items: string[]; onChange: (next: string[]) => void; disabled?: boolean }) {
  const tc = useT().verify.card;
  const focusIdx = useRef<number | null>(null);
  const rowRefs = useRef<(HTMLInputElement | null)[]>([]);
  useEffect(() => {
    if (focusIdx.current === null) return;
    rowRefs.current[focusIdx.current]?.focus();
    focusIdx.current = null;
  }, [items.length]);
  const full = items.length >= MAX_ACCEPTANCE;
  const add = () => { if (full) return; focusIdx.current = items.length; onChange([...items, ""]); };

  return (
    <div className="space-y-1.5">
      <SectionLabel icon={ListChecks} label={tc.acceptance} extra={items.length ? `${items.length}/${MAX_ACCEPTANCE}` : undefined} />
      {items.length === 0 && <p className="text-xs leading-relaxed text-stone-400">{tc.acceptanceEmpty}</p>}
      {items.length > 0 && (
        <ol className="space-y-1.5">
          {items.map((item, i) => (
            <li key={i} className="flex items-center gap-1.5">
              <span className="w-4 shrink-0 text-right font-mono text-xs tabular-nums text-stone-400">{i + 1}</span>
              <Input
                ref={(el) => { rowRefs.current[i] = el; }} size="sm" value={item} disabled={disabled} placeholder={tc.acceptancePlaceholder}
                aria-label={tc.acceptanceItemAria(i + 1)} wrapperClassName="min-w-0 flex-1"
                onChange={(e) => onChange(items.map((v, j) => (j === i ? e.target.value : v)))}
                onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing && i === items.length - 1 && item.trim()) { e.preventDefault(); add(); } }}
              />
              <Tooltip content={tc.acceptanceRemove}>
                <Button variant="ghost" size="icon-sm" disabled={disabled} aria-label={tc.acceptanceRemove} onClick={() => onChange(items.filter((_, j) => j !== i))} className="text-stone-400 hover:text-stone-700">
                  <X className="h-3.5 w-3.5" />
                </Button>
              </Tooltip>
            </li>
          ))}
        </ol>
      )}
      <Tooltip content={full ? tc.acceptanceMax(MAX_ACCEPTANCE) : undefined}>
        <span className="inline-flex">
          <Button variant="ghost" size="xs" disabled={disabled || full} onClick={add} className="text-stone-500 hover:text-stone-800">
            <Plus className="h-3 w-3" />{tc.acceptanceAdd}
          </Button>
        </span>
      </Tooltip>
    </div>
  );
}

export function AcceptanceList({ items }: { items: string[] }) {
  const tc = useT().verify.card;
  if (!items.length) return null;
  return (
    <div className="space-y-1">
      <SectionLabel icon={ListChecks} label={tc.acceptance} />
      <ol className="space-y-0.5 text-xs leading-relaxed text-stone-700">
        {items.map((item, i) => (
          <li key={i} className="flex gap-1.5"><span className="w-4 shrink-0 text-right font-mono tabular-nums text-stone-400">{i + 1}</span><span className="min-w-0 break-words">{item}</span></li>
        ))}
      </ol>
    </div>
  );
}

function InputRow({ input, onRemove, disabled }: { input: TaskInputRef; onRemove?: () => void; disabled?: boolean }) {
  const tc = useT().verify.card;
  const domains = useDomains();
  const badge = input.kind === "source_attachment" ? (tc.sourceKind[input.source_kind ?? ""] ?? tc.inputKind.source_attachment) : (tc.inputKind[input.kind] ?? input.kind);
  return (
    <li className="flex items-center gap-2 rounded-md px-1.5 py-1 hover:bg-stone-50">
      <FileText className="h-3.5 w-3.5 shrink-0 text-stone-400" />
      <span className="min-w-0 flex-1 truncate text-xs text-stone-700" title={input.path || input.name}>{input.name || baseName(input.path ?? "")}</span>
      <span className="shrink-0 text-xs tabular-nums text-stone-400">{input.size < 0 ? tc.inputCheckedOnApprove : formatBytes(input.size)}</span>
      <Badge tone="neutral" className="text-2xs">{badge}</Badge>
      {input.cross_domain && <Badge tone="warn" className="text-2xs">{tc.crossDomainInput(domains.labelOf(input.source_domain))}</Badge>}
      {onRemove && (
        <Tooltip content={tc.inputRemove}>
          <Button variant="ghost" size="icon-xs" disabled={disabled} aria-label={tc.inputRemove} onClick={onRemove} className="text-stone-400 hover:text-stone-700"><X className="h-3 w-3" /></Button>
        </Tooltip>
      )}
    </li>
  );
}

/** Ambiguous source attachment: the owner picks one candidate (or none) before approval. */
function PendingPick({ note, picked, onPick, disabled }: { note: AttachmentNote; picked?: string; onPick?: (id: string | null) => void; disabled?: boolean }) {
  const tc = useT().verify.card;
  return (
    <li className="space-y-1 rounded-md border border-amber-200/80 bg-amber-50/50 px-2 py-1.5">
      <div className="flex items-center gap-2">
        <FileText className="h-3.5 w-3.5 shrink-0 text-amber-600" />
        <span className="min-w-0 flex-1 truncate text-xs text-stone-700" title={note.name}>{note.name}</span>
        <Badge tone="neutral" className="text-2xs">{tc.sourceKind[note.source_kind] ?? note.source_kind}</Badge>
        <Badge tone="warn" className="text-2xs">{picked ? tc.picked : tc.pendingPick}</Badge>
      </div>
      <p className="text-xs leading-relaxed text-stone-500">{tc.pendingPickHelp}</p>
      <ul className="space-y-0.5">
        {(note.candidates ?? []).map((c) => {
          const on = picked === c.attachment_id;
          return (
            <li key={c.attachment_id} className="flex items-center gap-2 rounded-md px-1.5 py-0.5 hover:bg-white/70">
              <span className="min-w-0 flex-1 truncate text-xs text-stone-700" title={c.name}>{c.name}</span>
              <span className="shrink-0 text-xs tabular-nums text-stone-400">{formatBytes(c.size)}</span>
              {c.time && <span className="shrink-0 text-xs text-stone-400">{formatWhen(c.time, true)}</span>}
              {onPick && (
                <Button variant={on ? "soft" : "ghost"} size="xs" disabled={disabled} aria-label={on ? tc.unpick : tc.candidateAria(c.name)} onClick={() => onPick(on ? null : c.attachment_id)}>
                  {on ? <><Check className="h-3 w-3" />{tc.picked}</> : tc.pickCandidate}
                </Button>
              )}
            </li>
          );
        })}
      </ul>
    </li>
  );
}

/** Third-party files from the todo's source messages: auto inputs (removable), pending picks and unavailable ones. */
function ThirdPartySection({ items, notes, picks, onRemove, onPick, disabled }: {
  items: TaskInputRef[]; notes: AttachmentNote[]; picks?: Record<string, string>;
  onRemove?: (it: TaskInputRef) => void; onPick?: (key: string, id: string | null) => void; disabled?: boolean;
}) {
  const tc = useT().verify.card;
  const pending = notes.filter((n) => n.status === "pending_pick");
  const unavailable = notes.filter((n) => n.status === "unavailable");
  if (!items.length && !pending.length && !unavailable.length) return null;
  return (
    <div className="space-y-1.5 rounded-md border border-stone-200/80 bg-stone-50/60 px-2 py-1.5">
      <SectionLabel icon={Inbox} label={tc.thirdParty} extra={items.length ? String(items.length) : undefined} />
      {(onRemove || onPick) && (items.length > 0 || pending.length > 0) && <p className="text-xs leading-relaxed text-stone-500">{tc.thirdPartyHelp}</p>}
      {items.length > 0 && (
        <ul className="space-y-0.5">
          {items.map((it) => <InputRow key={inputKey(it)} input={it} disabled={disabled} onRemove={onRemove ? () => onRemove(it) : undefined} />)}
        </ul>
      )}
      {pending.length > 0 && (
        <ul className="space-y-1">
          {pending.map((n) => <PendingPick key={n.key} note={n} picked={picks?.[n.key]} disabled={disabled} onPick={onPick ? (id) => onPick(n.key, id) : undefined} />)}
        </ul>
      )}
      {unavailable.length > 0 && (
        <div className="space-y-0.5">
          <div className="flex items-center gap-1.5 text-xs text-stone-500"><FileWarning className="h-3.5 w-3.5 text-stone-400" />{tc.unavailableTitle}</div>
          <ul className="space-y-0.5">
            {unavailable.map((n) => (
              <li key={n.key} className="flex items-center gap-2 px-1.5 py-0.5">
                <span className="min-w-0 flex-1 truncate text-xs text-stone-500" title={n.name}>{n.name}</span>
                {n.size > 0 && <span className="shrink-0 text-xs tabular-nums text-stone-400">{formatBytes(n.size)}</span>}
                <Badge tone="neutral" className="text-2xs">{tc.sourceKind[n.source_kind] ?? n.source_kind}</Badge>
                <span className="shrink-0 text-xs text-stone-500">{tc.unavailableReason[n.reason ?? ""] ?? n.reason}</span>
              </li>
            ))}
          </ul>
        </div>
      )}
    </div>
  );
}

/** Pending-card input list. Local paths are validated by the backend on approval (existence, size, data-root refusal). */
export function InputsEditor({ items, onChange, disabled, sessionDir, sourceHasFiles, notes = [], picks, onPick }: {
  items: TaskInputRef[]; onChange: (next: TaskInputRef[]) => void; disabled?: boolean; sessionDir: boolean; sourceHasFiles?: boolean;
  /** `payload.source_attachments`: ambiguous (pick one) and unavailable source-message attachments. */
  notes?: AttachmentNote[]; picks?: Record<string, string>; onPick?: (key: string, attachmentId: string | null) => void;
}) {
  const tc = useT().verify.card;
  const own = items.filter((it) => !isThirdParty(it));
  const third = items.filter(isThirdParty);
  const remove = (it: TaskInputRef) => onChange(items.filter((x) => !sameInput(x, it)));
  const [path, setPath] = useState("");
  const [err, setErr] = useState<string | null>(null);

  function addPath() {
    const p = path.trim();
    if (!p) return;
    if (!p.startsWith("/") && !p.startsWith("~/")) { setErr(tc.inputNeedAbsolute); return; }
    if (items.length >= MAX_INPUTS) { setErr(tc.inputMax(MAX_INPUTS)); return; }
    const next: TaskInputRef = { kind: "local_file", path: p, name: baseName(p), size: UNCHECKED_SIZE };
    if (items.some((x) => sameInput(x, next))) { setErr(tc.inputDuplicate); return; }
    onChange([...items, next]); setPath(""); setErr(null);
  }

  return (
    <div className="space-y-1.5">
      <SectionLabel icon={Paperclip} label={tc.inputs} extra={items.length ? String(items.length) : undefined} />
      {own.length > 0 && (
        <ul className="space-y-0.5">
          {own.map((it) => <InputRow key={inputKey(it)} input={it} disabled={disabled} onRemove={() => remove(it)} />)}
        </ul>
      )}
      <ThirdPartySection items={third} notes={notes} picks={picks} onRemove={remove} onPick={onPick} disabled={disabled} />
      {sessionDir ? (
        <>
          <div className="flex items-center gap-1.5">
            <Input
              size="sm" value={path} disabled={disabled} placeholder={tc.inputPathPlaceholder} aria-label={tc.inputPathAria} error={Boolean(err)}
              wrapperClassName="min-w-0 flex-1" className={path ? "font-mono" : undefined}
              onChange={(e) => { setPath(e.target.value); if (err) setErr(null); }}
              onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) { e.preventDefault(); addPath(); } }}
            />
            <Button variant="secondary" size="sm" disabled={disabled || !path.trim()} onClick={addPath}><Plus className="h-3.5 w-3.5" />{tc.inputAdd}</Button>
          </div>
          {err ? <p className="text-xs text-rose-600">{err}</p> : <p className="text-xs leading-relaxed text-stone-400">{tc.inputsHelp}</p>}
          {sourceHasFiles && <p className="text-xs leading-relaxed text-stone-500">{tc.sourceFilesNote}</p>}
        </>
      ) : items.length > 0 && <p className="text-xs leading-relaxed text-stone-400">{tc.inputsCodeNote}</p>}
    </div>
  );
}

export function InputList({ items }: { items: TaskInputRef[] }) {
  const tc = useT().verify.card;
  if (!items.length) return null;
  const own = items.filter((it) => !isThirdParty(it));
  return (
    <div className="space-y-1">
      <SectionLabel icon={Paperclip} label={tc.inputs} extra={String(items.length)} />
      {own.length > 0 && <ul className="space-y-0.5">{own.map((it) => <InputRow key={inputKey(it)} input={it} />)}</ul>}
      <ThirdPartySection items={items.filter(isThirdParty)} notes={[]} />
    </div>
  );
}

/** Strips the backend's own file manifest from the `task_delivery` artifact; the list below renders it with downloads. */
function deliveryNotes(md: string): string {
  const cut = Math.max(md.lastIndexOf("\n### 交付物清单\n"), md.lastIndexOf("\n### Deliverables\n")); // i18n-ignore: backend artifact headings
  return (cut >= 0 ? md.slice(0, cut) : md).trim();
}

/** Harvested deliverables of a session-folder card: DELIVERY.md (via the todo's `task_delivery` artifact) + archived files. */
export function TaskDeliveryPanel({ proposal }: { proposal: ActionProposal }) {
  const tc = useT().verify.card;
  const td = tc.delivery;
  const delivery = proposal.receipt?.delivery ?? null;
  const todoId = proposal.todo_id ?? null;
  const archivedAt = delivery?.archived_at ?? "";
  const [notes, setNotes] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [loadErr, setLoadErr] = useState<string | null>(null);

  useEffect(() => {
    setNotes(null); setLoadErr(null);
    if (!todoId || !archivedAt || !delivery?.delivery_md) return;
    let cancelled = false;
    setLoading(true);
    fetchTodoArtifact(proposal.domain, todoId)
      .then((res) => {
        if (cancelled) return;
        const run = [...(res.artifact?.runs ?? [])].reverse().find((r) => r.kind === "task_delivery");
        setNotes(run ? deliveryNotes(run.markdown) : null);
      })
      .catch((err) => { if (!cancelled) setLoadErr(errMsg(err, td.loadFailed)); })
      .finally(() => { if (!cancelled) setLoading(false); });
    return () => { cancelled = true; };
  }, [proposal.domain, todoId, archivedAt, delivery?.delivery_md, td.loadFailed]);

  if (!delivery) return null;
  return (
    <div className="space-y-2.5 rounded-lg border border-stone-200/80 bg-white px-3 py-2.5">
      <div className="flex items-center justify-between gap-2">
        <SectionLabel icon={Package} label={td.title} extra={delivery.files.length ? String(delivery.files.length) : undefined} />
        {archivedAt && (
          <span className="text-xs text-stone-400">
            {(delivery.round ?? 0) > 0 && <>{td.round((delivery.round ?? 0) + 1)} · </>}{td.archivedAt(formatWhen(archivedAt, true))}
          </span>
        )}
      </div>

      {!delivery.delivery_md && (
        <div className="flex items-start gap-1.5 rounded-md border border-amber-200/90 bg-amber-50/80 px-2.5 py-1.5 text-xs leading-relaxed text-amber-900">
          <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-600" /><span>{td.missing}</span>
        </div>
      )}
      {loading && <div className="space-y-1.5"><Skeleton className="h-3 w-3/4" /><Skeleton className="h-3 w-1/2" /></div>}
      {loadErr && <p className="text-xs text-rose-600">{loadErr}</p>}
      {notes && <div className="max-h-96 overflow-y-auto border-l-2 border-stone-100 pl-3"><MarkdownBody markdown={notes} compact /></div>}

      {delivery.files.length > 0 ? (
        <ul className="space-y-0.5">
          {delivery.files.map((f) => (
            <li key={f.index} className="flex items-center gap-2 rounded-md px-1.5 py-1 hover:bg-stone-50">
              <span className="w-4 shrink-0 text-right font-mono text-xs tabular-nums text-stone-400">{f.index}</span>
              <FileText className="h-3.5 w-3.5 shrink-0 text-stone-400" />
              <span className="min-w-0 flex-1 truncate text-xs text-stone-700" title={f.name}>{f.name}</span>
              <span className="shrink-0 text-xs tabular-nums text-stone-400">{formatBytes(f.size)}</span>
              {f.suspected_secret && <Badge tone="danger" className="text-2xs">{td.secret}</Badge>}
              {f.stored ? (
                <a href={deliverableUrl(proposal.domain, proposal.id, f.index)} download className="inline-flex h-6 shrink-0 items-center gap-1 rounded-md px-2 text-xs font-medium text-stone-600 transition hover:bg-stone-100 hover:text-stone-900">
                  <Download className="h-3 w-3" />{td.download}
                </a>
              ) : <Badge tone="warn" className="text-2xs">{td.notStored}</Badge>}
            </li>
          ))}
        </ul>
      ) : <p className="text-xs text-stone-400">{td.noFiles}</p>}
      {delivery.ignored > 0 && <p className="text-xs text-stone-400">{td.ignored(delivery.ignored)}</p>}

      {delivery.reply_draft_id && <p className="border-t border-stone-100 pt-2 text-xs leading-relaxed text-emerald-700">{td.replyDraft}</p>}
      {delivery.reply_draft_error && <p className="border-t border-stone-100 pt-2 text-xs leading-relaxed text-amber-700">{td.replyError(delivery.reply_draft_error)}</p>}
    </div>
  );
}
