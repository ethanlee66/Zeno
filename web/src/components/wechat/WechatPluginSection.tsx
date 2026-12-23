import { useState } from "react";
import { inspectWechatPlugin, installWechatPlugin, uninstallWechatPlugin } from "../../api";
import type { WechatConfig, WechatField } from "../../configTypes";
import { useT } from "../../i18n";
import type { PluginInspection, WechatPluginOption } from "../../types";
import { errMsg } from "../../utils/common";
import { CollapsibleSection, FieldError } from "../FormBits";
import { PluginDropZone } from "../plugins/PluginDropZone";
import { PluginInstallDialog } from "../plugins/PluginInstallDialog";
import { ErrorAlert, LabelRow } from "../settings/formBits";
import { CollectorFieldInput } from "../sources/CollectorBlock";
import { Button, Select, Skeleton, Switch } from "../ui";
import { PluginStatusCard } from "./PluginStatusCard";
import { getPath, PLUGIN_MAX, pluginFieldLabel, pluginOptions } from "./routing";
import type { ConfirmFn } from "./shared";
import { useWechatPlugin } from "./useWechatPlugin";

const OPTIONS = "plugin.options";

/** Collector plugin tab (docs/design/collector-plugins.md §5). Installing and uninstalling take effect at once; the
 *  switch, options and numbers belong to the page's draft and its save bar. */
export function WechatPluginSection({ fields, draft, saved, channelOn, conflict, errKey, errMessage, confirm, onSet, onTurnOffSnapshot }: {
  fields: WechatField[]; draft: WechatConfig; saved: WechatConfig; channelOn: boolean;
  /** Shown at the switch when the local snapshot is on as well. */
  conflict: string | null;
  /** Failed field (`plugin…`) of the last save and its message. */
  errKey: string | null; errMessage: string;
  confirm: ConfirmFn; onSet: (key: string, value: unknown) => void; onTurnOffSnapshot: () => void;
}) {
  const all = useT(), t = all.wechat.plugin;
  const options = pluginOptions(draft), savedOptions = pluginOptions(saved);
  const { installed, loadError, load, checking, runCheck, apply, result, choices } = useWechatPlugin(options);
  const [pending, setPending] = useState<{ file: File; inspection: PluginInspection } | null>(null);
  const [busy, setBusy] = useState<"inspect" | "install" | "uninstall" | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [moreOpen, setMoreOpen] = useState(false);

  const on = getPath(draft, "plugin.enabled") === true, savedOn = getPath(saved, "plugin.enabled") === true;
  const errFor = (key: string) => (errKey === key ? errMessage : null);
  const optionErr = (o: WechatPluginOption) => errFor(`${OPTIONS}.${o.key}`);
  const declared = installed?.options ?? [];
  const numberFields = fields.filter((f) => f.type === "int"), textOptions = declared.filter((o) => o.type === "text");
  const choiceOptions = declared.filter((o) => o.type === "choice" && ((choices?.[o.key]?.length ?? 0) >= 2 || options[o.key] || savedOptions[o.key]));
  const moreErr = numberFields.some((f) => errFor(f.key)) || textOptions.some(optionErr);
  const help: Record<string, string> = {
    "plugin.lookback_hours_initial": t.lookbackHelp(PLUGIN_MAX["plugin.lookback_hours_initial"]), "plugin.max_messages_per_sync": t.batchHelp(PLUGIN_MAX["plugin.max_messages_per_sync"]),
  };

  async function inspect(file: File) {
    setBusy("inspect"); setProblem(null);
    try { setPending({ file, inspection: await inspectWechatPlugin(file) }); }
    catch (err) { setProblem(errMsg(err, all.plugins.drop.failed)); }
    finally { setBusy(null); }
  }
  async function install() {
    if (!pending) return;
    setBusy("install");
    try {
      const res = await installWechatPlugin(pending.file, pending.inspection.package.sha256);
      apply(res.installed, res.check, savedOptions);
    } catch (err) { setProblem(errMsg(err, all.plugins.install.failed)); }
    finally { setBusy(null); setPending(null); }
  }
  async function uninstall() {
    if (!installed || !(await confirm({ title: t.status.uninstallTitle(installed.label), description: t.status.uninstallDesc, confirmText: t.status.uninstall, tone: "danger" }))) return;
    setBusy("uninstall"); setProblem(null);
    try { await uninstallWechatPlugin(); apply(null, null, {}); }
    catch (err) { setProblem(errMsg(err, t.status.uninstallFailed)); }
    finally { setBusy(null); }
  }

  /** Puts one option into the draft (empty = not set) and returns the options as they will be checked. */
  function setOption(key: string, value: string): Record<string, string> {
    const raw = getPath(draft, OPTIONS), next: Record<string, unknown> = { ...(raw && typeof raw === "object" ? raw : {}) };
    if (value) next[key] = value; else delete next[key];
    const map = Object.keys(next).length > 0 ? next : undefined;
    onSet(OPTIONS, map);
    return pluginOptions({ plugin: { options: map } });
  }
  function choiceField(o: WechatPluginOption) {
    const value = options[o.key] ?? "", found = choices?.[o.key] ?? [];
    const values = [...new Set([...found, ...[value, savedOptions[o.key]].filter(Boolean)])];
    return (
      <div key={o.key} className="min-w-0">
        <LabelRow label={o.label} />
        <Select
          value={value} onValueChange={(v) => void runCheck(setOption(o.key, v))} aria-label={o.label} triggerClassName="h-8 w-full text-sm"
          options={[
            ...(value ? [{ value: "", label: t.option.unset }] : []),
            ...values.map((v) => ({ value: v, label: choices && !found.includes(v) ? t.option.notFound(v) : v })),
          ]}
        />
        {o.help && <p className="mt-1 text-xs leading-relaxed text-stone-400">{o.help}</p>}
        <FieldError message={optionErr(o)} className="mt-1" />
      </div>
    );
  }

  const dropProps = { busy: busy !== null, onFile: (file: File) => void inspect(file), onProblem: setProblem };
  const enabledErr = conflict ?? errFor("plugin.enabled");
  const switchNote = installed !== null ? null : on ? t.onButMissing : t.installFirst;
  return (
    <section className="space-y-3.5" aria-label={t.title}>
      <p className="text-xs leading-relaxed text-stone-500">{t.intro}</p>
      <FieldError message={errFor("plugin")} />

      {loadError ? <ErrorAlert right={<Button variant="secondary" size="xs" onClick={() => void load()}>{t.retry}</Button>}>{loadError}</ErrorAlert>
        : installed === undefined ? <Skeleton className="h-24 w-full rounded-xl" />
        : installed === null ? <PluginDropZone {...dropProps} />
        : (
          <PluginDropZone {...dropProps}>
            {(pickButton) => (
              <PluginStatusCard
                installed={installed} result={result} checking={checking} busy={busy !== null} uninstallBlocked={on || savedOn} pickButton={pickButton}
                onCheck={() => void runCheck(options)} onUninstall={() => void uninstall()}
              />
            )}
          </PluginDropZone>
        )}
      {problem && <ErrorAlert>{problem}</ErrorAlert>}

      <div className={`space-y-3.5 ${channelOn ? "" : "opacity-60"}`}>
        {choiceOptions.length > 0 && <div className="grid grid-cols-1 gap-x-4 gap-y-3 md:grid-cols-2">{choiceOptions.map(choiceField)}</div>}
        <FieldError message={errFor(OPTIONS)} />
        <div className="space-y-1">
          <div className={`flex min-h-7 items-center ${enabledErr ? "rounded-md ring-2 ring-rose-300" : ""}`}>
            <Switch checked={on} disabled={!on && !installed} onCheckedChange={(v) => onSet("plugin.enabled", v)} label={t.fields.enabled} />
          </div>
          <FieldError message={enabledErr} />
          {conflict && <Button variant="secondary" size="xs" onClick={onTurnOffSnapshot}>{t.turnOffSnapshot}</Button>}
          {switchNote && <p className={`text-xs ${on ? "text-amber-700" : "text-stone-500"}`}>{switchNote}</p>}
        </div>
      </div>
      {!checking && result?.check?.state === "ready" && !on && <p className="text-xs font-medium text-emerald-700">{channelOn ? t.nextStep : t.nextStepChannelOff}</p>}

      {(installed || moreErr) && (
        <CollapsibleSection title={t.more} open={moreOpen || moreErr} onToggle={() => setMoreOpen(!(moreOpen || moreErr))}>
          <div className={`grid grid-cols-1 gap-x-4 gap-y-3 px-4 py-3.5 md:grid-cols-2 ${channelOn ? "" : "opacity-60"}`}>
            {/* `setMoreOpen`: an edit clears the save error, which must not fold the section under the cursor. */}
            {textOptions.map((o) => (
              <CollectorFieldInput
                key={o.key} collectorType="wechat" collectorValue={draft} discovery={null} enabled={on} field={{ key: o.key, type: "string", label: o.label, help: o.help }}
                value={(getPath(draft, OPTIONS) as Record<string, unknown> | undefined)?.[o.key]} error={optionErr(o)} onChange={(v) => { setMoreOpen(true); setOption(o.key, typeof v === "string" ? v : ""); }}
              />
            ))}
            {numberFields.map((f) => (
              <CollectorFieldInput
                key={f.key} collectorType="wechat" collectorValue={draft} discovery={null} enabled={on}
                field={{ key: f.key, type: "int", label: pluginFieldLabel(f), help: help[f.key], placeholder: f.default === undefined ? undefined : String(f.default) }}
                value={getPath(draft, f.key)} error={errFor(f.key)} onChange={(v) => { setMoreOpen(true); onSet(f.key, v); }}
              />
            ))}
          </div>
        </CollapsibleSection>
      )}

      {pending && <PluginInstallDialog inspection={pending.inspection} titles={t.install} installing={busy === "install"} onCancel={() => setPending(null)} onInstall={() => void install()} />}
    </section>
  );
}
