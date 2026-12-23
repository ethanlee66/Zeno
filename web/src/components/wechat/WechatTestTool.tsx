import { useEffect, useMemo, useRef, useState } from "react";
import { ArrowRight, ArrowUpRight, Crosshair, FlaskConical, RefreshCw, Search, TriangleAlert } from "lucide-react";
import { ApiError, classifyChat } from "../../api";
import { DOM_CLS, domStyle, type DomainRegistry } from "../../domains";
import { useT } from "../../i18n";
import type { BucketsConfig, ClassifyResult, DomainId, RecentChat, RulesPolicy, WechatPluginSync } from "../../types";
import { errMsg } from "../../utils/common";
import { classifyLocal, matchPattern } from "../../utils/rules";
import { Button, Input, SegmentedControl, Tooltip } from "../ui";
import { chatTypeLabel, DomainChip, formatLast, PatternChip, type ConfirmFn } from "./shared";

export interface RecentChatsState {
  state: "idle" | "loading" | "ok" | "error"; chats: RecentChat[];
  /** With `ok`: the list was read, but the sync asked for before it did not run. */
  error?: string;
  /** `loading` includes a WeChat sync. */
  collecting?: boolean; plugin?: WechatPluginSync;
}
interface Routed { denied: boolean; mentionOnly: boolean; bucket: string | null; domain: DomainId | null; denyMatched?: string | null; }
type RecentFilter = "all" | "unsorted" | "denied" | "changed";
type AlsoItem = { bucket: string; domain: string | null; matched: string };

const RECENT_PAGE = 100;
const ACTION_BTN = "inline-flex items-center gap-1 rounded-md px-2 py-0.5 text-xs font-medium transition disabled:cursor-not-allowed disabled:opacity-35";
// Rule names (`bucket`) are hidden; only the outcome (blacklist / @-only / workspace) counts as a change.
const sameRouted = (a: Routed, b: Routed) => a.denied === b.denied && a.mentionOnly === b.mentionOnly && a.domain === b.domain;

function RoutedBadges({ registry, s, dashed, singleSpace, onLocateDeny, onOpenBucket }: {
  registry: DomainRegistry; s: Routed; dashed?: boolean; singleSpace?: boolean;
  onLocateDeny?: (pattern: string) => void;
  onOpenBucket?: (domainId: DomainId, bucket?: string | null) => void;
}) {
  const m = useT().wechat.tester;
  const outline = dashed ? "outline-1 outline-offset-1 outline-amber-400 outline-dashed" : "";
  const canLocateDeny = Boolean(s.denyMatched && onLocateDeny);
  const canOpenDomain = Boolean(s.domain && onOpenBucket);

  if (s.denied && !s.mentionOnly) {
    const badge = (
      <span className={`inline-flex items-center gap-0.5 rounded-md bg-stone-800 px-2 py-0.5 text-xs font-medium leading-4 text-white ${outline} ${canLocateDeny ? "cursor-pointer transition hover:bg-stone-700" : ""}`}>
        {m.blacklist}{canLocateDeny && <ArrowUpRight className="h-3 w-3 opacity-75" />}
      </span>
    );
    return canLocateDeny ? (
      <Tooltip content={m.denyHitTip(s.denyMatched ?? "")}>
        <button type="button" onClick={() => onLocateDeny!(s.denyMatched!)} className="inline-flex focus-visible:outline-none">
          {badge}
        </button>
      </Tooltip>
    ) : badge;
  }

  return (
    <span className="inline-flex items-center gap-1">
      {s.mentionOnly && (
        canLocateDeny ? (
          <Tooltip content={m.denyMentionTip(s.denyMatched ?? "")}>
            <button
              type="button" onClick={() => onLocateDeny!(s.denyMatched!)}
              className={`inline-flex cursor-pointer items-center gap-0.5 rounded-md bg-violet-50 px-2 py-0.5 text-xs font-medium leading-4 text-violet-700 transition hover:bg-violet-100 ${outline}`}
            >
              {m.mentionOnly}<ArrowUpRight className="h-3 w-3 opacity-75" />
            </button>
          </Tooltip>
        ) : (
          <span className={`inline-flex items-center rounded-md bg-violet-50 px-2 py-0.5 text-xs font-medium leading-4 text-violet-700 ${outline}`}>{m.mentionOnly}</span>
        )
      )}
      {singleSpace ? (
        !s.mentionOnly && <span className={`inline-flex items-center rounded-md bg-emerald-50 px-2 py-0.5 text-xs font-medium leading-4 text-emerald-700 ${outline}`}>{m.collected}</span>
      ) : canOpenDomain && s.bucket ? (
        <Tooltip content={m.openRuleTip(registry.labelOf(s.domain!))}>
          <button
            type="button" onClick={() => onOpenBucket!(s.domain!, s.bucket)}
            className="group inline-flex cursor-pointer items-center gap-1 rounded-md transition hover:opacity-85 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-stone-900/15"
          >
            <DomainChip registry={registry} domain={s.domain} dashed={dashed} />
            <ArrowUpRight className="h-3 w-3 text-stone-400 opacity-60 group-hover:opacity-100" />
          </button>
        </Tooltip>
      ) : (
        <DomainChip registry={registry} domain={s.domain} dashed={dashed} />
      )}
    </span>
  );
}

function PreviewBlock({ registry, label, labelCls, routed, matched, also, dashed, singleSpace, onLocateDeny, onOpenBucket }: {
  registry: DomainRegistry; label: string; labelCls: string; routed: Routed; matched: string | null; also: AlsoItem[]; dashed?: boolean; singleSpace?: boolean;
  onLocateDeny?: (pattern: string) => void;
  onOpenBucket?: (domainId: DomainId, bucket?: string | null) => void;
}) {
  const m = useT().wechat.tester;
  return (
    <>
      <div className="flex flex-wrap items-center gap-2 text-stone-600">
        <span className={labelCls}>{label}</span><ArrowRight className="h-3 w-3 text-stone-400" />
        <RoutedBadges registry={registry} s={routed} dashed={dashed} singleSpace={singleSpace} onLocateDeny={onLocateDeny} onOpenBucket={onOpenBucket} />
        {routed.denied && routed.denyMatched && (
          <span className="inline-flex items-center gap-1 text-stone-500">
            {m.denyRule}
            <PatternChip
              value={routed.denyMatched} small
              onClick={onLocateDeny ? () => onLocateDeny(routed.denyMatched!) : undefined}
              tooltip={onLocateDeny ? m.locateInDenyTip(routed.denyMatched) : undefined}
            />
          </span>
        )}
        {singleSpace ? null : matched ? (
          <span className="inline-flex items-center gap-1 text-stone-500">
            {m.ruleKeyword}
            <PatternChip
              value={matched} small
              onClick={routed.domain && onOpenBucket ? () => onOpenBucket(routed.domain!, routed.bucket) : undefined}
              tooltip={routed.domain && onOpenBucket ? m.openRuleTip(registry.labelOf(routed.domain)) : undefined}
            />
          </span>
        ) : !routed.denied && <span className="text-stone-400">{m.noKeyword}</span>}
      </div>
      {!singleSpace && also.length > 0 && (
        <div className="flex flex-wrap items-center gap-1.5 text-amber-700">
          <TriangleAlert className="h-3.5 w-3.5 shrink-0" /><span>{m.alsoMatched}</span>
          {also.map((a) => {
            const domId = registry.resolve(a.domain) ?? a.domain;
            const clickable = Boolean(domId && onOpenBucket);
            return (
              <span key={a.bucket} className="inline-flex items-center gap-1">
                {clickable ? (
                  <Tooltip content={m.openRuleTip(registry.labelOf(domId!))}>
                    <button type="button" onClick={() => onOpenBucket!(domId!, a.bucket)} className="inline-flex cursor-pointer items-center gap-1 hover:underline">
                      <DomainChip registry={registry} domain={domId} />
                    </button>
                  </Tooltip>
                ) : <DomainChip registry={registry} domain={domId} />}
                <PatternChip value={a.matched} small />
              </span>
            );
          })}
        </div>
      )}
    </>
  );
}

export function WechatTestTool({ registry, buckets, policy, draftDirty, singleSpace = false, recent, onLoadRecent, onAssign, onToggleDeny, onLocateDeny, onOpenBucket, confirm }: {
  /** `singleSpace`: one workspace, so only collect / blacklist outcomes are shown (no workspace chips or assign actions). */
  registry: DomainRegistry; buckets: BucketsConfig; policy: RulesPolicy; draftDirty: boolean; singleSpace?: boolean;
  recent: RecentChatsState; onLoadRecent: () => void; onAssign: (chat: string, domain: DomainId) => void;
  onToggleDeny: (chat: string) => void; onLocateDeny?: (pattern: string) => void;
  onOpenBucket?: (domainId: DomainId, bucket?: string | null) => void; confirm: ConfirmFn;
}) {
  const m = useT().wechat.tester;
  const [testName, setTestName] = useState(""), [testContent, setTestContent] = useState("");
  const [result, setResult] = useState<ClassifyResult | null>(null), [testErr, setTestErr] = useState(""), [testing, setTesting] = useState(false);
  const abortRef = useRef<AbortController | null>(null);
  const [query, setQuery] = useState(""), [filter, setFilter] = useState<RecentFilter>("all"), [limit, setLimit] = useState(RECENT_PAGE);

  useEffect(() => {
    const name = testName.trim();
    abortRef.current?.abort();
    if (!name || draftDirty) { setResult(null); setTestErr(""); setTesting(false); return; }
    const ctrl = new AbortController(); abortRef.current = ctrl; setTesting(true);
    const timer = window.setTimeout(() => {
      classifyChat({ chat_name: name, content: testContent.trim() || undefined }, ctrl.signal)
        .then((r) => { if (!ctrl.signal.aborted) { setResult(r); setTestErr(r.ok ? "" : r.error || m.testFailed); } })
        .catch((err) => {
          if (ctrl.signal.aborted) return;
          setResult(null);
          setTestErr(err instanceof ApiError && (err.status === 404 || err.status === 0) ? m.testUnavailable : errMsg(err, m.testFailed));
        })
        .finally(() => { if (!ctrl.signal.aborted) setTesting(false); });
    }, 300);
    return () => { window.clearTimeout(timer); ctrl.abort(); };
  }, [testName, testContent, draftDirty, m]);

  const local = useMemo(() => (testName.trim() ? classifyLocal(buckets, testName.trim(), registry, testContent.trim(), policy) : null), [testName, testContent, buckets, registry, policy]);
  const testDenyMatch = useMemo(() => (testName.trim() ? policy.deny_chats.find((p) => matchPattern(p, testName.trim())) ?? null : null), [testName, policy.deny_chats]);

  const plugin = recent.plugin?.enabled ? recent.plugin : undefined;
  const problem = recent.error || (plugin?.state && plugin.state !== "ready" ? m.pluginFailed(plugin.message || plugin.state) : "");

  const allRows = useMemo(() => recent.chats.map((c) => {
    const saved: Routed = { denied: c.denied, mentionOnly: c.mention_only, bucket: c.bucket, domain: registry.resolve(c.domain) ?? c.domain };
    const r = classifyLocal(buckets, c.chat_name, registry, "", policy);
    const draft: Routed = { denied: r.denied, mentionOnly: r.mentionOnly, bucket: r.bucket, domain: r.domain, denyMatched: r.denyMatched };
    return { chat: c, saved, draft, unsorted: !r.denied && r.matched === null, changed: draftDirty && !sameRouted(saved, draft) };
  }), [recent.chats, buckets, registry, policy, draftDirty]);

  const counts = useMemo(() => ({
    all: allRows.length,
    unsorted: allRows.filter((r) => r.unsorted).length,
    denied: allRows.filter((r) => r.draft.denied).length,
    changed: allRows.filter((r) => r.changed).length,
  }), [allRows]);

  useEffect(() => {
    if (filter === "changed" && counts.changed === 0) setFilter("all");
  }, [filter, counts.changed]);

  const rows = useMemo(() => {
    const q = query.trim().toLowerCase();
    return allRows.filter((r) =>
      (!q || r.chat.chat_name.toLowerCase().includes(q)) &&
      (filter === "denied" ? r.draft.denied : filter === "unsorted" ? r.unsorted : filter === "changed" ? r.changed : true),
    );
  }, [allRows, query, filter]);

  return (
    <div className="space-y-3.5">
      {/* Quick Rule Tester */}
      <div className="rounded-lg border border-stone-200/80 bg-stone-50/50 p-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-1.5 text-xs font-semibold text-stone-700">
            <FlaskConical className="h-3.5 w-3.5 text-stone-400" />{m.title}
            <span className="font-normal text-stone-400">{draftDirty ? m.hintDraft : m.hintSaved}</span>
          </div>
          {testing && <RefreshCw className="h-3.5 w-3.5 animate-spin text-stone-400" />}
        </div>
        <div className="mt-2 flex flex-wrap items-center gap-2">
          <Input size="sm" clearable value={testName} onChange={(e) => setTestName(e.target.value)} onClear={() => setTestName("")} placeholder={m.namePlaceholder} aria-label={m.nameAria} wrapperClassName="min-w-[200px] flex-1 sm:max-w-xs" />
          <Input size="sm" clearable value={testContent} onChange={(e) => setTestContent(e.target.value)} onClear={() => setTestContent("")} placeholder={m.contentPlaceholder} aria-label={m.contentAria} wrapperClassName="min-w-[200px] flex-1 sm:max-w-sm" />
        </div>
        {testName.trim() && (
          <div className="mt-2.5 space-y-1.5 rounded-md bg-white px-3 py-2 text-xs ring-1 ring-stone-200/80">
            {!draftDirty && testErr && <div className="text-rose-600">{testErr}</div>}
            {!draftDirty && result && !testErr && (
              <PreviewBlock
                registry={registry} label={m.savedRules} labelCls="text-stone-400"
                routed={{
                  denied: result.denied, mentionOnly: result.mention_only,
                  bucket: result.denied && !result.mention_only ? null : result.bucket,
                  domain: result.domain, denyMatched: result.denied ? testDenyMatch : null,
                }}
                matched={result.matched_keyword}
                also={(result.also_matched ?? []).map((a) => ({ bucket: a.bucket, domain: a.domain, matched: a.matched_keyword }))}
                singleSpace={singleSpace} onLocateDeny={onLocateDeny} onOpenBucket={onOpenBucket}
              />
            )}
            {local && (draftDirty || !!testErr) && (
              <PreviewBlock
                registry={registry} label={draftDirty ? m.draftPreview : m.localPreview} labelCls={draftDirty ? "text-amber-700" : "text-stone-400"}
                routed={{ denied: local.denied, mentionOnly: local.mentionOnly, bucket: local.bucket, domain: local.domain, denyMatched: local.denyMatched }}
                matched={local.matched} also={local.also} dashed={draftDirty}
                singleSpace={singleSpace} onLocateDeny={onLocateDeny} onOpenBucket={onOpenBucket}
              />
            )}
          </div>
        )}
      </div>

      {/* Recent Chats Table */}
      <div className="overflow-hidden rounded-lg ring-1 ring-stone-200">
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-stone-100 bg-stone-50/70 px-3 py-2">
          <span className="text-xs font-semibold text-stone-700">
            {m.recentTitle}
            <span className="ml-1.5 font-normal text-stone-400">{m.recentHint}</span>
          </span>
          {recent.state === "ok" ? (
            <Button variant="ghost" size="xs" onClick={onLoadRecent}><RefreshCw className="h-3 w-3" />{m.refresh}</Button>
          ) : (
            <div className="flex items-center gap-2">
              {recent.state === "error" && <span className="text-xs text-rose-600">{recent.error || m.recentLoadFailed}</span>}
              <Button variant="secondary" size="xs" loading={recent.state === "loading"} onClick={onLoadRecent}>
                {recent.state !== "loading" && <RefreshCw className="h-3 w-3" />}
                {recent.state === "error" ? m.retry : recent.state === "loading" ? (recent.collecting ? m.collecting : m.loading) : m.loadRecent}
              </Button>
            </div>
          )}
        </div>
        {recent.state === "ok" && (
          <>
            {problem && <p role="alert" className="border-b border-stone-100 px-3 py-2 text-xs leading-relaxed break-words text-rose-600">{problem}</p>}
            <div className="flex flex-wrap items-center justify-between gap-2 border-b border-stone-100 px-3 py-2">
              <SegmentedControl
                value={filter}
                onChange={(f) => { setFilter(f); setLimit(RECENT_PAGE); }}
                options={[
                  { value: "all", label: m.filterAll, count: counts.all },
                  ...(singleSpace ? [] : [{ value: "unsorted" as const, label: m.filterUnsorted, count: counts.unsorted }]),
                  { value: "denied", label: m.filterDenied, count: counts.denied },
                  ...(counts.changed > 0 ? [{ value: "changed" as const, label: m.filterChanged, count: counts.changed }] : []),
                ]}
              />
              <Input
                size="sm" leftIcon={<Search className="h-3.5 w-3.5" />} clearable value={query}
                placeholder={m.searchPlaceholder} aria-label={m.searchAria} wrapperClassName="w-56"
                onChange={(e) => { setQuery(e.target.value); setLimit(RECENT_PAGE); }}
                onClear={() => { setQuery(""); setLimit(RECENT_PAGE); }}
              />
            </div>
            <div className="max-h-[420px] overflow-auto">
              <table className="w-full min-w-[680px] text-left text-xs">
                <thead className="sticky top-0 z-10 border-b border-stone-200/80 bg-stone-50 text-xs font-medium text-stone-500">
                  <tr>
                    <th className="px-3 py-1.5 font-medium">{m.colChat}</th>
                    <th className="px-2 py-1.5 font-medium">{m.colType}</th>
                    <th className="px-2 py-1.5 font-medium">{m.colLast}</th>
                    <th className="px-2 py-1.5 font-medium">{singleSpace ? m.colStatus : m.colRoute}</th>
                    <th className="px-3 py-1.5 text-right font-medium">{m.colActions}</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-stone-100">
                  {rows.length === 0 ? (
                    <tr><td colSpan={5} className="px-3 py-6 text-center text-xs text-stone-400">{recent.chats.length > 0 ? m.noMatch : problem ? m.noRecent : plugin?.state === "ready" ? m.pluginNoChats : plugin ? m.pluginNotSynced : m.noRecent}</td></tr>
                  ) : rows.slice(0, limit).map(({ chat, saved, draft, changed, unsorted }) => {
                    const exactDeny = policy.deny_chats.includes(chat.chat_name);
                    const locked = draft.denied && !exactDeny;
                    return (
                      <tr key={chat.chat_name} className={changed ? "bg-amber-50/40 hover:bg-amber-50/70" : "hover:bg-stone-50/60"}>
                        <td className="max-w-[220px] px-3 py-1.5 text-sm text-stone-800">
                          <Tooltip content={chat.chat_name}><span className="block truncate">{chat.chat_name}</span></Tooltip>
                        </td>
                        <td className="px-2 py-1.5 text-xs text-stone-500">{chatTypeLabel(chat.chat_type)}</td>
                        <td className="px-2 py-1.5 font-mono text-xs whitespace-nowrap text-stone-400">{formatLast(chat.last_at)}</td>
                        <td className="px-2 py-1.5 whitespace-nowrap">
                          <span className="inline-flex items-center gap-1.5">
                            <RoutedBadges
                              registry={registry}
                              s={changed ? saved : draft} singleSpace={singleSpace}
                              onLocateDeny={changed ? undefined : onLocateDeny}
                              onOpenBucket={changed ? undefined : onOpenBucket}
                            />
                            {changed && (
                              <>
                                <ArrowRight className="h-3 w-3 text-amber-500" />
                                <RoutedBadges registry={registry} s={draft} dashed singleSpace={singleSpace} onLocateDeny={onLocateDeny} onOpenBucket={onOpenBucket} />
                              </>
                            )}
                          </span>
                        </td>
                        <td className="px-3 py-1.5">
                          <div className="flex flex-wrap items-center justify-end gap-1">
                            {!singleSpace && registry.list.map((d) => (
                              <Tooltip key={d.id} content={m.assignTip(d.label)}>
                                <button
                                  type="button"
                                  disabled={!draft.denied && draft.domain === d.id && !unsorted}
                                  onClick={() => onAssign(chat.chat_name, d.id)}
                                  style={domStyle(d.color)}
                                  className={`${ACTION_BTN} ${DOM_CLS.chip} ${DOM_CLS.ring} hover:brightness-95`}
                                >
                                  {m.assign(d.short_label || d.label)}
                                </button>
                              </Tooltip>
                            ))}
                            {!singleSpace && <span className="mx-0.5 h-3 w-px bg-stone-200" />}
                            {locked && draft.denyMatched && onLocateDeny ? (
                              <Tooltip content={m.lockedTip(draft.denyMatched)}>
                                <button
                                  type="button"
                                  onClick={() => onLocateDeny(draft.denyMatched!)}
                                  className={`${ACTION_BTN} bg-amber-50 text-amber-800 shadow-[inset_0_0_0_1px_var(--color-amber-200)] hover:bg-amber-100`}
                                >
                                  <Crosshair className="h-3 w-3" />{m.locateRule}
                                </button>
                              </Tooltip>
                            ) : (
                              <Tooltip content={locked ? m.lockedByPattern : exactDeny ? m.removeFromDeny : m.addToDenyTip}>
                                <button
                                  type="button"
                                  disabled={locked}
                                  onClick={() => {
                                    if (!exactDeny) { onToggleDeny(chat.chat_name); return; }
                                    void confirm({ title: m.removeTitle, description: m.removeDesc(chat.chat_name), confirmText: m.removeConfirm, tone: "danger" }).then((ok) => ok && onToggleDeny(chat.chat_name));
                                  }}
                                  className={`${ACTION_BTN} ${exactDeny ? "bg-stone-800 text-white shadow-[inset_0_0_0_1px_var(--color-stone-800)]" : "bg-white text-stone-600 shadow-[inset_0_0_0_1px_var(--color-stone-200)] hover:bg-stone-50"}`}
                                >
                                  {exactDeny ? m.inDeny : m.addToDeny}
                                </button>
                              </Tooltip>
                            )}
                          </div>
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
            {rows.length > limit && (
              <button type="button" onClick={() => setLimit((l) => l + RECENT_PAGE)} className="w-full border-t border-stone-100 py-2 text-xs text-stone-500 transition hover:bg-stone-50 hover:text-stone-900">
                {m.showMore(rows.length - limit)}
              </button>
            )}
          </>
        )}
      </div>
    </div>
  );
}
