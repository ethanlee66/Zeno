import { useEffect, useState } from "react";
import { KeyRound, RefreshCw } from "lucide-react";
import {
  ApiError, completeFeishuAuth, getFeishuInitStatus, getSourceKeychainStatus, importGitCredential, importGithubFromGh,
  pollGithubDeviceFlow, saveSourceKeychainToken, startFeishuAuth, startFeishuInit, startGithubDeviceFlow,
  type LarkProfileInfo,
} from "../../api";
import { useT } from "../../i18n";
import { errMsg, useCopyFeedback } from "../../utils/common";
import { Button, CopyIcon, Input } from "../ui";
import { ConnectedBar, ExtLink, PendingLinkBox, SlackSetupSteps, StatusLine, useAuthState } from "./AuthBannerBits";

// ---------------------------------------------------------------------------
// Auth banners (Feishu & Keychain collectors sharing useAuthState / ConnectedBar / PendingLinkBox / ExtLink)

export function FeishuAuthBanner({ domainId, profile, larkInstalled, profiles, onSelectProfile, onRefreshDiscovery }: {
  domainId: string; profile: string; larkInstalled: boolean; profiles: LarkProfileInfo[];
  onSelectProfile: (profile: string) => void; onRefreshDiscovery: () => void;
}) {
  const tf = useT().settings.domains.feishu;
  const [switching, setSwitching] = useState(false), [showManual, setShowManual] = useState(false), [manualInput, setManualInput] = useState(profile);
  const [initializing, setInitializing] = useState(false), [authUrl, setAuthUrl] = useState(""), [initUrl, setInitUrl] = useState("");
  const [localAuthed, setLocalAuthed] = useState<{ profile: string; userName: string } | null>(null);
  const { statusMsg, setStatusMsg, busy: authing, timerRef, run } = useAuthState();
  const { copied, copy } = useCopyFeedback(1800);

  const matched = profiles.find((p) => p.name === profile);
  const isAuthed = Boolean(profile && (matched?.authenticated || localAuthed?.profile === profile));
  const displayUser = (localAuthed?.profile === profile ? localAuthed.userName : "") || matched?.user_name || "";

  const runBrowserAuth = (targetProfile: string) => {
    const p = targetProfile.trim() || "default";
    onSelectProfile(p); setAuthUrl("");
    return run(async () => {
      const start = await startFeishuAuth(p);
      setAuthUrl(start.verification_url);
      window.open(start.verification_url, "_blank", "noopener,noreferrer");
      const done = await completeFeishuAuth(p, start.device_code);
      setAuthUrl(""); setSwitching(false); setLocalAuthed({ profile: p, userName: done.user_name || "" }); onRefreshDiscovery();
      setStatusMsg({ ok: true, text: tf.authOk(done.user_name || "", p) });
    }, tf.authFailed, () => setAuthUrl(""));
  };

  async function runCreateAppInit() {
    setInitializing(true); setInitUrl(""); setStatusMsg(null);
    try {
      const start = await startFeishuInit({ name: profiles.length === 0 ? "default" : domainId || "work", brand: "feishu" });
      if (start.done) { setInitializing(false); onSelectProfile(start.profile); onRefreshDiscovery(); void runBrowserAuth(start.profile); return; }
      setInitUrl(start.verification_url); window.open(start.verification_url, "_blank", "noopener,noreferrer");
      const poll = () => {
        timerRef.current = window.setTimeout(async () => {
          try {
            const st = await getFeishuInitStatus(start.session_id);
            if (st.status === "done") {
              setInitializing(false); setInitUrl(""); onSelectProfile(st.profile); onRefreshDiscovery();
              setStatusMsg({ ok: true, text: tf.appCreated(st.profile) });
              void runBrowserAuth(st.profile);
            } else if (st.status === "error") { setInitializing(false); setInitUrl(""); setStatusMsg({ ok: false, text: st.error || tf.appCreateFailed }); }
            else poll();
          } catch (err) { setInitializing(false); setInitUrl(""); setStatusMsg({ ok: false, text: errMsg(err, tf.initStatusFailed) }); }
        }, 2000);
      };
      poll();
    } catch (e) { setInitializing(false); setInitUrl(""); setStatusMsg({ ok: false, text: errMsg(e, tf.initStartFailed) }); }
  }

  if (!larkInstalled) {
    const installCmd = "npm install -g @larksuite/cli";
    return (
      <div className="space-y-2 rounded-lg border border-amber-200/80 bg-amber-50/70 p-3 text-xs text-amber-900">
        <div className="flex flex-wrap items-center justify-between gap-2"><span className="font-medium">{tf.notInstalled}</span><Button variant="soft" size="xs" onClick={onRefreshDiscovery}><RefreshCw className="h-3 w-3" />{tf.redetect}</Button></div>
        <div className="flex flex-wrap items-center gap-1.5 rounded-md border border-amber-200/90 bg-white px-2.5 py-1.5 font-mono text-xs text-stone-800">
          <code className="flex-1 select-all">{installCmd}</code>
          <button type="button" onClick={() => copy(installCmd)} className="inline-flex shrink-0 items-center gap-1 font-sans text-xs font-medium text-indigo-600 transition hover:text-indigo-700">
            <CopyIcon copied={copied} className="h-3 w-3" />
            <span>{copied ? tf.copied : tf.copyCmd}</span>
          </button>
        </div>
        <div className="text-xs text-amber-800/80">{tf.installHint}</div>
      </div>
    );
  }
  if (isAuthed && !switching && !authing && !initializing) {
    return (
      <ConnectedBar
        title={tf.connected(displayUser)} subtitle={<span className="font-mono">· {profile}</span>} statusMsg={statusMsg}
        actions={<><Button variant="ghost" size="xs" onClick={() => void runBrowserAuth(profile)}>{tf.reauth}</Button><Button variant="ghost" size="xs" onClick={() => setSwitching(true)}>{tf.switchAccount}</Button></>}
      />
    );
  }

  const busy = authing || initializing;
  return (
    <div className="space-y-2.5 rounded-xl border border-stone-200/90 bg-white p-4">
      {profile && !switching ? (
        <div className="flex flex-wrap items-center justify-between gap-2">
          <Button variant="primary" size="sm" disabled={busy} onClick={() => void runBrowserAuth(profile)}><KeyRound className="h-3.5 w-3.5" />{authing ? tf.waitingAuth : tf.browserAuth(profile)}</Button>
          <button type="button" onClick={() => setSwitching(true)} className="text-xs text-stone-500 hover:text-stone-900 hover:underline">{tf.switchAccount}</button>
        </div>
      ) : (
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-1.5">
            {profiles.length > 0 ? profiles.map((p, idx) => (
              <Button key={p.name} variant={idx === 0 ? "primary" : "soft"} size="sm" disabled={busy} onClick={() => {
                if (p.authenticated) { onSelectProfile(p.name); setSwitching(false); setStatusMsg({ ok: true, text: tf.connectedProfile(p.user_name, p.name) }); }
                else void runBrowserAuth(p.name);
              }}>
                <KeyRound className="h-3.5 w-3.5" />{p.authenticated ? tf.connectProfile(p.user_name, p.name) : tf.authProfile(p.name)}
              </Button>
            )) : (
              <Button variant="primary" size="sm" disabled={busy} onClick={() => void runCreateAppInit()}><KeyRound className="h-3.5 w-3.5" />{initializing ? tf.waitingScan : tf.scanCreate}</Button>
            )}
          </div>
          <div className="flex items-center gap-2.5 text-xs text-stone-500">
            {profiles.length > 0 && <button type="button" disabled={busy} onClick={() => void runCreateAppInit()} className="hover:text-stone-900 hover:underline">{tf.newConnection}</button>}
            <button type="button" onClick={() => { setManualInput(profile); setShowManual((v) => !v); }} className="hover:text-stone-900 hover:underline">{showManual ? tf.hideManual : tf.manualProfile}</button>
            {switching && profile && <button type="button" onClick={() => setSwitching(false)} className="hover:text-stone-900">{tf.cancel}</button>}
          </div>
        </div>
      )}
      {initUrl && <PendingLinkBox text={tf.initPending} url={initUrl} linkLabel={tf.reopenPage} />}
      {authUrl && <PendingLinkBox text={tf.authPending} url={authUrl} linkLabel={tf.reopenAuth} note={tf.authNote} />}
      {showManual && (
        <div className="flex flex-wrap items-center gap-1.5">
          <Input size="sm" value={manualInput} onChange={(e) => setManualInput(e.target.value)} placeholder={tf.manualPlaceholder} className="min-w-[14rem] flex-1 bg-white font-mono" />
          <Button variant="soft" size="xs" disabled={!manualInput.trim()} onClick={() => { onSelectProfile(manualInput.trim()); setShowManual(false); setSwitching(false); }}>{tf.ok}</Button>
        </div>
      )}
      <StatusLine msg={statusMsg} />
    </div>
  );
}

export function CollectorAuthBanner({ collectorType, label, keychainSupported, ghAuthenticated, gitCredentialAvailable, host, service, defaultService, initialConfigured, tokenUrl, onEnsureService }: {
  collectorType: string; label: string; keychainSupported: boolean; ghAuthenticated: boolean; gitCredentialAvailable: boolean;
  host?: string; service: string; defaultService: string; initialConfigured?: boolean; tokenUrl?: string; onEnsureService: (svc: string) => void;
}) {
  const hasOneClick = (collectorType === "github" && (ghAuthenticated || gitCredentialAvailable)) || (collectorType === "cnb" && gitCredentialAvailable);
  const [token, setToken] = useState(""), [configured, setConfigured] = useState<boolean | null>(initialConfigured ?? null), [editing, setEditing] = useState(false);
  const [showGuide, setShowGuide] = useState(collectorType === "slack"), [showManual, setShowManual] = useState(collectorType !== "github" && !hasOneClick);
  const [clientId, setClientId] = useState(""), [showDeviceInput, setShowDeviceInput] = useState(false);
  const [deviceState, setDeviceState] = useState<{ userCode: string; verificationUri: string } | null>(null);
  const { statusMsg, setStatusMsg, busy: saving, timerRef, run } = useAuthState();
  const tk = useT().settings.domains.auth;
  const tw = useT().settings.domains.wecom;
  const secretLabel = collectorType === "dingtalk" ? "Client Secret" : collectorType === "wecom" ? "Bot Secret" : collectorType === "slack" ? "User OAuth Token" : "Access Token";

  useEffect(() => { setShowGuide(collectorType === "slack"); }, [collectorType]);

  useEffect(() => { if (collectorType === "cnb" && gitCredentialAvailable && !editing) setShowManual(false); }, [collectorType, gitCredentialAvailable, editing]);
  useEffect(() => {
    const target = service || defaultService;
    if (service && initialConfigured !== undefined) { setConfigured(initialConfigured); return; }
    let cancelled = false;
    getSourceKeychainStatus(target).then((res) => { if (!cancelled && res.ok) setConfigured(res.configured); }).catch(() => {});
    return () => { cancelled = true; };
  }, [service, defaultService, initialConfigured]);

  const ensureSvc = (skip = false) => { const t = service || defaultService; if (!service && !skip) onEnsureService(t); return t; };
  const save = (clear = false) => run(async () => {
    const res = await saveSourceKeychainToken({ keychain_service: ensureSvc(clear), token: clear ? "" : token, clear });
    setConfigured(res.configured); if (!clear) { setToken(""); setEditing(false); }
    setStatusMsg({ ok: true, text: clear ? tk.disconnected : tk.connectedSaved(label) });
  }, tk.keychainFailed);
  const importGh = () => run(async () => {
    const res = await importGithubFromGh(ensureSvc());
    setConfigured(res.configured); setEditing(false);
    setStatusMsg({ ok: true, text: tk.ghConnected(res.username ?? "") });
  }, tk.ghImportFailed);
  const importGitCred = () => {
    if (collectorType !== "cnb" && collectorType !== "gitlab" && collectorType !== "github") return;
    return run(async () => {
      const res = await importGitCredential({ type: collectorType, host, keychain_service: ensureSvc() });
      setConfigured(res.configured); setEditing(false);
      setStatusMsg({ ok: true, text: tk.gitConnected(label, res.username ?? "") });
    }, tk.gitNotFound, () => setShowManual(true));
  };
  const startDeviceFlow = () => run(async () => {
    const targetService = ensureSvc();
    const res = await startGithubDeviceFlow(clientId.trim() || undefined);
    setDeviceState({ userCode: res.user_code, verificationUri: res.verification_uri });
    window.open(res.verification_uri, "_blank", "noopener,noreferrer");
    const poll = (sec: number) => {
      timerRef.current = window.setTimeout(async () => {
        try {
          const p = await pollGithubDeviceFlow({ client_id: res.client_id, device_code: res.device_code, keychain_service: targetService });
          if (p.status === "authorized") { setConfigured(true); setEditing(false); setDeviceState(null); setStatusMsg({ ok: true, text: tk.deviceOk }); }
          else poll(Math.max(p.interval || res.interval || 5, 5));
        } catch (err) { setDeviceState(null); setStatusMsg({ ok: false, text: errMsg(err, tk.devicePollFailed) }); }
      }, sec * 1000);
    };
    poll(Math.max(res.interval || 5, 5));
  }, tk.deviceStartFailed, (_msg, err) => { if (err instanceof ApiError && (err.data as { code?: string } | null)?.code === "client_id_required") setShowDeviceInput(true); });

  if (configured === true && !editing) {
    return (
      <ConnectedBar
        title={tk.connected(label)} subtitle={tk.inKeychain} statusMsg={statusMsg}
        actions={<><Button variant="ghost" size="xs" onClick={() => setEditing(true)}>{tk.replace}</Button><Button variant="ghost" size="xs" disabled={saving} onClick={() => void save(true)}>{tk.disconnect}</Button></>}
      />
    );
  }

  return (
    <div className="space-y-2.5 rounded-xl border border-stone-200/90 bg-white p-4">
      {collectorType === "github" ? (
        <>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <Button variant="primary" size="sm" disabled={saving} onClick={() => void (ghAuthenticated ? importGh() : gitCredentialAvailable ? importGitCred() : startDeviceFlow())}>
              <KeyRound className="h-3.5 w-3.5" />
              {ghAuthenticated ? (saving ? tk.connecting : tk.ghOneClick) : gitCredentialAvailable ? (saving ? tk.connecting : tk.gitOneClick) : (saving ? tk.starting : tk.deviceConnect)}
            </Button>
            <div className="flex items-center gap-2.5 text-xs text-stone-500">
              {(ghAuthenticated || gitCredentialAvailable) && <button type="button" disabled={saving} onClick={() => void startDeviceFlow()} className="hover:text-stone-900 hover:underline">{tk.deviceShort}</button>}
              <button type="button" onClick={() => setShowManual((v) => !v)} className="hover:text-stone-900 hover:underline">{showManual ? tk.hideToken : tk.pasteToken}</button>
              {editing && <button type="button" onClick={() => setEditing(false)} className="hover:text-stone-900">{tk.cancel}</button>}
            </div>
          </div>
          {showDeviceInput && !deviceState && (
            <div className="space-y-1.5">
              <div className="flex flex-wrap items-center gap-1.5">
                <Input size="sm" value={clientId} onChange={(e) => setClientId(e.target.value)} placeholder={tk.clientIdPlaceholder} className="min-w-[14rem] flex-1 bg-white font-mono" />
                <Button variant="soft" size="xs" disabled={saving || !clientId.trim()} onClick={() => void startDeviceFlow()}>{tk.startAuth}</Button>
              </div>
              <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-stone-500">
                <span>{tk.deviceHint}</span>
                <ExtLink href="https://github.com/settings/applications/new" label={tk.createApp} />
              </div>
            </div>
          )}
          {deviceState && (
            <PendingLinkBox
              text={tk.enterCode(<strong className="ml-1 rounded bg-white px-1.5 py-0.5 font-mono text-sm tracking-wider text-indigo-700">{deviceState.userCode}</strong>)}
              url={deviceState.verificationUri} linkLabel={tk.openAuth} note={tk.deviceWaiting}
            />
          )}
        </>
      ) : collectorType === "cnb" && gitCredentialAvailable ? (
        <div className="flex flex-wrap items-center justify-between gap-2">
          <Button variant="primary" size="sm" disabled={saving} onClick={() => void importGitCred()}><KeyRound className="h-3.5 w-3.5" />{saving ? tk.connecting : tk.cnbOneClick}</Button>
          <div className="flex items-center gap-2.5 text-xs text-stone-500">
            <button type="button" onClick={() => setShowManual((v) => !v)} className="hover:text-stone-900 hover:underline">{showManual ? tk.hideToken : tk.pasteToken}</button>
            {editing && <button type="button" onClick={() => setEditing(false)} className="hover:text-stone-900">{tk.cancel}</button>}
          </div>
        </div>
      ) : (
        <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
          <span className="flex items-center gap-1.5 font-medium text-stone-700"><KeyRound className="h-3.5 w-3.5 text-stone-500" />{secretLabel}<span className="font-normal text-stone-400">{tk.autoKeychain}</span></span>
          <div className="flex items-center gap-2.5">
            {(collectorType === "dingtalk" || collectorType === "wecom" || collectorType === "slack") && <button type="button" onClick={() => setShowGuide((v) => !v)} className="text-stone-500 hover:text-stone-900 hover:underline">{showGuide ? tk.hideGuide : tk.guide}</button>}
            {(collectorType === "gitlab" || collectorType === "cnb") && <button type="button" disabled={saving} onClick={() => void importGitCred()} className="font-medium text-stone-600 hover:text-stone-900 hover:underline">{tk.importGit}</button>}
            {tokenUrl && <ExtLink href={tokenUrl} label={collectorType === "slack" ? tk.slackCreateApp : tk.getToken} />}
            {editing && <button type="button" onClick={() => setEditing(false)} className="text-stone-500 hover:text-stone-900">{tk.cancel}</button>}
          </div>
        </div>
      )}
      {collectorType === "dingtalk" && showGuide && (
        <ol className="list-decimal space-y-1 rounded-md border border-stone-200/80 bg-white px-5 py-2 text-xs leading-relaxed text-stone-600">
          <li>{tk.dingtalk1}</li>
          <li>{tk.dingtalk2(<strong>{tk.dingtalkStream}</strong>)}</li>
          <li>{tk.dingtalk3}</li>
        </ol>
      )}
      {collectorType === "wecom" && showGuide && (
        <ol className="list-decimal space-y-1 rounded-md border border-stone-200/80 bg-white px-5 py-2 text-xs leading-relaxed text-stone-600">
          <li>{tw.botGuide1}</li>
          <li>{tw.botGuide2(<strong>{tw.botGuideWs}</strong>)}</li>
          <li>{tw.botGuide3}</li>
        </ol>
      )}
      {collectorType === "slack" && showGuide && <SlackSetupSteps />}
      {!keychainSupported && <div className="rounded-md border border-amber-200/80 bg-amber-50/70 px-2.5 py-1.5 text-xs text-amber-800">{tk.nonMacos(<code className="font-mono">env_var</code>)}</div>}
      {showManual && (
        <div className="flex flex-wrap items-center gap-1.5">
          <Input size="sm" type="password" value={token} onChange={(e) => setToken(e.target.value)} placeholder={collectorType === "slack" ? "xoxp-…" : tk.pastePlaceholder(secretLabel)} aria-label={secretLabel} className="min-w-[14rem] flex-1 bg-white" />
          <Button variant="soft" size="xs" disabled={saving || !token.trim()} onClick={() => void save(false)}>{saving ? tk.saving : tk.save}</Button>
          {collectorType === "github" && tokenUrl && <ExtLink href={tokenUrl} label={tk.generate} className="px-1 text-xs text-indigo-600 hover:text-indigo-700" />}
        </div>
      )}
      <StatusLine msg={statusMsg} />
    </div>
  );
}
