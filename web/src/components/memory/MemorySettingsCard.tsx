import { useCallback, useEffect, useState, type ReactNode } from "react";
import { Clock, Save } from "lucide-react";
import { fetchMemoryConfig, saveMemoryConfig } from "../../memoryApi";
import { useT } from "../../i18n";
import { DREAM_MODES, type DreamMode, type MemoryConfig, type MemoryConfigPatch } from "../../memoryTypes";
import { errMsg } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import { Button, Input, Popover, PopoverContent, PopoverTrigger, SegmentedControl, Skeleton, Switch, TimePicker } from "../ui";

type Form = { mode: DreamMode; time: string; maxOps: string; minConfidence: string; autoTouch: boolean; weekly: boolean };

const toForm = (c: MemoryConfig): Form => ({
  mode: c.dreaming.mode, time: c.dreaming.time, maxOps: String(c.dreaming.max_ops_per_domain),
  minConfidence: String(c.dreaming.min_confidence), autoTouch: c.dreaming.auto_touch, weekly: c.checkup.weekly,
});

function Field({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) {
  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
      <span className="w-28 shrink-0 text-xs font-medium text-stone-700">{label}</span>
      {children}
      {hint && <span className="text-2xs text-stone-400">{hint}</span>}
    </div>
  );
}

/** Memory settings: nightly consolidation mode / time / limits and the weekly checkup switch (`config/memory.json`). */
export function MemorySettingsCard({ onToast }: { onToast: ToastFn }) {
  const t = useT();
  const ts = t.memory.settings;
  const MODE_OPTIONS = DREAM_MODES.map((m) => ({ value: m, label: t.memory.labels.dreamMode[m] }));
  const [saved, setSaved] = useState<Form | null>(null);
  const [form, setForm] = useState<Form | null>(null);
  const [saving, setSaving] = useState(false);

  const load = useCallback(async () => {
    try { const f = toForm((await fetchMemoryConfig()).config); setSaved(f); setForm(f); }
    catch (err) { onToast(errMsg(err, ts.loadFailed), { tone: "error" }); }
  }, [onToast, ts]);

  useEffect(() => { void load(); }, [load]);

  if (!form || !saved) return <Skeleton className="h-36 w-full rounded-lg" />;
  const set = <K extends keyof Form>(k: K, v: Form[K]) => setForm({ ...form, [k]: v });
  const dirty = JSON.stringify(form) !== JSON.stringify(saved);
  const maxOps = Number(form.maxOps), minConf = Number(form.minConfidence);
  const invalid = !/^([01]\d|2[0-3]):[0-5]\d$/.test(form.time) || !Number.isInteger(maxOps) || maxOps < 1 || maxOps > 10
    || !Number.isFinite(minConf) || minConf < 0 || minConf > 1 || form.minConfidence.trim() === "";

  async function save() {
    if (!form || invalid) return;
    setSaving(true);
    try {
      const patch: MemoryConfigPatch = {
        dreaming: { mode: form.mode, time: form.time, max_ops_per_domain: maxOps, min_confidence: minConf, auto_touch: form.autoTouch },
        checkup: { weekly: form.weekly },
      };
      const f = toForm((await saveMemoryConfig(patch)).config);
      setSaved(f); setForm(f); onToast(ts.saved);
    } catch (err) { onToast(errMsg(err, ts.saveFailed), { tone: "error" }); }
    finally { setSaving(false); }
  }

  return (
    <div className="space-y-3">
      <Field label={ts.dreaming} hint={form.mode === "shadow" ? ts.hintShadow : form.mode === "off" ? ts.hintOff : ts.hintPropose}>
        <SegmentedControl value={form.mode} onChange={(v) => set("mode", v as DreamMode)} options={MODE_OPTIONS} />
      </Field>
      <Field label={ts.time} hint={ts.daily}>
        <Popover>
          <PopoverTrigger asChild>
            <Button variant="secondary" size="sm" className="w-28 justify-start font-mono tabular-nums" aria-label={ts.time}>
              <Clock className="h-3.5 w-3.5 text-stone-400" />
              {form.time || "00:00"}
            </Button>
          </PopoverTrigger>
          <PopoverContent align="start" className="w-[240px]">
            <TimePicker value={form.time} onChange={(v) => set("time", v)} optional={false} />
          </PopoverContent>
        </Popover>
      </Field>
      <Field label={ts.maxOps} hint={ts.maxOpsHint}>
        <Input type="number" size="sm" className="w-20" min={1} max={10} value={form.maxOps} onChange={(e) => set("maxOps", e.target.value)} />
      </Field>
      <Field label={ts.minConfidence} hint="0–1">
        <Input type="number" size="sm" className="w-20" min={0} max={1} step={0.05} value={form.minConfidence} onChange={(e) => set("minConfidence", e.target.value)} />
      </Field>
      <Field label={ts.autoTouch}>
        <Switch checked={form.autoTouch} onCheckedChange={(v) => set("autoTouch", v)} label={form.autoTouch ? ts.autoTouchOn : ts.autoTouchOff} />
      </Field>
      <Field label={ts.weekly}>
        <Switch checked={form.weekly} onCheckedChange={(v) => set("weekly", v)} label={form.weekly ? ts.weeklyOn : ts.weeklyOff} />
      </Field>
      <div className="flex items-center gap-2">
        <Button variant="primary" size="sm" loading={saving} disabled={!dirty || invalid} onClick={() => void save()}><Save className="h-3.5 w-3.5" />{t.common.save}</Button>
        {dirty && <Button variant="ghost" size="sm" onClick={() => setForm(saved)}>{ts.undo}</Button>}
        {invalid && <span className="text-xs text-rose-600">{ts.invalid}</span>}
      </div>
    </div>
  );
}
