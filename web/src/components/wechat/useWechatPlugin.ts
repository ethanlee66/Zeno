import { useCallback, useEffect, useRef, useState } from "react";
import { checkWechatPlugin, fetchWechatPlugin } from "../../api";
import { tr } from "../../i18n";
import type { WechatPluginCheck, WechatPluginInstalled } from "../../types";
import { errMsg } from "../../utils/common";

const keyOf = (options: Record<string, string>) => JSON.stringify(options);

/** The installed collector plugin (undefined while unknown) and its last self-check. Opening the tab loads the plugin and
 *  checks it once with the draft options. */
export function useWechatPlugin(options: Record<string, string>) {
  const [installed, setInstalled] = useState<WechatPluginInstalled | null | undefined>(undefined);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [checking, setChecking] = useState(false);
  const [last, setLast] = useState<{ key: string; check: WechatPluginCheck | null; error: string | null } | null>(null);
  const seq = useRef(0); // only the newest request may write its answer
  const optionsRef = useRef(options);
  optionsRef.current = options;

  const runCheck = useCallback(async (opts: Record<string, string>) => {
    const id = ++seq.current, key = keyOf(opts);
    setChecking(true);
    try {
      const { check, error } = await checkWechatPlugin(opts);
      if (id === seq.current) setLast({ key, check, error: error || (check ? null : tr().wechat.plugin.status.checkFailed) });
    } catch (err) {
      if (id === seq.current) setLast({ key, check: null, error: errMsg(err, tr().wechat.plugin.status.checkFailed) });
    } finally { if (id === seq.current) setChecking(false); }
  }, []);

  const load = useCallback(async () => {
    const id = ++seq.current;
    setLoadError(null);
    try {
      const res = await fetchWechatPlugin();
      if (id !== seq.current) return;
      setInstalled(res.installed);
      if (res.installed) void runCheck(optionsRef.current);
    } catch (err) { if (id === seq.current) setLoadError(errMsg(err, tr().wechat.plugin.loadFailed)); }
  }, [runCheck]);
  useEffect(() => { void load(); return () => { seq.current += 1; }; }, [load]);

  /** Result of an install or uninstall; `checkedWith` = the options the server's check ran with. */
  const apply = (next: WechatPluginInstalled | null, check: WechatPluginCheck | null, checkedWith: Record<string, string>) => {
    seq.current += 1;
    setChecking(false); setLoadError(null); setInstalled(next);
    setLast(check && { key: keyOf(checkedWith), check, error: null });
  };

  return {
    installed, loadError, load, checking, runCheck, apply,
    /** State and hints only stand for the exact options they were checked with. */
    result: last?.key === keyOf(options) ? last : null,
    choices: last?.check?.choices ?? null,
  };
}
