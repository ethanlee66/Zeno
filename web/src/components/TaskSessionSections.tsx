import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { AlertCircle, BookMarked, Check, ChevronRight, Cpu, Download, ExternalLink, FileText, FileWarning, FolderGit2, FolderOpen, GitBranch, Inbox, ListChecks, Package, Paperclip, Plus, X } from "lucide-react";
import { deliverableUrl, fetchTodoArtifact } from "../api";
import { useDomains } from "../domains";
import { useT } from "../i18n";
import type { ActionProposal, AttachmentNote, TaskInputRef } from "../types";
import type { SessionProgressSummary } from "../sessionDetailTypes";
import { errMsg, useCopyFeedback } from "../utils/common";
import { openLocalFile } from "../utils/localFile";
import { filePreviewBus, previewItemsFromDeliverables } from "../utils/filePreviewBus";
import { isMacPlatform, isWindowsPlatform } from "../utils/shortcuts";
import { formatWhen } from "../utils/todoMeta";
import type { ToastFn } from "../utils/useTodoActions";
import { formatBytes } from "./ask/chatAttachments";
import { getEffortDisplay } from "./ask/engineDisplay";
import { MarkdownBody } from "./MarkdownBody";
import { NotePickerPopover } from "./notes/NotePickerPopover";
import { SaveToObsidianDialog } from "./notes/SaveToObsidianDialog";
import { stripNextInput } from "./session/nextInput";
import { formatElapsedClock, resolveToolMeta } from "./sessionDetailHelpers";
import { Badge, Button, Checkbox, Collapsible, CopyIcon, Input, Skeleton, Tooltip } from "./ui";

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
const baseName = (p: string) => p.replace(/[/\\]+$/, "").split(/[/\\]/).pop() || p;
const isAbsolutePath = (p: string) => p.startsWith("/") || p.startsWith("~/") || p.startsWith("~\\") || /^[A-Za-z]:[/\\]/.test(p) || /^\\\\[^\\]+\\[^\\]+/.test(p);
/** Trimmed, de-duplicated checklist as the approve endpoint expects it. */
export const cleanAcceptance = (items: string[]) => Array.from(new Set(items.map((s) => s.trim()).filter(Boolean))).slice(0, MAX_ACCEPTANCE);
/** `[文件] 标题` is how WeChat attachments appear in message text. */
export const mentionsSourceFiles = (text: string) => text.includes("[文件]"); // i18n-ignore: matches the collector's attachment marker

const ACTIVE_SESSION_STATUSES = new Set(["running", "working", "in_progress", "executing", "queued", "pending", "waiting", "starting"]);
export interface LiveSessionSummary {
  status?: string; isActive: boolean; provider?: string; model?: string;
  startedAt?: string; updatedAt?: string; latestText?: string; fullText?: string;
  progress?: SessionProgressSummary;
}

export function parseSessionStatus(raw: Record<string, unknown>): LiveSessionSummary {
  const str = (v: unknown) => (typeof v === "string" ? v : undefined);
  const num = (v: unknown) => (typeof v === "number" && Number.isFinite(v) ? v : undefined);
  const status = str(raw.state) ?? str(raw.status);
  const isActive = Boolean(status && ACTIVE_SESSION_STATUSES.has(status.trim().toLowerCase()));
  let latestText: string | undefined;
  let fullText: string | undefined;
  const messages = Array.isArray(raw.messages) ? raw.messages : [];
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i] as Record<string, unknown>;
    if (str(m?.role)?.toLowerCase() === "user") continue;
    const text = stripNextInput(str(m?.text) ?? str(m?.content) ?? str(m?.summary) ?? "");
    if (text.trim()) {
      fullText = text.trim();
      latestText = fullText.slice(0, 260);
      break;
    }
  }
  const rawProg = raw.progress && typeof raw.progress === "object" ? (raw.progress as Record<string, unknown>) : null;
  const progress: SessionProgressSummary | undefined = rawProg ? {
    step_count: num(rawProg.step_count) ?? 0,
    active_steps: num(rawProg.active_steps) ?? 0,
    completed_steps: num(rawProg.completed_steps) ?? 0,
    current_label: str(rawProg.current_label),
    current_detail: str(rawProg.current_detail),
    started_at: str(rawProg.started_at),
    elapsed_seconds: num(rawProg.elapsed_seconds),
  } : undefined;
  return { status, isActive, provider: str(raw.provider), model: str(raw.model), startedAt: str(raw.started_at), updatedAt: str(raw.updated_at), latestText, fullText, progress };
}

/** True when a polled proposal carries newer status / harvest / QA / follow-up fields than `prev`. */
export function proposalStatusChanged(prev: ActionProposal, next: ActionProposal): boolean {
  const [a, b] = [prev.receipt, next.receipt];
  return prev.status !== next.status || prev.auto_state !== next.auto_state
    || prev.chat_followup?.followup_at !== next.chat_followup?.followup_at
    || prev.chat_followup?.reported !== next.chat_followup?.reported
    || a?.link !== b?.link || a?.model !== b?.model || a?.provider !== b?.provider
    || a?.design_phase !== b?.design_phase || a?.design_warning !== b?.design_warning
    || a?.harvested_at !== b?.harvested_at || a?.session_status !== b?.session_status
    || a?.result_summary !== b?.result_summary
    || a?.delivery?.archived_at !== b?.delivery?.archived_at;
}

/** Running progress preview (clickable to open live run details) or finished session Markdown summary. */
export function SessionSummaryBox({ running, latestText, finishedMarkdown, progress, onOpenDetail }: {
  running: boolean; latestText?: string; finishedMarkdown?: string;
  progress?: SessionProgressSummary; onOpenDetail?: () => void;
}) {
  const tc = useT().verify.card;
  const td = tc.detail;
  const [expanded, setExpanded] = useState(false);
  if (running) {
    const curLabel = progress?.current_label;
    const liveLine = curLabel
      ? curLabel === "thinking"
        ? td.thinkingNow
        : curLabel === "responding"
          ? td.respondingNow
          : td.executingNow(
              progress?.current_detail
                ? `${resolveToolMeta(curLabel).label} ${progress.current_detail}`
                : resolveToolMeta(curLabel).label,
            )
      : latestText || tc.agentWorking;
    const metaBits = [
      progress && progress.step_count > 0 ? td.stepCount(progress.step_count) : "",
      typeof progress?.elapsed_seconds === "number" && progress.elapsed_seconds > 0 ? formatElapsedClock(progress.elapsed_seconds) : "",
    ].filter(Boolean).join(" · ");
    if (onOpenDetail) {
      return (
        <button
          type="button"
          onClick={onOpenDetail}
          className="group flex w-full cursor-pointer items-center gap-2.5 rounded-lg border border-stone-200/80 bg-white px-3 py-2 text-left text-xs text-stone-600 transition hover:border-indigo-300/80 hover:bg-indigo-50/30 focus-visible:ring-2 focus-visible:ring-indigo-500/40"
        >
          <span aria-hidden="true" className="size-2 shrink-0 rounded-full bg-indigo-500 animate-pulse" />
          <span className={`min-w-0 flex-1 truncate leading-relaxed ${curLabel || latestText ? "text-stone-700" : "text-stone-400"}`}>
            {liveLine}
          </span>
          {metaBits && <span className="shrink-0 tabular-nums text-stone-400">{metaBits}</span>}
          <ChevronRight className="h-3.5 w-3.5 shrink-0 text-stone-400 transition-transform group-hover:translate-x-0.5 group-hover:text-indigo-600" aria-hidden="true" />
        </button>
      );
    }
    return (
      <div className="rounded-lg border border-stone-200/80 bg-white px-3 py-2 text-xs text-stone-600">
        {latestText ? <p className="line-clamp-3 leading-relaxed">{latestText}</p> : <p className="text-stone-400">{tc.agentWorking}</p>}
      </div>
    );
  }
  const md = finishedMarkdown?.trim();
  if (!md) return null;
  const isLong = md.length > 260 || md.split("\n").length > 5;
  return (
    <div className="rounded-lg border border-stone-200/80 bg-white px-3 py-2">
      <div className={!expanded && isLong ? "relative max-h-36 overflow-hidden" : undefined}>
        <MarkdownBody markdown={md} compact className="text-xs leading-relaxed text-stone-700" />
        {!expanded && isLong && (
          <div aria-hidden="true" className="pointer-events-none absolute inset-x-0 bottom-0 h-8 bg-gradient-to-t from-white to-transparent" />
        )}
      </div>
      {isLong && (
        <button
          type="button" onClick={() => setExpanded((v) => !v)}
          className="mt-1.5 inline-flex cursor-pointer items-center gap-1 text-xs font-medium text-stone-500 transition hover:text-stone-800"
        >
          <span>{expanded ? tc.collapseSummary : tc.expandSummary}</span>
        </button>
      )}
    </div>
  );
}

/** Compact metadata strip for an executed task session: workspace, branch, model/effort, and subtle ID copy icon. */
export function SessionMetaStrip({ ownSessionDir, repoName, branch, model, effortVal, sourceLabel, sessionId }: {
  ownSessionDir: boolean; repoName: string; branch?: string | null; model?: string | null;
  effortVal?: string; sourceLabel?: string | null; sessionId?: string;
}) {
  const tc = useT().verify.card;
  const copyId = useCopyFeedback(1400);
  const effort = effortVal ? getEffortDisplay(effortVal) : null;
  return (
    <div className="flex flex-wrap items-center gap-1.5 text-xs text-stone-600">
      <span className="inline-flex items-center gap-1 rounded-md border border-stone-200 bg-white px-2 py-0.5 font-medium text-stone-700">
        {ownSessionDir ? <><FolderOpen className="h-3 w-3 text-stone-400" />{tc.sessionDir}</> : <><FolderGit2 className="h-3 w-3 text-stone-400" />{repoName}</>}
      </span>
      {branch && (
        <span className="inline-flex items-center gap-1 rounded-md border border-indigo-200/80 bg-indigo-50/70 px-2 py-0.5 font-mono text-indigo-700">
          <GitBranch className="h-3 w-3" />{branch}
        </span>
      )}
      {model && (
        <Tooltip content={sourceLabel ?? undefined}>
          <span className="inline-flex items-center gap-1.5 rounded-md border border-stone-200 bg-white px-2 py-0.5 font-mono text-stone-600">
            <Cpu className="h-3 w-3 text-stone-400" /><span>{model}</span>
            {effort && (
              <span className="inline-flex items-center gap-1 font-sans text-stone-500">
                <span className="size-1.5 rounded-full" style={{ backgroundColor: effort.dotColor, boxShadow: `0 0 5px ${effort.glowColor}` }} />
                {effort.label}
              </span>
            )}
          </span>
        </Tooltip>
      )}
      {sessionId && (
        <Tooltip content={tc.copySession}>
          <Button variant="ghost" size="icon-xs" aria-label={tc.copySession} onClick={() => copyId.copy(sessionId)} className="ml-auto text-stone-400 hover:text-stone-700">
            <CopyIcon copied={copyId.copied} className="h-3 w-3" />
          </Button>
        </Tooltip>
      )}
    </div>
  );
}

export function CheckLabel({ checked, disabled, onChange, label, icon, className = "" }: {
  checked: boolean; disabled?: boolean; onChange: (next: boolean) => void; label: string; icon?: ReactNode; className?: string;
}) {
  return (
    <div className={`flex items-center gap-1.5 ${className}`}>
      <Checkbox checked={checked} disabled={disabled} onCheckedChange={onChange} aria-label={label} />
      <button type="button" disabled={disabled} onClick={() => onChange(!checked)} className="flex cursor-pointer items-center gap-1.5 text-left disabled:cursor-not-allowed disabled:opacity-50">
        {icon}<span>{label}</span>
      </button>
    </div>
  );
}

/** Waiting / queued notice banners for full-auto or Ask Zeno sub-agent task session cards. */
export function SessionAutoBanners({ autoWaiting, autoQueued, isSpawn, stopButton }: {
  autoWaiting: ActionProposal["waiting_inputs"] | null; autoQueued: boolean; isSpawn: boolean; stopButton: ReactNode;
}) {
  const tc = useT().verify.card;
  if (autoWaiting) {
    return (
      <div className="mt-2.5 flex flex-wrap items-start justify-between gap-2 rounded-lg border border-amber-200/90 bg-amber-50/80 px-3 py-2 text-xs text-amber-900">
        <div className="min-w-0 flex-1 space-y-0.5 leading-relaxed">
          {autoWaiting.files.length > 0 && <div className="break-words font-medium">{tc.autoWaitingFiles(autoWaiting.files.join(tc.autoWaitingSep))}</div>}
          {(autoWaiting.picks?.length ?? 0) > 0 && <div className="break-words font-medium">{tc.autoWaitingPicks((autoWaiting.picks ?? []).join(tc.autoWaitingSep))}</div>}
          <div className="text-amber-800">{tc.autoWaitingHint}</div>
        </div>
        {stopButton}
      </div>
    );
  }
  if (autoQueued) {
    return (
      <div className="mt-2.5 flex flex-wrap items-center justify-between gap-2 rounded-lg border border-violet-200/80 bg-violet-50/60 px-3 py-2 text-xs text-violet-800">
        <span className="min-w-0 flex-1 leading-relaxed">{isSpawn ? tc.spawnQueuedHint : tc.autoQueuedHint}</span>
        {stopButton}
      </div>
    );
  }
  return null;
}

/** Collapsible read-only acceptance checklist & input materials on an executed task session card. */
export function ExecutedSpecCollapse({ acceptance, inputs, resetKey }: { acceptance: string[]; inputs: TaskInputRef[]; resetKey: string }) {
  const tc = useT().verify.card;
  const [open, setOpen] = useState(false);
  useEffect(() => { setOpen(false); }, [resetKey]);
  if (!acceptance.length && !inputs.length) return null;
  return (
    <div className="overflow-hidden rounded-lg border border-stone-200/80 bg-white/80">
      <button type="button" onClick={() => setOpen((v) => !v)} aria-expanded={open}
        className="flex w-full cursor-pointer items-center gap-1.5 px-3 py-2 text-left text-xs font-medium text-stone-600 transition hover:bg-stone-50/70 hover:text-stone-900">
        <ListChecks className="h-3.5 w-3.5 shrink-0 text-stone-400" />
        <span className="min-w-0 flex-1 truncate">{tc.specSummary(acceptance.length, inputs.length)}</span>
        <ChevronRight className={`h-3.5 w-3.5 shrink-0 text-stone-400 transition-transform duration-200 ${open ? "rotate-90" : ""}`} />
      </button>
      <Collapsible open={open}>
        <div className="space-y-2.5 border-t border-stone-100 px-3 py-2.5">
          <AcceptanceList items={acceptance} />
          <InputList items={inputs} />
        </div>
      </Collapsible>
    </div>
  );
}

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
export function InputsEditor({ domain, items, onChange, disabled, sessionDir, sourceHasFiles, notes = [], picks, onPick }: {
  domain?: string; items: TaskInputRef[]; onChange: (next: TaskInputRef[]) => void; disabled?: boolean; sessionDir: boolean; sourceHasFiles?: boolean;
  /** `payload.source_attachments`: ambiguous (pick one) and unavailable source-message attachments. */
  notes?: AttachmentNote[]; picks?: Record<string, string>; onPick?: (key: string, attachmentId: string | null) => void;
}) {
  const tc = useT().verify.card;
  const own = items.filter((it) => !isThirdParty(it));
  const third = items.filter(isThirdParty);
  const remove = (it: TaskInputRef) => onChange(items.filter((x) => !sameInput(x, it)));
  const [path, setPath] = useState("");
  const [err, setErr] = useState<string | null>(null);
  const selectedLocalPaths = useMemo(() => new Set(items.filter((x) => x.kind === "local_file" && x.path).map((x) => x.path as string)), [items]);

  function addPath() {
    const p = path.trim();
    if (!p) return;
    if (!isAbsolutePath(p)) { setErr(tc.inputNeedAbsolute); return; }
    if (items.length >= MAX_INPUTS) { setErr(tc.inputMax(MAX_INPUTS)); return; }
    const next: TaskInputRef = { kind: "local_file", path: p, name: baseName(p), size: UNCHECKED_SIZE };
    if (items.some((x) => sameInput(x, next))) { setErr(tc.inputDuplicate); return; }
    onChange([...items, next]); setPath(""); setErr(null);
  }

  function addObsidianNote(absPath: string, relPath: string, size: number) {
    if (items.length >= MAX_INPUTS) { setErr(tc.inputMax(MAX_INPUTS)); return; }
    const next: TaskInputRef = { kind: "local_file", path: absPath, name: relPath, size };
    if (items.some((x) => sameInput(x, next))) { setErr(tc.inputDuplicate); return; }
    onChange([...items, next]); setErr(null);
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
          <div className="flex flex-wrap items-center gap-1.5">
            <Input
              size="sm" value={path} disabled={disabled} placeholder={tc.inputPathPlaceholder(isWindowsPlatform(window.zenoDesktop?.platform))} aria-label={tc.inputPathAria} error={Boolean(err)}
              wrapperClassName="min-w-0 flex-1" className={path ? "font-mono" : undefined}
              onChange={(e) => { setPath(e.target.value); if (err) setErr(null); }}
              onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) { e.preventDefault(); addPath(); } }}
            />
            <Button variant="secondary" size="sm" disabled={disabled || !path.trim()} onClick={addPath}><Plus className="h-3.5 w-3.5" />{tc.inputAdd}</Button>
            {domain && (
              <NotePickerPopover
                domain={domain}
                disabled={disabled}
                selectedPaths={selectedLocalPaths}
                onSelect={(n) => addObsidianNote(n.abs_path, n.rel_path, n.size)}
              />
            )}
          </div>
          {err && <p className="text-xs text-rose-600">{err}</p>}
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

/** To-do chats are told not to write DELIVERY.md, so only other sessions can miss it. */
const isMissingDeliveryNotes = (p: ActionProposal) =>
  !p.receipt?.delivery?.delivery_md && !(p.created_by === "todo_ade" && !p.payload.acceptance?.length);

/** False when {@link TaskDeliveryPanel} would have nothing to show. */
export const hasDeliveryContent = (p: ActionProposal): boolean => {
  const d = p.receipt?.delivery;
  return Boolean(d && (d.files.length > 0 || d.delivery_md || isMissingDeliveryNotes(p)));
};

/** Folder of the files the session is still working on, when it is Zeno's own (never a repository) and still there. */
function liveDeliverablesDir(p: ActionProposal): string | null {
  const dir = p.receipt?.session_dir?.replace(/[/\\]+$/, "");
  if (!dir || p.receipt?.workspace_reclaimed_at || !dir.replace(/\\/g, "/").includes("/session-workspaces/")) return null;
  return `${dir}/deliverables`;
}

/** Windows folders are recorded with backslashes, file names always with `/`. */
const livePath = (dir: string, name: string) => (dir.includes("\\") ? `${dir}/${name}`.replace(/\//g, "\\") : `${dir}/${name}`);

/** Desktop app: opens the live file or shows it in its folder; the archived copy is downloaded when that fails. */
function LiveFileActions({ path, name, archivedUrl, onToast }: { path: string; name: string; archivedUrl: string | null; onToast?: ToastFn }) {
  const td = useT().verify.card.delivery;
  const tx = useT().misc.richText;
  const [busy, setBusy] = useState(false);
  const revealLabel = isMacPlatform(window.zenoDesktop?.platform) ? tx.revealMac : tx.revealOther;

  async function open(reveal: boolean) {
    if (busy) return;
    setBusy(true);
    try {
      const res = await openLocalFile(path, reveal);
      if (res.ok) return;
      if (!archivedUrl) { onToast?.(res.error || tx.openFailed); return; }
      const link = document.createElement("a");
      link.href = archivedUrl;
      link.download = "";
      link.click();
      onToast?.(td.openedArchived);
    } finally { setBusy(false); }
  }

  return (
    <span className="flex shrink-0 items-center">
      <Tooltip content={td.open}>
        <Button variant="ghost" size="icon-xs" disabled={busy} aria-label={tx.openFile(name)} onClick={() => void open(false)}>
          <ExternalLink className="h-3.5 w-3.5" aria-hidden="true" />
        </Button>
      </Tooltip>
      <Tooltip content={revealLabel}>
        <Button variant="ghost" size="icon-xs" disabled={busy} aria-label={`${revealLabel} ${name}`} onClick={() => void open(true)}>
          <FolderOpen className="h-3.5 w-3.5" aria-hidden="true" />
        </Button>
      </Tooltip>
    </span>
  );
}

/** Harvested deliverables of a session-folder card: DELIVERY.md (via the todo's `task_delivery` artifact) + archived files.
 *  `bare`: no frame of its own, for a container that already has one. */
export function TaskDeliveryPanel({ proposal, bare = false, onToast }: { proposal: ActionProposal; bare?: boolean; onToast?: ToastFn }) {
  const tc = useT().verify.card;
  const tn = useT().notes.saveDialog;
  const tw = useT().todos.workbench;
  const td = tc.delivery;
  const delivery = proposal.receipt?.delivery ?? null;
  const deliverablePreviews = useMemo(
    () => (delivery ? previewItemsFromDeliverables(proposal.domain, proposal.id, delivery.files) : []),
    [delivery, proposal.domain, proposal.id],
  );
  const todoId = proposal.todo_id ?? null;
  const archivedAt = delivery?.archived_at ?? "";
  const [notes, setNotes] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [loadErr, setLoadErr] = useState<string | null>(null);
  const [exportOpen, setExportOpen] = useState(false);
  const hasMdFiles = Boolean(delivery?.files.some((f) => f.stored && f.name.toLowerCase().endsWith(".md")));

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

  if (!delivery || !hasDeliveryContent(proposal)) return null;
  const liveDir = window.zenoDesktop?.openLocalFile ? liveDeliverablesDir(proposal) : null;
  return (
    <div className={bare ? "space-y-2" : "space-y-2.5 rounded-lg border border-stone-200/80 bg-white px-3 py-2.5"}>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <SectionLabel icon={Package} label={td.title} extra={delivery.files.length ? String(delivery.files.length) : undefined} />
        <div className="flex items-center gap-2">
          {archivedAt && (
            <span className="text-xs text-stone-400">
              {(delivery.round ?? 0) > 0 && <>{td.round((delivery.round ?? 0) + 1)} · </>}{td.archivedAt(formatWhen(archivedAt, true))}
            </span>
          )}
          {delivery.delivery_md && (
            <Button variant="ghost" size="xs" onClick={() => setExportOpen(true)}>
              <BookMarked className="h-3 w-3" aria-hidden="true" />
              {tn.triggerDelivery}
            </Button>
          )}
        </div>
      </div>

      {isMissingDeliveryNotes(proposal) && (
        <div className="flex items-start gap-1.5 rounded-md border border-amber-200/90 bg-amber-50/80 px-2.5 py-1.5 text-xs leading-relaxed text-amber-900">
          <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-600" /><span>{td.missing}</span>
        </div>
      )}
      {loading && <div className="space-y-1.5"><Skeleton className="h-3 w-3/4" /><Skeleton className="h-3 w-1/2" /></div>}
      {loadErr && <p className="text-xs text-rose-600">{loadErr}</p>}
      {notes && <div className="max-h-96 overflow-y-auto border-l-2 border-stone-100 pl-3"><MarkdownBody markdown={notes} compact /></div>}

      {delivery.files.length > 0 && (
        <ul className="space-y-0.5">
          {delivery.files.map((f) => {
            const pvIdx = f.stored ? deliverablePreviews.findIndex((p) => p.key === `deliverable:${proposal.domain}:${proposal.id}:${f.index}`) : -1;
            return (
              <li key={f.index} className="flex items-center gap-2 rounded-md px-1.5 py-1 hover:bg-stone-50">
                <span className="w-4 shrink-0 text-right font-mono text-xs tabular-nums text-stone-400">{f.index}</span>
                <FileText className="h-3.5 w-3.5 shrink-0 text-stone-400" aria-hidden="true" />
                {pvIdx >= 0 ? (
                  <button
                    type="button"
                    onClick={() => filePreviewBus.open({ items: deliverablePreviews, index: pvIdx })}
                    aria-label={tw.previewAttachment(f.name)}
                    title={f.name}
                    className="min-w-0 flex-1 cursor-pointer truncate rounded text-left text-xs text-stone-700 underline-offset-2 transition hover:text-stone-900 hover:underline focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
                  >
                    {f.name}
                  </button>
                ) : (
                  <span className="min-w-0 flex-1 truncate text-xs text-stone-700" title={f.name}>{f.name}</span>
                )}
                <span className="shrink-0 text-xs tabular-nums text-stone-400">{formatBytes(f.size)}</span>
                {f.suspected_secret && <Badge tone="danger" className="text-2xs">{td.secret}</Badge>}
                {!f.stored && <Badge tone="warn" className="text-2xs">{td.notStored}</Badge>}
                {liveDir ? (
                  <LiveFileActions
                    path={livePath(liveDir, f.name)}
                    name={f.name}
                    archivedUrl={f.stored ? deliverableUrl(proposal.domain, proposal.id, f.index) : null}
                    onToast={onToast}
                  />
                ) : f.stored && (
                  <a href={deliverableUrl(proposal.domain, proposal.id, f.index)} download className="inline-flex h-6 shrink-0 items-center gap-1 rounded-md px-2 text-xs font-medium text-stone-600 transition hover:bg-stone-100 hover:text-stone-900">
                    <Download className="h-3 w-3" aria-hidden="true" />{td.download}
                  </a>
                )}
              </li>
            );
          })}
        </ul>
      )}
      {delivery.ignored > 0 && <p className="text-xs text-stone-400">{td.ignored(delivery.ignored)}</p>}

      {delivery.reply_draft_id && <p className="border-t border-stone-100 pt-2 text-xs leading-relaxed text-emerald-700">{td.replyDraft}</p>}
      {delivery.reply_draft_error && <p className="border-t border-stone-100 pt-2 text-xs leading-relaxed text-amber-700">{td.replyError(delivery.reply_draft_error)}</p>}
      <SaveToObsidianDialog
        open={exportOpen}
        source={exportOpen ? {
          domain: proposal.domain,
          title: proposal.payload.title,
          sourceKind: "task_session",
          todoId: proposal.todo_id ?? undefined,
          sourceIds: proposal.source_ids,
          proposalId: proposal.id,
          hasDeliverableFiles: hasMdFiles,
        } : null}
        onClose={() => setExportOpen(false)}
        onToast={onToast}
      />
    </div>
  );
}
