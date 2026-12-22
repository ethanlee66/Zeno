import type { ReactNode } from "react";
import { RefreshCw } from "lucide-react";
import { useT } from "../../i18n";
import type { WechatPluginCheck, WechatPluginInstalled, WechatPluginState } from "../../types";
import { useCopyFeedback } from "../../utils/common";
import { Badge, Button, CopyIcon, Tooltip, type BadgeTone } from "../ui";

const STATE_TONE: Record<WechatPluginState, BadgeTone> = { ready: "success", setup_required: "warn", tool_missing: "danger", error: "danger" };

/** The installed plugin: version, state of the last check and the steps still needed. */
export function PluginStatusCard({ installed, result, checking, busy, uninstallBlocked, pickButton, onCheck, onUninstall }: {
  installed: WechatPluginInstalled; result: { check: WechatPluginCheck | null; error: string | null } | null;
  checking: boolean; busy: boolean; uninstallBlocked: boolean; pickButton: ReactNode; onCheck: () => void; onUninstall: () => void;
}) {
  const t = useT().wechat.plugin, m = t.status;
  // With a check, `error` only repeats its message, hint and commands in one line.
  const check = checking ? null : result?.check ?? null, error = checking || check ? null : result?.error ?? null;
  const state = check?.state ?? (error ? "error" : null);
  const commands = check?.commands ?? [], warnings = check?.warnings ?? [];
  const uninstall = <Button variant="danger-ghost" size="xs" disabled={busy || uninstallBlocked} onClick={onUninstall}>{m.uninstall}</Button>;
  return (
    <div className="rounded-xl border border-stone-200/90 bg-white text-xs leading-relaxed text-stone-600">
      <div className="space-y-2 px-4 py-3">
        <div className="flex flex-wrap items-center gap-2">
          <span className="min-w-0 text-sm font-semibold break-words text-stone-900">{installed.label}</span>
          <span className="text-stone-500">{installed.version}</span>
          <span aria-live="polite"><Badge tone={state ? STATE_TONE[state] ?? "neutral" : "neutral"} ring>{checking ? m.checking : state ? t.states[state] ?? state : m.unknown}</Badge></span>
          <Button variant="secondary" size="xs" className="ml-auto" loading={checking} disabled={busy} onClick={onCheck}>{!checking && <RefreshCw className="h-3 w-3" />}{m.check}</Button>
        </div>
        {error && <p role="alert" className="break-words whitespace-pre-wrap text-rose-600">{error}</p>}
        {check?.message && <p className="break-words whitespace-pre-wrap text-stone-700">{check.message}</p>}
        {check?.hint && <p className="break-words whitespace-pre-wrap">{check.hint}</p>}
        {warnings.length > 0 && (
          <ul className="list-disc space-y-0.5 pl-4 text-amber-700">{warnings.map((w, i) => <li key={i} className="break-words">{w}</li>)}</ul>
        )}
        {commands.length > 0 && (
          <div className="space-y-1.5">
            <p className="text-stone-500">{t.commandsNote}</p>
            {commands.map((c, i) => <CopyableCommand key={i} command={c} />)}
          </div>
        )}
      </div>
      <div className="flex flex-wrap items-center gap-2 border-t border-stone-100 px-4 py-2">
        <span className="min-w-0 text-stone-500">{m.upgradeHint}</span>
        {pickButton}
        <span className="ml-auto">
          {uninstallBlocked ? <Tooltip content={m.uninstallBlocked}><span tabIndex={0} role="note" aria-label={m.uninstallBlocked} className="inline-flex rounded-md">{uninstall}</span></Tooltip> : uninstall}
        </span>
      </div>
    </div>
  );
}

/** Shown in full (never truncated): the user should see everything they are about to run. */
function CopyableCommand({ command }: { command: string }) {
  const t = useT().wechat.plugin;
  const { copied, copy } = useCopyFeedback();
  return (
    <div className="flex items-start gap-2 rounded-lg border border-stone-200/90 bg-stone-50/60 py-1 pr-1 pl-2.5">
      <code className="min-w-0 flex-1 py-1 font-mono text-xs break-all whitespace-pre-wrap text-stone-800">{command}</code>
      <Tooltip content={copied ? t.copied : t.copy}>
        <Button variant="ghost" size="icon-xs" onClick={() => copy(command)} aria-label={t.copy}><CopyIcon copied={copied} /></Button>
      </Tooltip>
    </div>
  );
}
