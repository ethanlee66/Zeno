import { useState } from "react";
import { inspectRunnerPlugin, installRunnerPlugin, uninstallRunnerPlugin } from "../../api";
import { tr } from "../../i18n";
import type { PluginInspection, RunnersConfigResponse } from "../../types";
import { errMsg } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";

/** Installing and uninstalling runner plugin packages. Both take effect at once, unlike the runner card's draft;
 *  `onApplied` gets the server's new state and the runner name that changed. */
export function useRunnerPlugin(onApplied: (res: RunnersConfigResponse, name: string) => void, onToast: ToastFn) {
  const [pending, setPending] = useState<{ file: File; inspection: PluginInspection } | null>(null);
  const [busy, setBusy] = useState<"inspect" | "install" | "uninstall" | null>(null);
  const [problem, setProblem] = useState<string | null>(null);

  async function inspect(file: File) {
    setBusy("inspect"); setProblem(null);
    try { setPending({ file, inspection: await inspectRunnerPlugin(file) }); }
    catch (err) { setProblem(errMsg(err, tr().plugins.drop.failed)); }
    finally { setBusy(null); }
  }
  async function install(): Promise<boolean> {
    if (!pending) return false;
    const { id, label, version, sha256 } = pending.inspection.package;
    setBusy("install");
    try {
      onApplied(await installRunnerPlugin(pending.file, sha256), id);
      onToast(tr().settings.coding.runnerPlugin.installed(label, version));
      return true;
    } catch (err) { setProblem(errMsg(err, tr().plugins.install.failed)); return false; }
    finally { setBusy(null); setPending(null); }
  }
  async function uninstall(id: string, label: string) {
    setBusy("uninstall"); setProblem(null);
    try {
      onApplied(await uninstallRunnerPlugin(id), id);
      onToast(tr().settings.coding.runnerPlugin.uninstalled(label));
    } catch (err) { setProblem(errMsg(err, tr().settings.coding.runnerPlugin.uninstallFailed)); }
    finally { setBusy(null); }
  }
  return { pending, busy, problem, setProblem, inspect, install, uninstall, cancel: () => setPending(null) };
}
