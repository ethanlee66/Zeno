import { useEffect, useId, useMemo, useRef, useState } from "react";
import { ChevronDown, ChevronRight, CircleCheck, Info, RefreshCw, TriangleAlert, X } from "lucide-react";
import { apiErrorText, mergeWorkspace } from "../../api";
import { domStyle } from "../../domains";
import { useT } from "../../i18n";
import type { DomainId, MergeAction, MergePlan, MergeResult } from "../../types";
import { errMsg } from "../../utils/common";
import { Button, Checkbox, Dialog, DialogContent, DialogDescription, DialogTitle, Input, SegmentedControl, Select, Skeleton, Tooltip } from "../ui";
import { useConfigDraft } from "./ConfigDraftProvider";
import { ErrorAlert, LabelRow } from "./formBits";

// Settings → 数据源 → workspace tab → "合并到默认空间…": dry run (plan / visibility / refusals) → apply → reload the shared draft.
// Plan, visibility, reasons and notices are server text in the data root's locale and shown as-is.

type TagMode = "default" | "custom" | "none";
type Phase = "dirty" | "plan" | "applying" | "done" | "failed";
type PlanState =
  | { status: "idle" | "loading" }
  | { status: "ok"; plan: MergePlan; notices: string[] }
  | { status: "error"; code: string; error: string; reasons: string[] };

const BLOCK_CODES = ["refused", "busy", "invalid", "not_found"] as const;

/** Groups actions by step (server order), keeping each step's summaries and the union of its paths. */
function groupActions(actions: MergeAction[]) {
  const out: Array<{ step: string; summaries: string[]; paths: string[] }> = [];
  for (const a of actions) {
    let g = out.find((x) => x.step === a.step);
    if (!g) { g = { step: a.step, summaries: [], paths: [] }; out.push(g); }
    g.summaries.push(a.summary);
    for (const p of a.paths ?? []) if (!g.paths.includes(p)) g.paths.push(p);
  }
  return out;
}

export function WorkspaceMergeDialog({ fromId, onClose }: { fromId: DomainId; onClose: () => void }) {
  const ctx = useConfigDraft();
  const { cfg, dirty, saving } = ctx;
  const tm = useT().settings.workspaces.merge, td = useT().settings.domains;
  const tagInputId = useId();
  const [phase, setPhase] = useState<Phase>(() => (dirty.any ? "dirty" : "plan"));
  // Only an explicit pick is stored; otherwise the target follows the saved default (which "save and continue" may
  // just have changed).
  const [picked, setPicked] = useState<DomainId | null>(null);
  const [tagMode, setTagMode] = useState<TagMode>("default"), [customTag, setCustomTag] = useState("");
  const [defaultTag, setDefaultTag] = useState<string | null | undefined>(undefined);
  // The strict confirmation holds only for the plan inputs it was given for (the visibility list depends on them): a
  // user change clears it, and a config-driven change (new default, version bump) no longer matches its key.
  const [strictAckFor, setStrictAckFor] = useState<string | null>(null);
  const [planState, setPlanState] = useState<PlanState>({ status: "idle" });
  const [recheck, setRecheck] = useState(0);
  const [result, setResult] = useState<{ result: MergeResult; notices: string[] } | null>(null);
  const [failure, setFailure] = useState("");
  const [openPaths, setOpenPaths] = useState<Set<string>>(new Set());
  const seq = useRef(0);

  const from = cfg?.domains.find((d) => d.id === fromId);
  // The default space is always offered (the server explains when it can't take the merge); other targets only when normal.
  const targets = useMemo(() => (cfg?.domains ?? []).filter((d) => d.id !== fromId && (d.is_default || d.isolation === "normal")), [cfg?.domains, fromId]);
  const into: DomainId = (picked && targets.some((d) => d.id === picked) ? picked : (targets.find((d) => d.is_default) ?? targets[0])?.id) ?? "";
  const tagPayload = (): { tag?: string | null } => (tagMode === "none" ? { tag: null } : tagMode === "custom" ? { tag: customTag.trim() } : {});
  const customMissing = tagMode === "custom" && !customTag.trim();
  const versionKey = cfg ? `${cfg.versions.domains}|${cfg.versions.sources}|${cfg.versions.buckets}` : "";
  const planKey = `${into}|${tagMode}|${tagMode === "custom" ? customTag.trim() : ""}|${versionKey}`;
  const confirmStrict = strictAckFor === planKey;

  // "applying" counts as planning so a refused apply keeps its reasons instead of re-running the dry run over them.
  const planning = phase === "plan" || phase === "applying";
  // Dry run whenever the options change. A strict source is previewed with `allow_strict` (a dry run writes nothing)
  // so the plan and its visibility list show up; the confirm checkbox gates the real apply.
  useEffect(() => {
    if (!planning || !from || !into) return;
    if (customMissing) { seq.current++; setPlanState({ status: "idle" }); return; }
    const mine = ++seq.current;
    setPlanState({ status: "loading" });
    const timer = window.setTimeout(async () => {
      try {
        const res = await mergeWorkspace({ from: fromId, into, ...tagPayload(), allow_strict: true, dry_run: true });
        if (mine !== seq.current) return;
        if (res.ok && res.dry_run) {
          setPlanState({ status: "ok", plan: res.plan, notices: res.notices ?? [] });
          if (tagMode === "default") setDefaultTag(res.plan.tag);
        } else if (!res.ok) setPlanState({ status: "error", code: res.code, error: res.error || tm.blocked.other, reasons: res.reasons ?? [] });
      } catch (err) {
        if (mine === seq.current) setPlanState({ status: "error", code: "error", error: errMsg(err, tm.requestFailed), reasons: [] });
      }
    }, tagMode === "custom" ? 350 : 0);
    return () => window.clearTimeout(timer);
    // tagPayload / tm derive from the listed state.
  }, [planning, fromId, !!from, into, tagMode, customTag, customMissing, versionKey, recheck]);

  const plan = planState.status === "ok" ? planState.plan : null;
  const planNotices = planState.status === "ok" ? planState.notices : [];
  const strict = plan?.strict ?? from?.isolation === "strict";
  const canApply = phase === "plan" && !!plan && !customMissing && (!strict || confirmStrict);

  async function apply() {
    if (!cfg || !canApply) return;
    setPhase("applying");
    try {
      const res = await mergeWorkspace({
        from: fromId, into, ...tagPayload(), allow_strict: strict && confirmStrict, dry_run: false,
        expected_versions: { domains: cfg.versions.domains, sources: cfg.versions.sources, buckets: cfg.versions.buckets },
      });
      if (res.ok && !res.dry_run) {
        setResult({ result: res.result, notices: res.notices ?? [] });
        setPhase("done");
        await ctx.refreshAfterExternalChange(res.notices ?? []);
        return;
      }
      if (res.ok) { setPhase("plan"); return; }
      if (res.code === "conflict") {
        // Same path as a conflicting save: the save bar offers "reload".
        ctx.setSaveError({ code: "conflict", message: apiErrorText(res, td.conflict) });
        onClose();
        return;
      }
      if (res.code === "write_failed") {
        setFailure(res.error || tm.requestFailed);
        setPhase("failed");
        await ctx.refreshAfterExternalChange([]);
        return;
      }
      setPlanState({ status: "error", code: res.code, error: res.error || tm.blocked.other, reasons: res.reasons ?? [] });
      setPhase("plan");
    } catch (err) {
      setPlanState({ status: "error", code: "error", error: errMsg(err, tm.requestFailed), reasons: [] });
      setPhase("plan");
    }
  }

  // A failed save hands over to the normal save flow (error bar / field reveal) instead of stacking on top of it.
  async function saveFirst() { if (await ctx.save()) setPhase("plan"); else onClose(); }
  function discardFirst() { ctx.discard(); setPhase("plan"); }

  const busy = phase === "applying";
  const fromLabel = from?.label || plan?.from_label || fromId;
  const intoLabel = (id: DomainId) => cfg?.domains.find((d) => d.id === id)?.label || id;
  const blockedTitle = planState.status === "error"
    ? (BLOCK_CODES as readonly string[]).includes(planState.code) ? tm.blocked[planState.code as (typeof BLOCK_CODES)[number]] : tm.blocked.other
    : "";
  const togglePaths = (step: string) => setOpenPaths((s) => { const n = new Set(s); if (n.has(step)) n.delete(step); else n.add(step); return n; });

  const body = (() => {
    if (phase === "dirty") {
      return (
        <div className="space-y-2 px-5 py-4">
          <div className="flex items-start gap-2 text-sm text-stone-700"><TriangleAlert className="mt-0.5 h-4 w-4 shrink-0 text-amber-600" /><span className="font-medium">{tm.dirtyTitle}</span></div>
          <p className="text-xs leading-relaxed text-stone-500">{tm.dirtyDesc}</p>
        </div>
      );
    }
    if (phase === "done" && result) {
      const r = result.result;
      return (
        <div className="space-y-3 px-5 py-4">
          <div className="flex items-center gap-2 text-sm font-medium text-emerald-800"><CircleCheck className="h-4 w-4 text-emerald-600" />{tm.successTitle(r.from_label || r.from, r.into_label || r.into)}</div>
          {result.notices.length > 0 && (
            <div className="rounded-lg bg-emerald-50 px-3 py-2.5 text-xs text-emerald-800 ring-1 ring-emerald-200" role="status">
              <ul className="list-disc space-y-0.5 pl-4">{result.notices.map((n, i) => <li key={i}>{n}</li>)}</ul>
            </div>
          )}
          <p className="text-xs text-stone-500">{tm.backup}<span className="break-all font-mono text-stone-700">{r.backup}</span></p>
        </div>
      );
    }
    if (phase === "failed") {
      return <div className="px-5 py-4"><ErrorAlert><span className="font-semibold">{tm.failedTitle}</span><span className="block whitespace-pre-line">{failure}</span></ErrorAlert></div>;
    }
    if (!from) return <div className="px-5 py-4"><ErrorAlert>{tm.gone}</ErrorAlert></div>;
    return (
      <div className="space-y-4 px-5 py-4">
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div className="min-w-0">
            <LabelRow label={tm.into} />
            {targets.length > 1 ? (
              <Select value={into} onValueChange={(v) => { setPicked(v); setStrictAckFor(null); }} disabled={busy} aria-label={tm.into} triggerClassName="w-full"
                options={targets.map((d) => ({ value: d.id, label: d.is_default ? `${d.label || d.id} · ${tm.defaultSpace}` : d.label || d.id, dotColor: d.color }))} />
            ) : (
              <div className="flex h-7 items-center gap-1.5 text-sm text-stone-800">
                {targets[0] && <span className="h-2 w-2 rounded-full" style={{ background: targets[0].color }} aria-hidden />}
                <span className="font-medium">{intoLabel(into)}</span><span className="text-xs text-stone-400">· {tm.defaultSpace}</span>
              </div>
            )}
          </div>
          <div className="min-w-0">
            <LabelRow htmlFor={tagMode === "custom" ? tagInputId : undefined} label={tm.tag} tooltip={tm.tagTip} />
            <div className="flex flex-wrap items-center gap-2">
              <SegmentedControl<TagMode> value={tagMode} onChange={(v) => { if (!busy) { setTagMode(v); setStrictAckFor(null); } }}
                options={[{ value: "default", label: tm.tagDefault }, { value: "custom", label: tm.tagCustom }, { value: "none", label: tm.tagNone }]} />
              {tagMode === "default" && defaultTag !== undefined && (
                defaultTag ? <span className="rounded-md bg-stone-100 px-1.5 py-0.5 text-xs font-medium text-stone-700">#{defaultTag}</span>
                  : <span className="text-xs text-stone-400">{tm.tagUntaggable}</span>
              )}
            </div>
            {tagMode === "custom" && (
              <Input id={tagInputId} size="sm" className="mt-2" autoFocus value={customTag} disabled={busy} placeholder={tm.tagPlaceholder}
                error={customMissing} onChange={(e) => { setCustomTag(e.target.value); setStrictAckFor(null); }} />
            )}
          </div>
        </div>

        {planState.status === "loading" || planState.status === "idle" ? (
          planState.status === "loading"
            ? <div className="space-y-2"><Skeleton className="h-4 w-40" /><Skeleton className="h-16 w-full rounded-lg" /></div>
            : customMissing ? <p className="text-xs text-stone-400">{tm.tagEmpty}</p> : null
        ) : planState.status === "error" ? (
          <ErrorAlert right={<Button variant="secondary" size="xs" disabled={busy} onClick={() => setRecheck((n) => n + 1)}><RefreshCw className="h-3 w-3" />{tm.recheck}</Button>}>
            <span className="font-semibold">{blockedTitle}</span>
            <span className="block">{planState.error}</span>
            {planState.reasons.length > 0 && <ul className="mt-1 list-disc space-y-0.5 pl-4">{planState.reasons.map((r, i) => <li key={i}>{r}</li>)}</ul>}
          </ErrorAlert>
        ) : plan && (
          <>
            {plan.resume && <div className="flex items-center gap-1.5 rounded-lg bg-sky-50 px-3 py-2 text-xs text-sky-800 ring-1 ring-sky-200"><Info className="h-3.5 w-3.5 shrink-0" />{tm.resume}</div>}
            {plan.strict && (
              <div className="rounded-lg bg-amber-50 px-3 py-2.5 text-xs text-amber-900 ring-1 ring-amber-200" role="alert">
                <div className="flex items-start gap-1.5 font-semibold"><TriangleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-600" />{tm.visibilityTitle}</div>
                {plan.visibility.length > 0 && <ul className="mt-1.5 list-disc space-y-0.5 pl-6">{plan.visibility.map((v, i) => <li key={i}>{v}</li>)}</ul>}
                <label className="mt-2.5 flex cursor-pointer items-center gap-2 border-t border-amber-200/80 pt-2.5 text-sm font-medium text-amber-950">
                  <Checkbox checked={confirmStrict} disabled={busy} onCheckedChange={(v) => setStrictAckFor(v ? planKey : null)} aria-label={tm.confirmStrict} />
                  {tm.confirmStrict}
                </label>
              </div>
            )}
            <div>
              <div className="mb-1.5 text-xs font-medium text-stone-600">{tm.planTitle}</div>
              <ul className="divide-y divide-stone-100 rounded-lg border border-stone-200/80">
                {groupActions(plan.actions).map((g) => (
                  <li key={g.step} className="px-3 py-2">
                    <div className="flex items-start justify-between gap-3">
                      <div className="min-w-0 flex-1">
                        <div className="text-xs font-medium text-stone-500">{tm.steps[g.step] ?? g.step}</div>
                        {g.summaries.map((s, i) => <p key={i} className="text-sm leading-relaxed text-stone-800">{s}</p>)}
                      </div>
                      {g.paths.length > 0 && (
                        <button type="button" onClick={() => togglePaths(g.step)} aria-expanded={openPaths.has(g.step)}
                          className="inline-flex shrink-0 items-center gap-0.5 rounded-md px-1.5 py-0.5 text-xs text-stone-500 transition hover:bg-stone-100 hover:text-stone-900">
                          {openPaths.has(g.step) ? <ChevronDown className="h-3 w-3" /> : <ChevronRight className="h-3 w-3" />}{tm.paths(g.paths.length)}
                        </button>
                      )}
                    </div>
                    {openPaths.has(g.step) && (
                      <ul className="mt-1.5 space-y-0.5 rounded-md bg-stone-50 px-2 py-1.5">
                        {g.paths.map((p) => <li key={p} className="break-all font-mono text-xs text-stone-600">{p}</li>)}
                      </ul>
                    )}
                  </li>
                ))}
              </ul>
              {plan.aliases.length > 0 && <p className="mt-1.5 text-xs text-stone-500">{tm.aliases(plan.into_label || plan.into, plan.aliases.join(", "))}</p>}
            </div>
            {planNotices.length > 0 && (
              <div className="rounded-lg bg-stone-50 px-3 py-2 text-xs text-stone-600 ring-1 ring-stone-200/80">
                <div className="font-medium text-stone-700">{tm.notices}</div>
                <ul className="mt-1 list-disc space-y-0.5 pl-4">{planNotices.map((n, i) => <li key={i}>{n}</li>)}</ul>
              </div>
            )}
          </>
        )}
      </div>
    );
  })();

  const footer = phase === "dirty" ? (
    <>
      <Button variant="secondary" size="sm" disabled={saving} autoFocus onClick={onClose}>{tm.cancel}</Button>
      <Button variant="secondary" size="sm" disabled={saving} onClick={discardFirst}>{tm.discardAndContinue}</Button>
      <Button variant="primary" size="sm" loading={saving} onClick={() => void saveFirst()}>{tm.saveAndContinue}</Button>
    </>
  ) : phase === "done" || phase === "failed" ? (
    <Button variant="primary" size="sm" onClick={onClose}>{tm.done}</Button>
  ) : (
    <>
      <Button variant="secondary" size="sm" disabled={busy} autoFocus onClick={onClose}>{tm.cancel}</Button>
      <Button variant="primary" size="sm" disabled={!canApply && !busy} loading={busy} onClick={() => void apply()}>
        {busy ? tm.applying : tm.apply}
      </Button>
    </>
  );

  return (
    <Dialog open onOpenChange={(next) => { if (!next && !busy && !saving) onClose(); }}>
      <DialogContent overlayClassName="z-[60]" className="z-[60] flex max-h-[min(86vh,760px)] w-[calc(100vw-2rem)] max-w-2xl flex-col" aria-label={tm.title(fromLabel)}>
        <div data-merge-dialog={fromId} style={from ? domStyle(from.color) : undefined} className="flex min-h-0 flex-1 flex-col">
          <div className="flex shrink-0 items-center justify-between gap-3 border-b border-stone-100 px-5 py-3">
            <div className="flex min-w-0 items-center gap-2">
              {from && <span className="h-2.5 w-2.5 shrink-0 rounded-full" style={{ background: from.color }} aria-hidden />}
              <DialogTitle className="truncate text-base font-semibold text-stone-900">{tm.title(fromLabel)}</DialogTitle>
              <DialogDescription className="sr-only">{tm.description}</DialogDescription>
            </div>
            <Tooltip content={tm.close} shortcut="Esc"><Button variant="ghost" size="icon-sm" disabled={busy || saving} onClick={onClose} aria-label={tm.close}><X className="h-4 w-4" /></Button></Tooltip>
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto bg-white">{body}</div>
          <div className="flex shrink-0 items-center justify-end gap-1.5 border-t border-stone-100 bg-stone-50/50 px-5 py-3">{footer}</div>
        </div>
      </DialogContent>
    </Dialog>
  );
}
