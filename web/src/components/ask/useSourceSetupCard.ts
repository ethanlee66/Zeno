import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  getFeishuInitStatus, getWecomInitStatus, importGitCredential, importGithubFromGh,
  pollGithubDeviceFlow, saveSourceKeychainToken, startFeishuInit, startGithubDeviceFlow,
  startWecomInit, testMailAccount, testSourceCollector, triggerSync,
  type GithubDeviceStartResponse, type SourceDiscovery,
} from "../../api";
import { domainsConfigChanged } from "../../configBus";
import { useDomains } from "../../domains";
import { useT } from "../../i18n";
import { errMsg } from "../../utils/common";
import {
  collectorKeychainService, extractEnabledMailAccounts, fetchSetupConfigCached,
  invalidateSourceSetupCache, loadCollectorDiscovery,
  type ConfiguredSourceTarget, type MailAcctView,
} from "../../utils/sourceSetup";
import type { ToastFn } from "../../utils/useTodoActions";

export function useSourceSetupCard({
  target, onToast, onSynced,
}: {
  target: ConfiguredSourceTarget;
  onToast: ToastFn;
  onSynced?: () => void;
}) {
  const domains = useDomains();
  const t = useT().ask.sourceCard;
  const resolvedDomain = domains.resolve(target.domain) ?? target.domain;
  const domInfo = domains.byId[resolvedDomain];
  const kindLabel = domains.collectorLabel(target.kind);

  const [loaded, setLoaded] = useState(false);
  const [savedCfg, setSavedCfg] = useState<Record<string, unknown> | null>(null);
  const [setupUrl, setSetupUrl] = useState("");
  const [discovery, setDiscovery] = useState<SourceDiscovery | null>(null);
  const [verifiedOk, setVerifiedOk] = useState(false);
  const [verifiedAccts, setVerifiedAccts] = useState<Record<string, boolean>>({});
  const [secretInputs, setSecretInputs] = useState<Record<string, string>>({});
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [statusLine, setStatusLine] = useState<{ ok: boolean; text: string } | null>(null);
  const [authUrl, setAuthUrl] = useState("");
  const [deviceFlow, setDeviceFlow] = useState<GithubDeviceStartResponse | null>(null);

  const pollTimerRef = useRef<number | null>(null);
  const pollGenRef = useRef(0);
  const mountedRef = useRef(true);

  const clearPoll = useCallback(() => {
    pollGenRef.current += 1;
    if (pollTimerRef.current !== null) {
      window.clearTimeout(pollTimerRef.current);
      pollTimerRef.current = null;
    }
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      clearPoll();
    };
  }, [clearPoll]);

  const reload = useCallback(async (force = false) => {
    try {
      if (force) invalidateSourceSetupCache();
      const cfgRes = await fetchSetupConfigCached(force);
      if (!mountedRef.current) return;
      // The workspace's primary connection of this kind (collector settings plus `enabled`).
      const conn = cfgRes.connections.find((c) => c.workspace === resolvedDomain && c.kind === target.kind && c.primary !== false);
      const col: Record<string, unknown> | null = conn ? { ...conn.config, enabled: conn.enabled } : null;
      setSavedCfg(col);
      setSetupUrl(cfgRes.collector_schema?.[target.kind]?.setup_url ?? "");
      if (!col) {
        setDiscovery(null);
        setLoaded(true);
        return;
      }
      const svcs: string[] = [];
      const topSvc = typeof col.keychain_service === "string" && col.keychain_service.trim()
        ? col.keychain_service.trim()
        : collectorKeychainService(resolvedDomain, target.kind);
      if (topSvc) svcs.push(topSvc);
      if (target.kind === "mail") {
        for (const acct of extractEnabledMailAccounts(resolvedDomain, col)) {
          if (acct.keychain_service) svcs.push(acct.keychain_service);
        }
      }
      const disc = await loadCollectorDiscovery(target.kind, svcs, force);
      if (!mountedRef.current) return;
      setDiscovery(disc);
      setLoaded(true);
    } catch {
      if (mountedRef.current) setLoaded(true);
    }
  }, [resolvedDomain, target.kind]);

  useEffect(() => { void reload(false); }, [reload]);
  useEffect(() => domainsConfigChanged.on(() => { void reload(false); }), [reload]);

  const enabled = savedCfg ? savedCfg.enabled !== false : false;

  const keychainService = useMemo(() => {
    if (savedCfg && typeof savedCfg.keychain_service === "string" && savedCfg.keychain_service.trim()) {
      return savedCfg.keychain_service.trim();
    }
    return collectorKeychainService(resolvedDomain, target.kind);
  }, [resolvedDomain, savedCfg, target.kind]);

  const mailAccounts = useMemo<MailAcctView[]>(
    () => (target.kind === "mail" ? extractEnabledMailAccounts(resolvedDomain, savedCfg) : []),
    [resolvedDomain, savedCfg, target.kind],
  );

  const isReady = useMemo(() => {
    if (!enabled) return true;
    if (verifiedOk) return true;
    if (!discovery) return false;
    if (target.kind === "feishu") {
      const prof = typeof savedCfg?.profile === "string" && savedCfg.profile.trim() ? savedCfg.profile.trim() : "default";
      return Boolean(discovery.lark_cli?.installed && discovery.lark_cli.profiles.some((p) => p.name === prof && p.authenticated));
    }
    if (target.kind === "wecom") {
      const streamOn = savedCfg?.stream_enabled === true;
      const botId = typeof savedCfg?.bot_id === "string" ? savedCfg.bot_id.trim() : "";
      const prof = typeof savedCfg?.profile === "string" && savedCfg.profile.trim() ? savedCfg.profile.trim() : "default";
      const cliOk = Boolean(discovery.wecom_cli?.profiles.some((p) => p.name === prof && p.authenticated));
      const kcOk = !streamOn || (Boolean(botId) && Boolean(keychainService && discovery.keychain?.[keychainService]));
      return (cliOk || streamOn) && kcOk;
    }
    if (target.kind === "mail") {
      return mailAccounts.length > 0 && mailAccounts.every((a) => Boolean(discovery.keychain?.[a.keychain_service] || verifiedAccts[a.id]));
    }
    if (target.kind === "cnb" && Array.isArray(savedCfg?.local_repo_roots) && savedCfg.local_repo_roots.length > 0) {
      return true;
    }
    return Boolean(keychainService && discovery.keychain?.[keychainService]);
  }, [discovery, enabled, keychainService, mailAccounts, savedCfg, target.kind, verifiedAccts, verifiedOk]);

  const runTest = useCallback(async (acctId?: string) => {
    const resolvedAcct = acctId || mailAccounts[0]?.id;
    setBusyAction(acctId ? `test:${acctId}` : "test");
    setStatusLine(null);
    try {
      const res = target.kind === "mail"
        ? await testMailAccount({ domain: resolvedDomain, account_id: resolvedAcct })
        : await testSourceCollector(target.kind, savedCfg ?? {});
      if (!mountedRef.current) return;
      if (res.ok) {
        if (target.kind === "mail" && resolvedAcct) {
          setVerifiedAccts((prev) => ({ ...prev, [resolvedAcct]: true }));
        } else {
          setVerifiedOk(true);
        }
      }
      setStatusLine({ ok: res.ok, text: res.message || (res.ok ? t.readyBadge : t.pendingBadge) });
    } catch (err) {
      if (mountedRef.current) setStatusLine({ ok: false, text: errMsg(err, t.pendingBadge) });
    } finally {
      if (mountedRef.current) setBusyAction(null);
    }
  }, [mailAccounts, resolvedDomain, savedCfg, t.pendingBadge, t.readyBadge, target.kind]);

  const saveSecretAndTest = useCallback(async (svc: string, inputKey: string, acctId?: string) => {
    const val = (secretInputs[inputKey] ?? "").trim();
    if (!val || !svc) return;
    setBusyAction(`save:${inputKey}`);
    setStatusLine(null);
    try {
      await saveSourceKeychainToken({ keychain_service: svc, token: val });
      if (!mountedRef.current) return;
      setSecretInputs((prev) => ({ ...prev, [inputKey]: "" }));
      await reload(true);
      await runTest(acctId);
      domainsConfigChanged.emit("ask");
    } catch (err) {
      if (mountedRef.current) setStatusLine({ ok: false, text: errMsg(err, t.pendingBadge) });
    } finally {
      if (mountedRef.current) setBusyAction(null);
    }
  }, [reload, runTest, secretInputs, t.pendingBadge]);

  const importGh = useCallback(async () => {
    if (!keychainService) return;
    setBusyAction("gh");
    setStatusLine(null);
    try {
      await importGithubFromGh(keychainService);
      await reload(true);
      await runTest();
      domainsConfigChanged.emit("ask");
    } catch (err) {
      if (mountedRef.current) setStatusLine({ ok: false, text: errMsg(err, t.pendingBadge) });
    } finally {
      if (mountedRef.current) setBusyAction(null);
    }
  }, [keychainService, reload, runTest, t.pendingBadge]);

  const importGit = useCallback(async () => {
    if (!keychainService) return;
    const kind = target.kind as "github" | "gitlab" | "cnb";
    const host = kind === "gitlab" && typeof savedCfg?.base_url === "string"
      ? savedCfg.base_url
      : kind === "cnb" && typeof savedCfg?.host === "string"
        ? savedCfg.host
        : undefined;
    setBusyAction("git");
    setStatusLine(null);
    try {
      await importGitCredential({ type: kind, host, keychain_service: keychainService });
      await reload(true);
      await runTest();
      domainsConfigChanged.emit("ask");
    } catch (err) {
      if (mountedRef.current) setStatusLine({ ok: false, text: errMsg(err, t.pendingBadge) });
    } finally {
      if (mountedRef.current) setBusyAction(null);
    }
  }, [keychainService, reload, runTest, savedCfg, t.pendingBadge, target.kind]);

  const startGithubDevice = useCallback(async () => {
    if (!keychainService) return;
    setBusyAction("device");
    setStatusLine(null);
    clearPoll();
    const gen = pollGenRef.current;
    try {
      const start = await startGithubDeviceFlow();
      if (!mountedRef.current || pollGenRef.current !== gen) return;
      setDeviceFlow(start);
      const scheduleNext = (delaySec: number) => {
        if (!mountedRef.current || pollGenRef.current !== gen) return;
        pollTimerRef.current = window.setTimeout(async () => {
          if (!mountedRef.current || pollGenRef.current !== gen) return;
          try {
            const p = await pollGithubDeviceFlow({
              client_id: start.client_id, device_code: start.device_code, keychain_service: keychainService,
            });
            if (!mountedRef.current || pollGenRef.current !== gen) return;
            if (p.status === "authorized") {
              setDeviceFlow(null);
              await reload(true);
              await runTest();
              domainsConfigChanged.emit("ask");
            } else {
              scheduleNext(Math.max(5, Number(p.interval) || start.interval || 5));
            }
          } catch (err) {
            if (!mountedRef.current || pollGenRef.current !== gen) return;
            setDeviceFlow(null);
            setStatusLine({ ok: false, text: errMsg(err, t.pendingBadge) });
          }
        }, delaySec * 1000);
      };
      scheduleNext(Math.max(5, start.interval || 5));
    } catch (err) {
      if (mountedRef.current) setStatusLine({ ok: false, text: errMsg(err, t.pendingBadge) });
    } finally {
      if (mountedRef.current) setBusyAction(null);
    }
  }, [clearPoll, keychainService, reload, runTest, t.pendingBadge]);

  const startCliOauth = useCallback(async (kind: "feishu" | "wecom") => {
    const prof = typeof savedCfg?.profile === "string" && savedCfg.profile.trim() ? savedCfg.profile.trim() : "default";
    setBusyAction("oauth");
    setStatusLine(null);
    clearPoll();
    const gen = pollGenRef.current;
    try {
      const cfgDir = typeof savedCfg?.config_dir === "string" && savedCfg.config_dir.trim() ? savedCfg.config_dir.trim() : undefined;
      const res = kind === "feishu" ? await startFeishuInit({ name: prof }) : await startWecomInit({ profile: prof, config_dir: cfgDir });
      if (!mountedRef.current || pollGenRef.current !== gen) return;
      if (res.verification_url) setAuthUrl(res.verification_url);
      if (res.done) {
        setAuthUrl("");
        setStatusLine({ ok: true, text: t.authDone });
        await reload(true);
        domainsConfigChanged.emit("ask");
        return;
      }
      const schedulePoll = () => {
        if (!mountedRef.current || pollGenRef.current !== gen) return;
        pollTimerRef.current = window.setTimeout(async () => {
          if (!mountedRef.current || pollGenRef.current !== gen) return;
          try {
            const st = kind === "feishu" ? await getFeishuInitStatus(res.session_id) : await getWecomInitStatus(res.session_id);
            if (!mountedRef.current || pollGenRef.current !== gen) return;
            if (st.verification_url) setAuthUrl(st.verification_url);
            if (st.status === "done") {
              setAuthUrl("");
              setStatusLine({ ok: true, text: t.authDone });
              await reload(true);
              domainsConfigChanged.emit("ask");
            } else if (st.status === "error") {
              setAuthUrl("");
              setStatusLine({ ok: false, text: st.error || t.pendingBadge });
            } else {
              schedulePoll();
            }
          } catch {
            if (mountedRef.current && pollGenRef.current === gen) setAuthUrl("");
          }
        }, 2000);
      };
      schedulePoll();
    } catch (err) {
      if (mountedRef.current) setStatusLine({ ok: false, text: errMsg(err, t.pendingBadge) });
    } finally {
      if (mountedRef.current) setBusyAction(null);
    }
  }, [clearPoll, reload, savedCfg, t.authDone, t.pendingBadge]);

  const syncNow = useCallback(async () => {
    setBusyAction("sync");
    try {
      const res = await triggerSync(resolvedDomain);
      if (!mountedRef.current) return;
      if (res.ok) {
        const msg = t.syncDone(res.duration_seconds ?? 0);
        setStatusLine({ ok: true, text: msg });
        onToast(msg);
        domainsConfigChanged.emit("ask");
        onSynced?.();
      } else {
        setStatusLine({ ok: false, text: res.error || t.pendingBadge });
      }
    } catch (err) {
      if (mountedRef.current) setStatusLine({ ok: false, text: errMsg(err, t.pendingBadge) });
    } finally {
      if (mountedRef.current) setBusyAction(null);
    }
  }, [onSynced, onToast, resolvedDomain, t]);

  const setSecretInput = useCallback((key: string, val: string) => {
    setSecretInputs((prev) => ({ ...prev, [key]: val }));
  }, []);

  return {
    loaded,
    missing: loaded && savedCfg === null,
    savedCfg,
    setupUrl,
    discovery,
    domInfo,
    kindLabel,
    enabled,
    isReady,
    keychainService,
    mailAccounts,
    verifiedAccts,
    secretInputs,
    setSecretInput,
    busyAction,
    statusLine,
    authUrl,
    deviceFlow,
    runTest,
    saveSecretAndTest,
    importGh,
    importGit,
    startGithubDevice,
    startCliOauth,
    syncNow,
  };
}
