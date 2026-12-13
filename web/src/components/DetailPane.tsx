import { useEffect, useMemo, useRef, useState, type ReactNode, type RefObject } from "react";
import { motion } from "motion/react";
import { AlarmClock, ArrowUpRight, CalendarClock, Check, ChevronDown, FileText, GitMerge, ListChecks, Loader2, PenLine, Sparkles, Terminal, X } from "lucide-react";
import { draftSessionProposal, fetchProposals, updateTodo } from "../api";
import { DOM_CLS, domStyle, useDomains } from "../domains";
import type { ActionProposal, BriefAiAction, BriefDecision, DomainId, DomainRepo, DomainScope, MergeHint, OverviewResponse, TodoItem } from "../types";
import { tr, useT } from "../i18n";
import { cacheDomainRepos, errMsg, useDomainRepos } from "../utils/common";
import {
  areSimilarTexts, buildDetailSections, cleanBriefHeading, cleanTodoTitle, mergeHintFor, parseBackgroundTimeline,
  suggestCardAiAction, type BriefEntity, type ProposalEntity, type Segment, type TodoEntity,
} from "../utils/cockpit";
import { FAST_EASE } from "../utils/motion";
import { renderInlineRich, stripMarkdownToPlain } from "../utils/richText";
import { formatWhen } from "../utils/todoMeta";
import type { ToastFn } from "../utils/useTodoActions";
import { BriefOverview, DECISION_META, domainBadgeInfo, type OpenMessageFn } from "./BriefPanel";
import { ZenoGlyph } from "./ZenoLogo";
import { MessageContext } from "./MessageContext";
import { SessionApprovalCard } from "./SessionApprovalCard";
import { AwaitingDeliveryActions } from "./AwaitingDelivery";
import { DueBadge, TodoActionsMenu } from "./TodoBits";
import { Badge, Button, Popover, PopoverContent, PopoverTrigger, Tooltip } from "./ui";

export interface AskZenoLaunch { domain: DomainScope; todoId?: string; title?: string; initialPrompt?: string; }
export type QueueEntity = BriefEntity | TodoEntity | ProposalEntity;

export interface DetailPaneProps {
  entity: QueueEntity | null; now: Date; domainScope: DomainScope; data: OverviewResponse;
  detailRef: RefObject<HTMLDivElement | null>; onOpenMessage: OpenMessageFn; onAskZeno?: (launch: AskZenoLaunch) => void;
  onChanged?: () => void; onProposalUpdated?: (next: ActionProposal) => void; onToast?: ToastFn; onClose?: () => void; actionBar: ReactNode;
}

const SINGLE_TIME_PREFIX_RE = /^((?:(?:20\d{2}-)?\d{1,2}-\d{1,2}\s+)?\d{1,2}:\d{2}(?:\s*[–-]\s*\d{1,2}:\d{2})?)\s+(.+)$/;
const AI_STOP_BIGRAMS = new Set(["今日", "明天", "明日", "本周", "下周", "点头", "头后", "可以", "可先", "回复", "确认", "草稿", "简短", "清单"]); // i18n-ignore: matches Chinese keywords in todo text

/** Best keyword match among the domain's repos (null ⇒ let the backend match across domains, else a session folder). */
function matchTaskRepo(plainTitle: string, detailLines: string[], linkUrls: string[], repos: DomainRepo[]): DomainRepo | null {
  const existing = repos.filter((r) => r.exists);
  if (!existing.length) return null;
  const hay = `${plainTitle}\n${detailLines.join("\n")}\n${linkUrls.join("\n")}`.toLowerCase();
  let bestScore = 0; let bestRepo: DomainRepo | null = null;
  for (const r of existing) {
    let score = r.name.length >= 2 && hay.includes(r.name.toLowerCase()) ? 10 : 0;
    if (r.cnb_repo) {
      const cnbL = r.cnb_repo.toLowerCase();
      if (hay.includes(cnbL)) score += 15;
      else { const tail = cnbL.split("/").pop() ?? ""; if (tail.length >= 3 && hay.includes(tail)) score += 8; }
    }
    for (const kw of r.keywords ?? []) { const kwL = kw.trim().toLowerCase(); if (kwL.length >= 2 && hay.includes(kwL)) score += 5; }
    if (score > bestScore) { bestScore = score; bestRepo = r; }
  }
  return bestRepo;
}

function matchesAiReady(plainTitle: string, aiItem: BriefAiAction): boolean {
  const norm = (s: string) => stripMarkdownToPlain(s).replace(/[\s，。、；：！？,.;:!?「」『』“”"'"`'~～·•—\-()（）【】[\]]+/g, "").toLowerCase(); // i18n-ignore: matches Chinese keywords in todo text
  const [nt, na] = [norm(plainTitle), norm(`${aiItem.title} ${aiItem.detail}`)];
  if (nt.length < 3 || na.length < 3) return false;
  if (areSimilarTexts(plainTitle, `${aiItem.title} ${aiItem.detail}`, 0.35)) return true;
  const bigrams = new Set<string>();
  for (let i = 0; i < nt.length - 1; i++) { const bg = nt.slice(i, i + 2); if (!AI_STOP_BIGRAMS.has(bg)) bigrams.add(bg); }
  let hits = 0;
  for (const bg of bigrams) if (na.includes(bg)) hits++;
  return hits >= 3;
}

const prioPillCls = (p: string) =>
  p === "P0" ? "border border-rose-200/80 bg-rose-50 text-rose-700"
    : p === "P1" ? "border border-amber-200/70 bg-amber-50 text-amber-800"
    : "bg-stone-100 text-stone-600";

function makeReopenTodo(domain: DomainId | null, todo: TodoItem | null | undefined, onChanged?: () => void, onToast?: ToastFn) {
  if (!domain || !todo) return undefined;
  return async () => {
    try {
      await updateTodo({ domain, id: todo.id, version: todo.version, done: false, rejected: false, move_to_section: "active" });
      onChanged?.(); onToast?.(tr().todos.detail.reopened);
    } catch (err) { onToast?.(errMsg(err, tr().todos.detail.reopenFailed)); }
  };
}

function AskZenoSplitButton({ domain, todoId, plainTitle, onAskZeno }: {
  domain: DomainScope; todoId?: string; plainTitle: string; onAskZeno: (launch: AskZenoLaunch) => void;
}) {
  const ai = useT().todos.ai;
  const [open, setOpen] = useState(false);
  useEffect(() => { setOpen(false); }, [domain, todoId, plainTitle]);

  const quickPrompts = useMemo(() => [
    {
      id: "steps",
      label: ai.steps,
      icon: ListChecks,
      prompt: ai.stepsPrompt(plainTitle),
    },
    {
      id: "draft",
      label: ai.reply,
      icon: PenLine,
      prompt: ai.draftPrompt(plainTitle),
    },
    {
      id: "summary",
      label: ai.summary,
      icon: FileText,
      prompt: ai.summaryPrompt(plainTitle),
    },
  ], [plainTitle, ai]);

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <div className="inline-flex h-7 shrink-0 items-center rounded-lg border border-stone-200/90 bg-white shadow-2xs transition-colors hover:border-stone-300">
        <button
          type="button"
          onClick={() => onAskZeno({ domain, todoId, title: plainTitle })}
          className="inline-flex h-full items-center gap-1.5 rounded-l-[7px] px-2.5 text-xs font-medium text-stone-700 transition hover:bg-stone-50 hover:text-stone-900 active:scale-[0.98] focus-visible:relative focus-visible:z-10 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-stone-900/15"
        >
          <ZenoGlyph className="h-3.5 w-3.5 text-amber-700" />
          <span>{ai.ask}</span>
        </button>
        <span aria-hidden="true" className="h-3.5 w-px bg-stone-200/90" />
        <Tooltip content={ai.more} disabled={open}>
          <PopoverTrigger asChild>
            <button
              type="button"
              aria-label={ai.moreAria}
              className={`inline-flex h-full items-center justify-center rounded-r-[7px] px-1.5 transition focus-visible:relative focus-visible:z-10 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-stone-900/15 ${open ? "bg-stone-100 text-stone-900" : "text-stone-400 hover:bg-stone-50 hover:text-stone-700"}`}
            >
              <ChevronDown className={`h-3.5 w-3.5 transition-transform duration-150 ${open ? "rotate-180" : ""}`} />
            </button>
          </PopoverTrigger>
        </Tooltip>
      </div>
      <PopoverContent align="end" sideOffset={6} className="w-44 p-1">
        <div role="menu" aria-label={ai.menuAria} className="space-y-0.5">
          {quickPrompts.map(({ id, label, icon: Icon, prompt }) => (
            <button
              key={id}
              type="button"
              role="menuitem"
              onClick={() => {
                setOpen(false);
                onAskZeno({ domain, todoId, title: plainTitle, initialPrompt: prompt });
              }}
              className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left text-xs font-medium text-stone-700 transition hover:bg-stone-100 hover:text-stone-900 focus-visible:bg-stone-100 focus-visible:outline-none"
            >
              <Icon className="h-3.5 w-3.5 shrink-0 text-stone-400" />
              <span>{label}</span>
            </button>
          ))}
        </div>
      </PopoverContent>
    </Popover>
  );
}

function DetailHeader({ dInfo, priority, statusText, statusBadgeCls, extraBadges, actions, titleRaw, linkedTodo, onMsg }: {
  dInfo: ReturnType<typeof domainBadgeInfo>; priority: string; statusText: string; statusBadgeCls: string;
  extraBadges?: ReactNode; actions?: ReactNode; titleRaw: string; linkedTodo?: string; onMsg?: (id: string) => void;
}) {
  const linkedLabel = useT().todos.detail.linkedTodo;
  return (
    <div className="space-y-2.5 border-b border-stone-100 pb-4">
      <div className="flex items-start justify-between gap-3">
        <div className="flex min-h-7 flex-wrap items-center gap-1.5 text-xs">
          <span className={`inline-flex items-center gap-1.5 rounded-md px-2 py-0.5 text-xs font-medium leading-4 ${dInfo.id ? DOM_CLS.chip : "bg-stone-100 text-stone-600"}`} style={dInfo.id ? domStyle(dInfo.color) : undefined}>
            <span className={`h-1.5 w-1.5 rounded-full ${dInfo.id ? DOM_CLS.dot : "bg-stone-400"}`} />{dInfo.label}
          </span>
          {priority && <span className={`rounded-md px-2 py-0.5 text-xs font-semibold leading-4 ${prioPillCls(priority)}`}>{priority}</span>}
          <span className={`rounded-md px-2 py-0.5 text-xs font-medium leading-4 ${statusBadgeCls}`}>{statusText}</span>
          {extraBadges}
        </div>
        {actions}
      </div>
      <h2 className="text-xl font-semibold leading-[1.38] tracking-[-0.015em] text-stone-900">{renderInlineRich(titleRaw, onMsg)}</h2>
      {linkedTodo && <p className="text-xs leading-relaxed text-stone-500"><span className="text-stone-400">{linkedLabel}</span>{renderInlineRich(linkedTodo, onMsg)}</p>}
    </div>
  );
}

function SourceEvidence({ entityKey, domain, sourceIds, cleanSources = [], onOpenMessage }: {
  entityKey: string; domain: DomainId | null; sourceIds: string[]; cleanSources?: string[]; onOpenMessage: OpenMessageFn;
}) {
  const td = useT().todos.detail;
  const [activeIdx, setActiveIdx] = useState(0);
  useEffect(() => { setActiveIdx(0); }, [entityKey]);
  const safeIdx = activeIdx < sourceIds.length ? activeIdx : 0;
  if (domain && sourceIds.length > 0) {
    return (
      <div className="space-y-2">
        <div className="text-xs font-semibold tracking-wider text-stone-400">{td.originalMessage}</div>
        <MessageContext key={`${domain}|${sourceIds[safeIdx]}`} domain={domain} id={sourceIds[safeIdx]} before={0} after={0} sourceIndex={safeIdx} sourceTotal={sourceIds.length} onSelectSource={setActiveIdx} onOpenFull={() => onOpenMessage(domain, sourceIds[safeIdx])} />
      </div>
    );
  }
  if (sourceIds[0]) return <p className="text-xs text-stone-400">{td.noDomain}</p>;
  return cleanSources.length > 0 ? <p className="border-t border-stone-100 pt-3 text-xs leading-relaxed text-stone-400"><span className="font-medium text-stone-500">{td.source}</span>{cleanSources.join(" · ")}</p> : null;
}

export function DetailPane(p: DetailPaneProps) {
  const td = useT().todos.detail;
  return (
    <>
      {p.onClose && (
        <div className="flex shrink-0 justify-end px-4 pt-2.5">
          <Tooltip content={td.close} shortcut="Esc"><Button variant="ghost" size="icon-sm" onClick={p.onClose} aria-label={td.closeAria}><X className="h-4 w-4" /></Button></Tooltip>
        </div>
      )}
      <div ref={p.detailRef} tabIndex={-1} className="min-h-0 flex-1 overflow-y-auto px-6 py-6 outline-none sm:px-8 sm:py-7">
        <motion.div
          key={p.entity?.key ?? "overview"}
          initial={{ opacity: 0, y: 5 }}
          animate={{ opacity: 1, y: 0 }}
          transition={FAST_EASE}
          className="mx-auto max-w-[680px]"
        >
          {!p.entity ? (
            <BriefOverview brief={p.data.brief} domainScope={p.domainScope} onOpenMessage={p.onOpenMessage} compact />
          ) : p.entity.kind === "proposal" ? (
            <ProposalDetail entity={p.entity} onOpenMessage={p.onOpenMessage} onAskZeno={p.onAskZeno} onChanged={p.onChanged} onProposalUpdated={p.onProposalUpdated} onToast={p.onToast} />
          ) : (
            <ItemDetail entity={p.entity} now={p.now} aiReady={p.data.brief.structured?.ai_ready ?? []} mergeHint={mergeHintFor(p.data, p.entity.todo)} onOpenMessage={p.onOpenMessage} onAskZeno={p.onAskZeno} onChanged={p.onChanged} onProposalUpdated={p.onProposalUpdated} onToast={p.onToast} />
          )}
        </motion.div>
      </div>
      {p.actionBar && <div className="shrink-0 border-t border-stone-200/90 bg-[#f8f7f4] px-6 py-3.5 sm:px-8"><div className="mx-auto max-w-[680px]">{p.actionBar}</div></div>}
    </>
  );
}

interface CommonDetailCallbacks {
  onOpenMessage: OpenMessageFn; onAskZeno?: (launch: AskZenoLaunch) => void;
  onChanged?: () => void; onProposalUpdated?: (next: ActionProposal) => void; onToast?: ToastFn;
}

function ProposalDetail({ entity, onOpenMessage, onAskZeno, onChanged, onProposalUpdated, onToast }: { entity: ProposalEntity } & CommonDetailCallbacks) {
  const { proposal, todo } = entity;
  const domain = proposal.domain;
  const onMsg = (id: string) => onOpenMessage(domain, id);
  const { repos: domainRepos } = useDomainRepos(domain);
  const sourceIds = useMemo(() => Array.from(new Set([...(proposal.source_ids ?? []), ...(todo?.source_ids ?? [])])), [proposal.source_ids, todo?.source_ids]);
  const titleRaw = cleanTodoTitle(proposal.payload.title);
  const plainTitle = stripMarkdownToPlain(titleRaw);
  const todoTitle = todo ? cleanTodoTitle(todo.text) : "";
  const tt = useT().todos;
  const ts = tt.status;
  const [statusText, statusBadgeCls] =
    proposal.status === "executed"
      ? proposal.session_active ? [ts.sessionRunning, "border border-indigo-200/80 bg-indigo-50 text-indigo-700"] : [ts.sessionCreated, "border border-emerald-200/80 bg-emerald-50 text-emerald-700"]
      : proposal.status === "executing" ? [ts.creatingSession, "border border-indigo-200/80 bg-indigo-50 text-indigo-700"]
      : proposal.status === "failed" ? [ts.createFailed, "border border-rose-200/80 bg-rose-50 text-rose-700"]
      : proposal.status === "rejected" || proposal.status === "expired" ? [proposal.status === "expired" ? ts.expired : ts.cancelled, "bg-stone-100 text-stone-500"]
      : [ts.pendingApproval, "border border-amber-200/80 bg-amber-50 text-amber-800"];

  return (
    <div className="space-y-5">
      <DetailHeader
        dInfo={domainBadgeInfo(useDomains(), domain)} priority={todo?.priority || ""} statusText={statusText} statusBadgeCls={statusBadgeCls}
        extraBadges={<>{proposal.created_by === "auto_triage" && <span className="rounded-md border border-violet-200/80 bg-violet-50 px-2 py-0.5 text-xs font-medium leading-4 text-violet-700">{ts.autoDrafted}</span>}{todo && <DueBadge item={todo} />}</>}
        actions={onAskZeno && (
          <Button variant="secondary" size="sm" className="border-stone-200/90 shadow-2xs" onClick={() => onAskZeno({ domain, todoId: todo?.id, title: plainTitle })}>
            <ZenoGlyph className="h-3.5 w-3.5 text-amber-700" />{tt.ai.ask}
          </Button>
        )}
        titleRaw={titleRaw} linkedTodo={todo && !areSimilarTexts(titleRaw, todoTitle, 0.45) ? todoTitle : undefined} onMsg={onMsg}
      />
      {proposal.payload.reason && (
        <div className="space-y-1.5">
          <div className="text-xs font-semibold tracking-wider text-stone-400">{tt.detail.background}</div>
          <p className="text-sm leading-[1.75] text-stone-700 break-words">{renderInlineRich(proposal.payload.reason, onMsg)}</p>
        </div>
      )}
      <SessionApprovalCard proposal={proposal} repos={domainRepos} sourceText={todo ? [todo.text, ...todo.details].join("\n") : undefined} showContext={false} todoDone={Boolean(todo?.done)} onReopenTodo={makeReopenTodo(domain, todo, onChanged, onToast)} onUpdated={(next) => onProposalUpdated?.(next)} onTodoChanged={onChanged} onToast={onToast} />
      <SourceEvidence entityKey={entity.key} domain={domain} sourceIds={sourceIds} onOpenMessage={onOpenMessage} />
    </div>
  );
}

const mergeTime = (iso?: string) => {
  const d = iso ? new Date(iso) : null;
  if (!d || Number.isNaN(d.getTime())) return "";
  const p2 = (n: number) => String(n).padStart(2, "0");
  return `${p2(d.getMonth() + 1)}-${p2(d.getDate())} ${p2(d.getHours())}:${p2(d.getMinutes())}`;
};

/** Local merge watch result: suggests closing, never closes the todo or sends anything by itself. */
function MergeHintCard({ hint }: { hint: MergeHint }) {
  const td = useT().todos.detail;
  return (
    <div className="rounded-xl border border-emerald-200/70 bg-gradient-to-br from-emerald-50/60 via-emerald-50/30 to-white px-4 py-3">
      <div className="inline-flex items-center gap-1.5 text-xs font-semibold tracking-wide text-emerald-700">
        <GitMerge className="h-3.5 w-3.5 shrink-0" />
        <span>{hint.all_merged ? td.allMerged : td.partlyMerged(hint.merged_count, hint.total_count)}</span>
      </div>
      <ul className="mt-1.5 space-y-1.5">
        {hint.commits.map((c) => {
          const when = mergeTime(c.merged_at);
          const via = [td.mergedInto(c.target || hint.target), when, c.squash ? "squash" : "", c.merge_subject ?? ""].filter(Boolean).join(" · ");
          return (
            <li key={`${c.repo}@${c.sha}`} className="flex items-start gap-2 text-xs leading-[1.55]">
              <span className={`mt-[1px] shrink-0 ${c.merged ? "text-emerald-600" : "text-stone-300"}`}>{c.merged ? <Check className="h-3.5 w-3.5 stroke-[2.5]" /> : <span className="inline-block h-3.5 w-3.5 text-center leading-[14px]">·</span>}</span>
              <div className="min-w-0 flex-1">
                <div className="break-words text-stone-800"><span className="text-stone-500">{c.repo}</span><span className="text-stone-300"> · </span><span className="font-mono text-stone-500">{c.sha}</span><span className="text-stone-300"> · </span>{c.subject}</div>
                <div className={`break-words ${c.merged ? "text-emerald-700/80" : "text-stone-400"}`}>{c.merged ? via : td.notMerged(c.target || hint.target)}</div>
              </div>
            </li>
          );
        })}
      </ul>
      {(hint.unresolved ?? 0) > 0 && <p className="mt-1.5 text-xs text-amber-700">{td.unresolved(hint.unresolved ?? 0)}</p>}
      <p className="mt-2 border-t border-emerald-200/50 pt-2 text-2xs leading-relaxed text-stone-500">{td.mergeNote}</p>
    </div>
  );
}

function ItemDetail({ entity, now, aiReady, mergeHint, onOpenMessage, onAskZeno, onChanged, onProposalUpdated, onToast }: {
  entity: BriefEntity | TodoEntity; now: Date; aiReady: BriefAiAction[]; mergeHint?: MergeHint | null;
} & CommonDetailCallbacks) {
  const todo = entity.todo;
  const item = entity.kind === "brief" ? entity.item : null;
  const domain: DomainId | null = entity.kind === "brief" ? entity.domain : entity.todo.domain;
  const onMsg = domain ? (id: string) => onOpenMessage(domain, id) : undefined;
  const { repos: domainRepos, setRepos: setDomainRepos } = useDomainRepos(domain ?? undefined);
  const [proposals, setProposals] = useState<ActionProposal[]>([]);
  const [draftingSession, setDraftingSession] = useState(false);
  const sessionSectionRef = useRef<HTMLDivElement>(null);

  useEffect(() => { setProposals([]); setDraftingSession(false); }, [entity.key]);
  useEffect(() => {
    if (!domain || !todo?.id) return;
    let cancelled = false;
    void fetchProposals({ domain, todoId: todo.id }).then((res) => { if (!cancelled) setProposals((res.proposals ?? []).filter((p) => p.status !== "rejected")); }).catch(() => {});
    return () => { cancelled = true; };
  }, [domain, todo?.id, entity.key]);

  const sections = useMemo(() => buildDetailSections(item?.bullets ?? [], todo?.details ?? []), [item?.bullets, todo?.details]);
  const sourceIds = useMemo(() => Array.from(new Set([...(item?.source_ids ?? []), ...(todo?.source_ids ?? [])])), [item?.source_ids, todo?.source_ids]);
  const domains = useDomains();
  const tt = useT().todos;
  const ts = tt.status;
  const td = tt.detail;

  const [statusText, statusBadgeCls] = todo?.rejected ? [ts.rejected, "border border-rose-200/80 bg-rose-50 text-rose-700"]
    : todo?.done ? [ts.done, "border border-emerald-200/80 bg-emerald-50 text-emerald-700"]
    : entity.kind === "brief"
      ? entity.decision === "approved" ? [ts.active, "border border-emerald-200/80 bg-emerald-50 text-emerald-700"]
        : entity.decision === "rejected" ? [ts.rejected, "border border-rose-200/80 bg-rose-50 text-rose-700"]
        : entity.decision === "later" ? [ts.later, "bg-stone-100 text-stone-600"]
        : [ts.pendingDecision, "border border-amber-200/80 bg-amber-50 text-amber-800"]
    : todo?.section_key === "active" ? [ts.active, "border border-emerald-200/80 bg-emerald-50 text-emerald-700"]
    : [ts.todo, "bg-stone-100 text-stone-600"];

  const briefTitle = item ? cleanBriefHeading(item.title) : "";
  const todoTitle = todo ? cleanTodoTitle(todo.text) : "";
  const titleRaw = item ? briefTitle : todoTitle;
  const plainTitle = stripMarkdownToPlain(titleRaw);
  const cleanSources = useMemo(() => sections.sources.map(stripMarkdownToPlain).filter(Boolean), [sections.sources]);
  const parsedBg = useMemo(() => parseBackgroundTimeline(sections.background), [sections.background]);

  const matchedBriefAi = useMemo(() => {
    if (!plainTitle) return [];
    const out: string[] = [];
    for (const a of aiReady) {
      const aDom = a.domain ? domains.resolve(a.domain) ?? a.domain : null;
      if ((domain && aDom && aDom !== domain) || !matchesAiReady(plainTitle, a)) continue;
      const text = a.detail || a.title;
      if (text && ![...sections.advice, ...sections.ai, ...out].some((ex) => areSimilarTexts(ex, text, 0.4))) out.push(text);
    }
    return out;
  }, [aiReady, domain, domains, plainTitle, sections.advice, sections.ai]);

  const effectiveAi = useMemo(() => [...sections.ai, ...matchedBriefAi], [sections.ai, matchedBriefAi]);
  const aiQuickAction = useMemo(() => suggestCardAiAction(plainTitle, [...(item?.bullets ?? []), ...(todo?.details ?? [])], matchedBriefAi), [plainTitle, item?.bullets, todo?.details, matchedBriefAi]);
  const matchedRepo = useMemo(() => matchTaskRepo(plainTitle, [...(item?.bullets ?? []), ...(todo?.details ?? [])], sections.links.map((l) => l.url), domainRepos), [plainTitle, item?.bullets, todo?.details, sections.links, domainRepos]);
  const sourceText = useMemo(() => [todo?.text ?? "", ...(item?.bullets ?? []), ...(todo?.details ?? [])].join("\n"), [todo?.text, item?.bullets, todo?.details]);
  const activeProposals = useMemo(() => proposals.filter((p) => p.status !== "rejected"), [proposals]);
  const hasActiveSession = useMemo(() => activeProposals.some((p) => p.status === "pending_approval" || p.status === "executing" || (p.status === "executed" && p.session_active)), [activeProposals]);
  const canDraftSession = Boolean(domain && !hasActiveSession && !todo?.done && !todo?.rejected && !(entity.kind === "brief" && entity.decision === "rejected"));

  async function handleDraftSession() {
    if (!domain || draftingSession || hasActiveSession) return;
    setDraftingSession(true);
    try {
      const res = await draftSessionProposal({ domain, todo_id: todo?.id, title: plainTitle, details: [...(item?.bullets ?? []), ...(todo?.details ?? [])], source_ids: sourceIds, ...(matchedRepo ? { repo: matchedRepo.path, use_worktree: true } : {}) });
      if (res.repos?.length) { cacheDomainRepos(domain, res.repos); setDomainRepos(res.repos); }
      setProposals((prev) => [res.proposal, ...prev.filter((p) => p.id !== res.proposal.id)]);
      onProposalUpdated?.(res.proposal);
      requestAnimationFrame(() => sessionSectionRef.current?.scrollIntoView({ behavior: "smooth", block: "nearest" }));
    } catch (err) { onToast?.(errMsg(err, td.sessionDraftFailed)); }
    finally { setDraftingSession(false); }
  }

  const singleProseMatch = parsedBg.mode === "prose" && parsedBg.paragraphs.length === 1 ? parsedBg.paragraphs[0].match(SINGLE_TIME_PREFIX_RE) : null;

  return (
    <div className="space-y-5">
      <DetailHeader
        dInfo={domainBadgeInfo(domains, domain, item?.domain_tag)} priority={item?.priority || todo?.priority || ""}
        statusText={statusText} statusBadgeCls={statusBadgeCls}
        extraBadges={<>{todo && <DueBadge item={todo} />}{todo?.snooze && <Badge tone="neutral"><AlarmClock className="h-3 w-3" />{tt.cockpit.wakeAt(formatWhen(todo.snooze, true, now))}</Badge>}</>}
        actions={domain && (onAskZeno || canDraftSession) && (
          <div className="flex shrink-0 items-center gap-1.5">
            {canDraftSession && (
              <Tooltip content={matchedRepo ? td.sessionStartTip(matchedRepo.name) : td.sessionDraftTip}>
                <Button variant="secondary" size="sm" disabled={draftingSession} onClick={() => void handleDraftSession()} className="border-stone-200/90 shadow-2xs">
                  {draftingSession ? <Loader2 className="h-3.5 w-3.5 animate-spin text-indigo-600" /> : <Terminal className="h-3.5 w-3.5 text-indigo-600" />}{td.sessionStart}
                </Button>
              </Tooltip>
            )}
            {onAskZeno && <AskZenoSplitButton domain={domain} todoId={todo?.id} plainTitle={plainTitle} onAskZeno={onAskZeno} />}
          </div>
        )}
        titleRaw={titleRaw} linkedTodo={item && todo && !areSimilarTexts(briefTitle, todoTitle, 0.45) ? todoTitle : undefined} onMsg={onMsg}
      />

      {mergeHint && mergeHint.commits.length > 0 && <MergeHintCard hint={mergeHint} />}

      {sections.links.length > 0 && (
        <div className="flex flex-wrap gap-1.5">
          {sections.links.map((u) => (
            <Tooltip key={u.url} content={u.url}>
              <a href={u.url} target="_blank" rel="noreferrer" className="inline-flex max-w-full items-center gap-1 rounded-lg border border-stone-200/90 bg-stone-50/70 px-2.5 py-1 text-xs font-medium text-stone-700 transition hover:bg-stone-100 hover:text-stone-900">
                <span className="truncate">{u.label}</span><ArrowUpRight className="h-3 w-3 shrink-0 text-stone-400" />
              </a>
            </Tooltip>
          ))}
        </div>
      )}

      {parsedBg.mode === "timeline" ? (
        <div className="space-y-2">
          <div className="text-xs font-semibold tracking-wider text-stone-400">{td.timeline}</div>
          <ol className="space-y-0">
            {parsedBg.entries.map((entry, idx) => (
              <li key={idx} className="relative flex gap-3 pb-3 last:pb-0">
                {idx < parsedBg.entries.length - 1 && <span aria-hidden="true" className="absolute top-[13px] bottom-0 left-[5px] w-px bg-stone-200/90" />}
                <span aria-hidden="true" className={`relative mt-[7px] h-[11px] w-[11px] shrink-0 rounded-full border-2 border-white ${entry.emphasis ? "bg-amber-500 shadow-[0_0_0_2px_rgba(245,158,11,0.2)]" : "bg-stone-300"}`} />
                <div className="min-w-0 flex-1 space-y-0.5">
                  {entry.time && <div className={`font-mono text-xs tabular-nums leading-none ${entry.emphasis ? "font-semibold text-amber-700" : "text-stone-400"}`}>{entry.time}</div>}
                  <p className={`text-sm leading-[1.68] break-words ${entry.emphasis ? "font-medium text-stone-900" : "text-stone-600"}`}>{renderInlineRich(entry.body, onMsg)}</p>
                </div>
              </li>
            ))}
          </ol>
        </div>
      ) : parsedBg.paragraphs.length === 1 ? (
        <div className="space-y-1.5">
          <div className="flex items-center gap-1.5 text-xs font-semibold tracking-wider text-stone-400">
            <span>{td.background}</span>{singleProseMatch && <><span className="text-stone-300">·</span><span className="font-mono font-normal tabular-nums">{singleProseMatch[1]}</span></>}
          </div>
          <p className="text-sm leading-[1.75] text-stone-700 break-words">{renderInlineRich(singleProseMatch ? singleProseMatch[2] : parsedBg.paragraphs[0], onMsg)}</p>
        </div>
      ) : parsedBg.paragraphs.length > 1 ? (
        <div className="space-y-1.5">
          <div className="text-xs font-semibold tracking-wider text-stone-400">{td.background}</div>
          <ul className="space-y-2 text-sm leading-[1.7] text-stone-700">
            {parsedBg.paragraphs.map((b, i) => <li key={i} className="flex items-start gap-2.5"><span className="mt-[10px] h-1.5 w-1.5 shrink-0 rounded-full bg-stone-300" /><span className="min-w-0 break-words">{renderInlineRich(b, onMsg)}</span></li>)}
          </ul>
        </div>
      ) : null}

      {(sections.advice.length > 0 || effectiveAi.length > 0) && (
        <div className="rounded-xl border border-indigo-200/65 bg-gradient-to-br from-indigo-50/55 via-indigo-50/30 to-white px-4 py-3">
          <div className="flex items-center justify-between gap-2">
            <div className="inline-flex items-center gap-1.5 text-xs font-semibold tracking-wide text-indigo-600"><Sparkles className="h-3.5 w-3.5 shrink-0" /><span>{sections.advice.length > 0 ? td.nextStep : td.aiCanHelp}</span></div>
            {domain && onAskZeno && aiQuickAction.kind !== "ask" && (
              <button type="button" onClick={() => onAskZeno({ domain, todoId: todo?.id, title: plainTitle, initialPrompt: aiQuickAction.prompt })} className="inline-flex items-center gap-1 rounded-md px-2 py-0.5 text-xs font-medium text-indigo-600 transition hover:bg-indigo-100/70 hover:text-indigo-800">
                <span>{aiQuickAction.label}</span><ArrowUpRight className="h-3 w-3" />
              </button>
            )}
          </div>
          <div className="mt-1.5 space-y-1">
            {(sections.advice.length > 0 ? sections.advice : effectiveAi).map((line, i) => <p key={i} className="text-sm font-medium leading-[1.6] text-stone-900 break-words">{renderInlineRich(line, onMsg)}</p>)}
          </div>
          {sections.advice.length > 0 && effectiveAi.length > 0 && (
            <div className="mt-2.5 flex items-baseline gap-2 border-t border-indigo-200/45 pt-2 text-xs leading-relaxed text-stone-600">
              <span className="shrink-0 rounded-md bg-indigo-100/75 px-2 py-0.5 text-xs font-medium leading-4 text-indigo-700">{td.delegable}</span>
              <span className="min-w-0 break-words">{effectiveAi.map((line, i) => <span key={i}>{i > 0 && " · "}{renderInlineRich(line, onMsg)}</span>)}</span>
            </div>
          )}
        </div>
      )}

      {activeProposals.length > 0 && (
        <div ref={sessionSectionRef} className="space-y-2.5">
          {activeProposals.slice(0, 2).map((prop) => (
            <SessionApprovalCard key={prop.id} proposal={prop} repos={domainRepos} sourceText={sourceText} todoDone={Boolean(todo?.done)} onReopenTodo={makeReopenTodo(domain, todo, onChanged, onToast)} onUpdated={(next) => { setProposals((prev) => prev.map((p) => (p.id === next.id ? next : p))); onProposalUpdated?.(next); }} onTodoChanged={onChanged} onToast={onToast} />
          ))}
        </div>
      )}

      <SourceEvidence entityKey={entity.key} domain={domain} sourceIds={sourceIds} cleanSources={cleanSources} onOpenMessage={onOpenMessage} />
    </div>
  );
}

// ---------------- ActionBar ----------------

export interface ActionBarProps {
  entity: QueueEntity; segment: Segment; editing: boolean; busyBrief: boolean; busyTodo: boolean; canDecide: boolean;
  onDecide: (d: BriefDecision) => void; onEdit: () => void; onCancelEdit: () => void;
  onToggle: (t: TodoItem) => void; onSnooze: (t: TodoItem, snooze: string | null) => void; onDue: (t: TodoItem, due: string | null) => void;
  /** 打回 of a full-auto delivery reports and refreshes through these. */
  onToast?: ToastFn; onChanged?: () => void;
}

function TodoButtons({ t, busy, onToggle, onSnooze, onDue }: { t: TodoItem; busy: boolean; onToggle: (t: TodoItem) => void; onSnooze: (t: TodoItem, s: string | null) => void; onDue: (t: TodoItem, d: string | null) => void }) {
  const td = useT().todos.detail;
  return (
    <>
      <Tooltip content={t.done ? td.restoreTodo : td.markDone} shortcut="X">
        <Button variant={t.done ? "secondary" : "primary"} size="sm" disabled={busy} onClick={() => onToggle(t)}><Check className="h-3.5 w-3.5" />{t.done ? td.restoreTodo : td.markDoneShort}</Button>
      </Tooltip>
      {!t.done && (
        <>
          <TodoActionsMenu item={t} variant="button" only="snooze" busy={busy} onSetDue={onDue} onSetSnooze={onSnooze} label={<><AlarmClock className="h-3.5 w-3.5" />{td.snooze}</>} />
          <TodoActionsMenu item={t} variant="button" only="due" busy={busy} onSetDue={onDue} onSetSnooze={onSnooze} label={<><CalendarClock className="h-3.5 w-3.5" />{td.setDue}</>} />
        </>
      )}
    </>
  );
}

const DECISION_ORDER: Array<{ id: BriefDecision; shortcut: string }> = [
  { id: "approved", shortcut: "A" },
  { id: "later", shortcut: "L" },
  { id: "rejected", shortcut: "R" },
];

export function ActionBar(p: ActionBarProps) {
  const t = useT();
  const td = t.todos.detail;
  const cancelLabel = t.common.cancel;
  const { entity } = p;
  if (entity.kind === "proposal") return null;
  if (entity.kind === "todo" && entity.todo.awaiting_confirmation && !entity.todo.done) {
    return (
      <div className="flex flex-wrap items-center gap-2">
        <AwaitingDeliveryActions todo={entity.todo} busy={p.busyTodo} onConfirm={p.onToggle} onToast={p.onToast} onChanged={p.onChanged} />
      </div>
    );
  }
  if (entity.kind === "todo") {
    return (
      <div className="flex flex-wrap items-center gap-2">
        <TodoButtons t={entity.todo} busy={p.busyTodo} onToggle={p.onToggle} onSnooze={p.onSnooze} onDue={p.onDue} />
        {p.segment === "snoozed" && entity.todo.snooze && <Button variant="ghost" size="sm" disabled={p.busyTodo} onClick={() => p.onSnooze(entity.todo, null)}>{td.unsnooze}</Button>}
      </div>
    );
  }

  const decided = entity.decision;
  if (decided === "approved" && entity.todo && !entity.todo.done && !entity.todo.rejected && !p.editing) {
    return (
      <div className="flex flex-wrap items-center gap-2">
        <TodoButtons t={entity.todo} busy={p.busyTodo} onToggle={p.onToggle} onSnooze={p.onSnooze} onDue={p.onDue} />
        {p.canDecide && <Button variant="ghost" size="sm" onClick={p.onEdit} className="text-stone-500">{td.redecide}</Button>}
      </div>
    );
  }
  if (decided !== null && !p.editing) {
    return (
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-xs font-medium text-stone-600">{DECISION_META[decided].label}</span>
        {p.canDecide && <Button variant="secondary" size="sm" onClick={p.onEdit}>{td.redecide}</Button>}
        {entity.todo && !entity.todo.done && (
          <Tooltip content={td.markDoneShort} shortcut="X"><Button variant="ghost" size="sm" disabled={p.busyTodo} onClick={() => p.onToggle(entity.todo!)}><Check className="h-3.5 w-3.5" />{td.markDoneShort}</Button></Tooltip>
        )}
      </div>
    );
  }

  const locked = !p.canDecide || p.busyBrief;
  return (
    <Tooltip content={p.canDecide ? undefined : td.cannotDecide}>
      <div className="flex flex-wrap items-center gap-2">
        {DECISION_ORDER.map(({ id, shortcut }) => {
          const chosen = decided === id;
          return (
            <Tooltip key={id} content={td.decisionTip[id]} shortcut={shortcut}>
              <Button variant={chosen || (id === "approved" && !decided) ? "primary" : "secondary"} size="sm" disabled={locked} onClick={() => p.onDecide(id)} className={chosen ? DECISION_META[id].activeBtn : undefined}>
                {DECISION_META[id].action}
              </Button>
            </Tooltip>
          );
        })}
        {p.editing && <Button variant="ghost" size="sm" onClick={p.onCancelEdit}>{cancelLabel}</Button>}
        {p.busyBrief && <span className="text-xs text-stone-400">{td.processing}</span>}
      </div>
    </Tooltip>
  );
}
