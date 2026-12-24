import { useCallback, useMemo, useRef, useState, type ReactNode } from "react";
import { CheckCircle2, Loader2, Sparkles, TriangleAlert, User, Users, X } from "lucide-react";
import { ApiError, apiErrorText, cancelWechatSuggest, suggestWechatRouting } from "../../api";
import { DOM_CLS, domStyle, type DomainRegistry } from "../../domains";
import { useT } from "../../i18n";
import type { DomainConfig, DomainId, RulesPolicy, WechatChat, WechatRoutingSuggestion, WechatSuggestScope } from "../../types";
import { cn } from "../../utils/cn";
import { errMsg } from "../../utils/common";
import { ErrorAlert } from "../settings/formBits";
import type { RoutingDraft } from "../settings/model";
import {
  Badge, Button, Checkbox, Dialog, DialogContent, DialogDescription, DialogTitle, SegmentedControl, Select, Skeleton, Switch, Tooltip, type SelectOption,
} from "../ui";
import {
  chatItemKey, checkAll, cleanupItemKey, coveringPattern, isPreselected, mergeBatch, mergeNames, newReview, patternItemKey, previewChats, previewSelection, selectionOf,
  suggestRequest, targetOf, withoutSuggested, type AutoClassifySelection, type ChatTarget, type CollateralChange, type Review,
} from "./autoClassify";
import { chatKey } from "./routing";
import { routingOverview } from "./routingOverview";
import { formatLast, PatternChip } from "./shared";

export interface AutoClassifyProps {
  /** Workspaces of the draft, sent along because unsaved ones count too. */
  domains: DomainConfig[];
  /** Chats already reviewed; they are skipped until the owner starts over. */
  reviewed: string[]; onReviewedChange: (names: string[]) => void;
  onApply: (selection: AutoClassifySelection) => void;
}

/** One value for `Select` per target: `deny`, `mention:<workspace or nothing>`, `ws:<workspace>`. */
const encodeTarget = ({ action, workspace }: ChatTarget): string => (action === "deny" ? "deny" : `${action === "mention_only" ? "mention" : "ws"}:${workspace ?? ""}`);
function decodeTarget(raw: string): ChatTarget {
  const [kind, id] = raw.split(/:(.*)/s);
  if (kind === "deny") return { action: "deny", workspace: null };
  return { action: kind === "mention" ? "mention_only" : "workspace", workspace: id || null };
}
/** `crypto.randomUUID` is missing on plain http pages other than localhost. */
const newRunId = () => `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 12)}`;

const COLLATERAL_SHOWN = 3;

/** Button + dialog that asks the AI where unsorted chats belong. `routing` must be in match order (`sortRouting`).
 *  Nothing is sent before "Start", and nothing reaches the draft before "Apply". */
export function WechatAutoClassifyButton({ registry, routing, policy, chats, domains, reviewed, onReviewedChange, onApply }: AutoClassifyProps & {
  registry: DomainRegistry; routing: RoutingDraft[]; policy: RulesPolicy; chats: WechatChat[];
}) {
  const t = useT(), m = t.wechat.autoClassify;
  const [open, setOpen] = useState(false);
  const [scope, setScope] = useState<WechatSuggestScope>("recent"), [includeMessages, setIncludeMessages] = useState(false);
  const [running, setRunning] = useState(false), [error, setError] = useState<string | null>(null);
  const [review, setReview] = useState<Review | null>(null);
  const current = useRef<{ id: string; ctrl: AbortController } | null>(null);

  const stop = useCallback(() => {
    const run = current.current;
    if (!run) return;
    current.current = null;
    setRunning(false);
    void cancelWechatSuggest(run.id).catch(() => { /* the run may be over already */ });
    run.ctrl.abort();
  }, []);
  /** Stops the run when the button goes away with its tab. */
  const stopOnUnmount = useCallback(() => stop, [stop]);

  async function run() {
    const mine = { id: newRunId(), ctrl: new AbortController() };
    current.current = mine;
    setRunning(true); setError(null);
    try {
      const data = await suggestWechatRouting(suggestRequest({ runId: mine.id, scope, includeMessages, reviewed, domains, routing, policy }), mine.ctrl.signal);
      if (current.current !== mine) return;
      if (!data.ok) throw new ApiError(apiErrorText(data, m.failed), 0, data);
      onReviewedChange(mergeNames(reviewed, data.reviewed_chats));
      setReview((r) => (r ? mergeBatch(r, data) : newReview(data)));
    } catch (err) {
      if (current.current === mine) setError(errMsg(err, m.failed));
    } finally {
      if (current.current === mine) { current.current = null; setRunning(false); }
    }
  }

  function changeOpen(next: boolean, applied = false) {
    stop();
    if (review && !applied) onReviewedChange(withoutSuggested(reviewed, review.data));
    setReview(null); setError(null);
    setOpen(next);
  }

  const targets = useMemo<SelectOption[]>(() => {
    const others = registry.list.filter((d) => d.id !== registry.defaultId);
    return [
      ...others.map((d) => ({ value: `ws:${d.id}`, label: m.actionWorkspace(d.label), dotColor: d.color })),
      { value: "deny", label: m.actionDeny, dotClass: "bg-stone-700" },
      { value: "mention:", label: m.actionMentionOnly, dotClass: "bg-violet-500" },
      ...others.map((d) => ({ value: `mention:${d.id}`, label: m.actionMentionIn(d.label), dotColor: d.color })),
    ];
  }, [registry, m]);

  const data = review?.data ?? null;
  const selection = useMemo(() => (review ? selectionOf(review) : null), [review]);
  const checkedChats = useMemo(() => (data ? previewChats(chats, data) : null), [chats, data]);
  const before = useMemo(() => (checkedChats ? routingOverview(routing, policy, checkedChats, registry) : null), [routing, policy, checkedChats, registry]);
  const preview = useMemo(
    () => (selection && data && checkedChats && before
      ? previewSelection({ routing, policy, selection, chats: checkedChats, registry, suggested: data.suggestions.map((s) => s.chat_name), before })
      : null),
    [routing, policy, selection, data, checkedChats, registry, before],
  );
  const conflicts = useMemo(() => new Map((preview?.conflicts ?? []).map((c) => [chatKey(c.chat), c])), [preview]);

  const total = selection ? selection.chats.length + selection.patterns.length + selection.cleanup.length : 0;
  const hasItems = data !== null && data.suggestions.length + data.pattern_suggestions.length + data.cleanup.length > 0;

  const toggle = (key: string, on: boolean) => setReview((r) => {
    if (!r) return r;
    const checked = new Set(r.checked);
    if (on) checked.add(key); else checked.delete(key);
    return { ...r, checked };
  });
  const setTarget = (s: WechatRoutingSuggestion, target: ChatTarget) =>
    setReview((r) => r && { ...r, checked: new Set(r.checked).add(chatItemKey(s)), targets: new Map(r.targets).set(chatKey(s.chat_name), target) });

  function chatRow(s: WechatRoutingSuggestion) {
    const key = chatItemKey(s), checked = review!.checked.has(key), target = targetOf(review!, s);
    const conflict = conflicts.get(chatKey(s.chat_name));
    const covered = checked && !conflict ? coveringPattern(selection!, { chat_name: s.chat_name, ...target }) : null;
    const Icon = s.chat_type === "p2p" ? User : Users;
    return (
      <ItemRow key={key} checked={checked} label={s.chat_name} onToggle={(on) => toggle(key, on)} right={(
        <Select value={encodeTarget(target)} onValueChange={(v) => setTarget(s, decodeTarget(v))} options={targets} aria-label={m.actionAria(s.chat_name)} triggerClassName="w-full" />
      )}>
        <div className="flex flex-wrap items-center gap-1.5">
          {s.chat_type && <Icon className="h-3.5 w-3.5 shrink-0 text-stone-400" aria-hidden="true" />}
          <span title={s.chat_name} className={cn("truncate text-sm font-medium", checked ? "text-stone-900" : "text-stone-600")}>{s.chat_name}</span>
          {s.last_at && <span className="shrink-0 text-xs tabular-nums text-stone-400">{formatLast(s.last_at)}</span>}
          {s.evidence === "name" && <Badge tone="neutral">{m.nameOnly}</Badge>}
        </div>
        {s.reason && <p className="text-xs leading-relaxed text-stone-500">{s.reason}</p>}
        {conflict && <p data-auto-classify-conflict className="text-xs text-amber-700">{m.conflict(conflict.actual, conflict.by)}</p>}
        {covered && <p className="text-xs text-emerald-700">{m.coveredByPattern(covered)}</p>}
      </ItemRow>
    );
  }

  const workspaceMark = (id: DomainId, text: string) => (
    <span style={domStyle(registry.colorOf(id))} className="inline-flex items-center gap-1.5 text-xs text-stone-600">
      <span className={`h-2 w-2 rounded-full ${DOM_CLS.dot}`} aria-hidden="true" />{text}
    </span>
  );
  const byHand = data?.suggestions.filter((s) => !isPreselected(s)) ?? [], confident = data?.suggestions.filter(isPreselected) ?? [];

  return (
    <span ref={stopOnUnmount} className="contents">
      <Tooltip content={m.triggerTip}>
        <Button variant="secondary" size="xs" onClick={() => changeOpen(true)} data-wechat-auto-classify>
          <Sparkles className="h-3.5 w-3.5 text-brand" aria-hidden="true" />{m.trigger}
        </Button>
      </Tooltip>

      <Dialog open={open} onOpenChange={(next) => changeOpen(next)}>
        <DialogContent overlayClassName="z-[60]" className="z-[60] flex max-h-[min(86dvh,46rem)] w-[calc(100vw-2rem)] max-w-2xl flex-col">
          <div className="flex items-start justify-between gap-3 border-b border-stone-200/80 px-5 py-4">
            <div className="min-w-0">
              <DialogTitle className="flex items-center gap-2 text-base font-semibold text-stone-900">
                <Sparkles className="h-4 w-4 shrink-0 text-brand" aria-hidden="true" /><span>{m.title}</span>
              </DialogTitle>
              <DialogDescription className="mt-1 text-xs text-stone-500">{m.description}</DialogDescription>
            </div>
            <Button variant="ghost" size="icon-xs" aria-label={t.common.close} onClick={() => changeOpen(false)}><X className="h-4 w-4" aria-hidden="true" /></Button>
          </div>

          {data && (
            <div className="flex flex-wrap items-center justify-between gap-2 border-b border-stone-200/70 bg-stone-50/50 px-5 py-2.5 text-xs text-stone-500">
              <span className="tabular-nums">
                {data.ai_called || !hasItems
                  ? [m.summary(data.analyzed_chats, data.suggestions.length, data.kept_default), data.unanswered > 0 && m.unanswered(data.unanswered)].filter(Boolean).join(" · ")
                  : m.summaryCleanOnly}
              </span>
              <div className="flex items-center gap-2">
                {data.model && <span className="font-mono text-stone-400">{data.model}</span>}
                {running && (
                  <>
                    <span role="status" className="inline-flex items-center gap-1.5"><Loader2 className="h-3 w-3 animate-spin" aria-hidden="true" />{m.runningNext}</span>
                    <Button variant="secondary" size="xs" onClick={stop}>{m.stop}</Button>
                  </>
                )}
                {!running && data.remaining > 0 && <Button variant="secondary" size="xs" onClick={() => void run()}>{m.nextBatch(data.remaining)}</Button>}
              </div>
            </div>
          )}

          <div className="min-h-0 flex-1 overflow-y-auto">
            {error && <div className="px-5 pt-4"><ErrorAlert>{error}</ErrorAlert></div>}

            {!data && running && (
              <div className="space-y-4 px-5 py-6">
                <div role="status">
                  <div className="text-sm font-medium text-stone-800">{m.running}</div>
                  <div className="mt-0.5 text-xs text-stone-500">{m.runningSub}</div>
                </div>
                <div className="space-y-2.5">{[0, 1, 2].map((i) => <Skeleton key={i} className="h-12 w-full rounded-lg" />)}</div>
              </div>
            )}

            {!data && !running && (
              <div className="space-y-3 px-5 py-4">
                <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
                  <SegmentedControl value={scope} onChange={setScope} options={[{ value: "recent", label: m.scopeRecent }, { value: "all", label: m.scopeAll }]} />
                  <Switch checked={includeMessages} onCheckedChange={setIncludeMessages} label={m.useMessages} />
                </div>
                <p className="text-xs leading-relaxed text-stone-500">{m.sends}{includeMessages && <> <span className="text-stone-800">{m.sendsMessages}</span></>} {m.sendsNever}</p>
                {reviewed.length > 0 && (
                  <p className="flex items-center gap-2 text-xs text-stone-500">{m.skipped(reviewed.length)}<LinkButton onClick={() => onReviewedChange([])}>{m.startOver}</LinkButton></p>
                )}
              </div>
            )}

            {data && !hasItems && (
              <div className="flex flex-col items-center gap-2 px-5 py-10 text-center">
                <CheckCircle2 className="h-6 w-6 text-emerald-600" aria-hidden="true" />
                <div className="text-sm font-medium text-stone-900">{m.emptyTitle}</div>
                {!running && scope === "recent" && data.remaining === 0 && data.total_unrouted > 0 && (
                  <Button variant="secondary" size="xs" className="mt-1" onClick={() => { setScope("all"); setReview(null); setError(null); }}>{m.tryAll}</Button>
                )}
              </div>
            )}

            {data && hasItems && (
              <div className="divide-y divide-stone-200/80">
                <Section title={m.secHigh} hint={m.secHighHint}>{confident.map(chatRow)}</Section>
                <Section title={m.secLow} hint={m.secLowHint}>{byHand.map(chatRow)}</Section>
                <Section title={m.secPatterns} hint={m.secPatternsHint}>
                  {data.pattern_suggestions.map((p) => {
                    const key = patternItemKey(p);
                    return (
                      <ItemRow key={key} checked={review!.checked.has(key)} label={p.pattern} onToggle={(on) => toggle(key, on)}>
                        <div className="flex flex-wrap items-center gap-2">
                          <PatternChip value={p.pattern} />{workspaceMark(p.workspace, m.actionWorkspace(registry.labelOf(p.workspace)))}
                          <Tooltip content={m.patternMatchesTip(p.matched_chats.join(t.wechat.privacy.listSep))}>
                            <span tabIndex={0} className="cursor-help rounded text-xs tabular-nums text-stone-400 underline decoration-stone-300 decoration-dotted underline-offset-2 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/25">{m.patternMatches(p.matched_chats.length)}</span>
                          </Tooltip>
                        </div>
                        {p.reason && <p className="text-xs text-stone-500">{p.reason}</p>}
                      </ItemRow>
                    );
                  })}
                </Section>
                <Section title={m.secCleanup} hint={m.secCleanupHint}>
                  {data.cleanup.map((c) => {
                    const key = cleanupItemKey(c), label = registry.labelOf(c.workspace);
                    return (
                      <ItemRow key={key} checked={review!.checked.has(key)} label={`${label} ${c.pattern}`} onToggle={(on) => toggle(key, on)}>
                        <div className="flex flex-wrap items-center gap-2">
                          <PatternChip value={c.pattern} />
                          <Badge tone={c.kind === "blacklisted" ? "neutral" : "warn"}>{c.kind === "blacklisted" ? m.cleanupBlacklisted : m.cleanupDead}</Badge>
                          {workspaceMark(c.workspace, m.cleanupRemove(label))}
                        </div>
                        {c.reason && <p className="text-xs text-stone-500">{c.reason}</p>}
                      </ItemRow>
                    );
                  })}
                </Section>
              </div>
            )}
          </div>

          {preview && preview.collateral.length > 0 && <CollateralStrip changes={preview.collateral} />}

          <div className="flex flex-wrap items-center justify-between gap-2 border-t border-stone-200/80 bg-stone-50/50 px-5 py-3">
            <div className="flex flex-wrap items-center gap-2 text-xs text-stone-500">
              {hasItems && (
                <>
                  <span className="font-medium tabular-nums text-stone-700">{m.selectedCount(total)}</span>
                  <span className="text-stone-300" aria-hidden="true">·</span>
                  <LinkButton onClick={() => setReview((r) => r && newReview(r.data))}>{m.resetChecks}</LinkButton>
                  <LinkButton onClick={() => setReview((r) => r && checkAll(r))}>{m.selectAll}</LinkButton>
                  <LinkButton onClick={() => setReview((r) => r && { ...r, checked: new Set() })}>{m.clearAll}</LinkButton>
                </>
              )}
            </div>
            <div className="flex items-center gap-2">
              {!data && running
                ? <Button variant="secondary" size="sm" onClick={stop}>{m.stop}</Button>
                : <Button variant="secondary" size="sm" onClick={() => changeOpen(false)}>{m.cancel}</Button>}
              {!data && !running && <Button variant="primary" size="sm" onClick={() => void run()}>{m.start}</Button>}
              {hasItems && <Button variant="primary" size="sm" disabled={total === 0} onClick={() => { onApply(selection!); changeOpen(false, true); }}>{m.apply(total)}</Button>}
            </div>
          </div>
        </DialogContent>
      </Dialog>
    </span>
  );
}

function LinkButton({ onClick, children }: { onClick: () => void; children: ReactNode }) {
  return (
    <button type="button" onClick={onClick} className="cursor-pointer rounded text-xs text-stone-500 underline decoration-stone-300 underline-offset-2 transition hover:text-stone-900 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/25">
      {children}
    </button>
  );
}

/** Hidden while it has no rows. */
function Section({ title, hint, children }: { title: string; hint: string; children: ReactNode[] }) {
  if (children.length === 0) return null;
  return (
    <section aria-label={title}>
      <div className="flex flex-wrap items-baseline justify-between gap-2 bg-stone-50/70 px-4 py-2">
        <div className="flex items-center gap-1.5">
          <span className="text-xs font-semibold text-stone-700">{title}</span>
          <span className="rounded-full bg-stone-200/70 px-1.5 py-0.5 text-xs tabular-nums leading-4 text-stone-600">{children.length}</span>
        </div>
        <span className="text-xs text-stone-400">{hint}</span>
      </div>
      <div className="divide-y divide-stone-100">{children}</div>
    </section>
  );
}

function ItemRow({ checked, label, onToggle, right, children }: { checked: boolean; label: string; onToggle: (on: boolean) => void; right?: ReactNode; children: ReactNode }) {
  return (
    <div className={cn("flex flex-wrap items-start gap-3 px-4 py-2.5 transition-colors sm:flex-nowrap", checked ? "bg-white" : "bg-stone-50/40")}>
      <div className="pt-0.5"><Checkbox checked={checked} onCheckedChange={onToggle} aria-label={label} /></div>
      <div className="min-w-0 flex-1 space-y-0.5">{children}</div>
      {right && <div className="w-full shrink-0 sm:w-48">{right}</div>}
    </div>
  );
}

/** Chats nobody picked that the selection changes as well. */
function CollateralStrip({ changes }: { changes: CollateralChange[] }) {
  const t = useT(), m = t.wechat.autoClassify;
  const names = changes.slice(0, COLLATERAL_SHOWN).map((c) => c.chat).join(t.wechat.privacy.listSep) + (changes.length > COLLATERAL_SHOWN ? "…" : "");
  return (
    <Tooltip content={changes.map((c) => m.collateralItem(c.chat, c.from, c.to)).join("\n")} className="max-h-[50dvh] items-start overflow-y-auto [overflow-wrap:anywhere]">
      <div data-auto-classify-collateral role="status" tabIndex={0} className="flex items-center gap-2 border-t border-amber-200 bg-amber-50 px-5 py-2 text-xs text-amber-800 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/25">
        <TriangleAlert className="h-3.5 w-3.5 shrink-0" aria-hidden="true" /><span className="min-w-0 truncate">{m.collateral(changes.length)}{names}</span>
      </div>
    </Tooltip>
  );
}
