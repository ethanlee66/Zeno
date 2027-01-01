import { useState } from "react";
import { KeyRound, RefreshCw } from "lucide-react";
import { getWecomInitStatus, startWecomInit, type WecomProfileInfo } from "../../api";
import { useT } from "../../i18n";
import { errMsg, useCopyFeedback } from "../../utils/common";
import { Button, CopyIcon, Input } from "../ui";
import { ConnectedBar, PendingLinkBox, StatusLine, useAuthState } from "./AuthBannerBits";

export function WecomAuthBanner({ domainId, profile, configDir, installed, profiles, onSelectProfile, onRefreshDiscovery }: {
  domainId: string;
  profile: string;
  configDir: string;
  installed: boolean;
  profiles: WecomProfileInfo[];
  onSelectProfile: (profile: string) => void;
  onRefreshDiscovery: () => void;
}) {
  const tw = useT().settings.domains.wecom;
  const activeProfile = profile || "default";
  const [switching, setSwitching] = useState(false);
  const [showManual, setShowManual] = useState(false);
  const [manualInput, setManualInput] = useState(activeProfile);
  const [initUrl, setInitUrl] = useState("");
  const [showTerminalFallback, setShowTerminalFallback] = useState(false);
  const [localAuthed, setLocalAuthed] = useState<string | null>(null);
  const { statusMsg, setStatusMsg, busy: initializing, setBusy: setInitializing, timerRef } = useAuthState();
  const { copied: installCopied, copy: copyInstall } = useCopyFeedback(1800);
  const { copied: authCmdCopied, copy: copyAuthCmd } = useCopyFeedback(1800);

  const matched = profiles.find((p) => p.name === activeProfile);
  const isAuthed = Boolean(matched?.authenticated || localAuthed === activeProfile);
  const displayBot = matched?.bot_id || "";
  const suggestedIsolated = domainId && domainId !== "default" ? domainId : "work";
  const isWindows = typeof navigator !== "undefined" && /Win/i.test(navigator.platform || navigator.userAgent);
  const isolatedDir = configDir || (isWindows ? `$env:USERPROFILE\\.config\\wecom-profiles\\${activeProfile}` : `~/.config/wecom-profiles/${activeProfile}`);
  const authCmd = activeProfile === "default" && !configDir
    ? "wecom-cli auth init"
    : isWindows
      ? `$env:WECOM_CLI_CONFIG_DIR="${isolatedDir}"; wecom-cli auth init`
      : `WECOM_CLI_CONFIG_DIR="${isolatedDir}" wecom-cli auth init`;

  async function runWecomInit(targetProfile: string) {
    const p = targetProfile.trim() || "default";
    onSelectProfile(p);
    setInitializing(true);
    setInitUrl("");
    setStatusMsg(null);
    setShowTerminalFallback(false);
    try {
      const start = await startWecomInit({ profile: p, config_dir: configDir || undefined });
      if (start.done) {
        setInitializing(false);
        setSwitching(false);
        setLocalAuthed(p);
        onRefreshDiscovery();
        setStatusMsg({ ok: true, text: tw.initDone(p) });
        return;
      }
      setInitUrl(start.verification_url);
      window.open(start.verification_url, "_blank", "noopener,noreferrer");
      const poll = () => {
        timerRef.current = window.setTimeout(async () => {
          try {
            const st = await getWecomInitStatus(start.session_id);
            if (st.status === "done") {
              setInitializing(false);
              setInitUrl("");
              setSwitching(false);
              setLocalAuthed(st.profile || p);
              onRefreshDiscovery();
              setStatusMsg({ ok: true, text: tw.initDone(st.profile || p) });
            } else if (st.status === "error") {
              setInitializing(false);
              setInitUrl("");
              setShowTerminalFallback(true);
              setStatusMsg({ ok: false, text: st.error || tw.initFailed });
            } else {
              poll();
            }
          } catch (err) {
            setInitializing(false);
            setInitUrl("");
            setStatusMsg({ ok: false, text: errMsg(err, tw.initStatusFailed) });
          }
        }, 2000);
      };
      poll();
    } catch (e) {
      setInitializing(false);
      setInitUrl("");
      setShowTerminalFallback(true);
      setStatusMsg({ ok: false, text: errMsg(e, tw.initStartFailed) });
    }
  }

  if (!installed) {
    const installCmd = "npm install -g @wecom/cli";
    return (
      <div className="space-y-2 rounded-lg border border-amber-200/80 bg-amber-50/70 p-3 text-xs text-amber-900">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span className="font-medium">{tw.notInstalled}</span>
          <Button variant="soft" size="xs" onClick={onRefreshDiscovery}>
            <RefreshCw className="h-3 w-3" />{tw.redetect}
          </Button>
        </div>
        <div className="flex flex-wrap items-center gap-1.5 rounded-md border border-amber-200/90 bg-white px-2.5 py-1.5 font-mono text-xs text-stone-800">
          <code className="flex-1 select-all">{installCmd}</code>
          <button
            type="button"
            onClick={() => copyInstall(installCmd)}
            className="inline-flex shrink-0 items-center gap-1 font-sans text-xs font-medium text-indigo-600 transition hover:text-indigo-700"
          >
            <CopyIcon copied={installCopied} className="h-3 w-3" />
            <span>{installCopied ? tw.copied : tw.copyCmd}</span>
          </button>
        </div>
        <div className="text-xs text-amber-800/80">{tw.installHint}</div>
      </div>
    );
  }

  if (isAuthed && !switching && !initializing) {
    return (
      <ConnectedBar
        title={tw.connected(displayBot)}
        subtitle={<span className="font-mono">· {activeProfile}</span>}
        statusMsg={statusMsg}
        actions={
          <>
            <Button variant="ghost" size="xs" onClick={() => void runWecomInit(activeProfile)}>{tw.reauth}</Button>
            <Button variant="ghost" size="xs" onClick={() => setSwitching(true)}>{tw.switchProfile}</Button>
          </>
        }
      />
    );
  }

  // Show discovered profiles immediately when unauthenticated (or switching), matching FeishuAuthBanner.
  const showProfiles = profiles.length > 0 && (switching || !isAuthed);
  return (
    <div className="space-y-2.5 rounded-xl border border-stone-200/90 bg-white p-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-1.5">
          {showProfiles ? (
            profiles.map((p, idx) => (
              <Button
                key={p.name}
                variant={idx === 0 ? "primary" : "soft"}
                size="sm"
                disabled={initializing}
                onClick={() => {
                  if (p.authenticated) {
                    onSelectProfile(p.name);
                    setSwitching(false);
                    setStatusMsg({ ok: true, text: tw.initDone(p.name) });
                  } else {
                    void runWecomInit(p.name);
                  }
                }}
              >
                <KeyRound className="h-3.5 w-3.5" />
                {p.authenticated ? tw.connectProfile(p.name, p.bot_id) : tw.authProfile(p.name)}
              </Button>
            ))
          ) : (
            <Button variant="primary" size="sm" disabled={initializing} onClick={() => void runWecomInit(activeProfile)}>
              <KeyRound className="h-3.5 w-3.5" />
              {initializing ? tw.waitingScan : tw.scanInit(activeProfile)}
            </Button>
          )}
        </div>
        <div className="flex items-center gap-2.5 text-xs text-stone-500">
          {activeProfile === "default" && (
            <button type="button" disabled={initializing} onClick={() => void runWecomInit(suggestedIsolated)} className="hover:text-stone-900 hover:underline">
              {tw.newProfile(suggestedIsolated)}
            </button>
          )}
          <button
            type="button"
            onClick={() => { setManualInput(activeProfile); setShowManual((v) => !v); }}
            className="hover:text-stone-900 hover:underline"
          >
            {showManual ? tw.hideManual : tw.manualProfile}
          </button>
          <button type="button" onClick={onRefreshDiscovery} className="hover:text-stone-900 hover:underline">
            {tw.redetect}
          </button>
          {switching && (
            <button type="button" onClick={() => setSwitching(false)} className="hover:text-stone-900">
              {tw.cancel}
            </button>
          )}
        </div>
      </div>

      {initUrl && <PendingLinkBox text={tw.initPending} url={initUrl} linkLabel={tw.reopenPage} />}

      {showTerminalFallback && (
        <div className="space-y-1.5 rounded-md border border-stone-200/90 bg-stone-50/70 px-3 py-2 text-xs text-stone-600">
          <div>{tw.terminalFallback}</div>
          <div className="flex flex-wrap items-center gap-1.5 rounded border border-stone-200 bg-white px-2.5 py-1.5 font-mono text-xs text-stone-800">
            <code className="flex-1 select-all">{authCmd}</code>
            <button
              type="button"
              onClick={() => copyAuthCmd(authCmd)}
              className="inline-flex shrink-0 items-center gap-1 font-sans text-xs font-medium text-indigo-600 transition hover:text-indigo-700"
            >
              <CopyIcon copied={authCmdCopied} className="h-3 w-3" />
              <span>{authCmdCopied ? tw.copied : tw.copyCmd}</span>
            </button>
          </div>
        </div>
      )}

      {showManual && (
        <div className="flex flex-wrap items-center gap-1.5">
          <Input
            size="sm"
            value={manualInput}
            onChange={(e) => setManualInput(e.target.value)}
            placeholder={tw.manualPlaceholder}
            className="min-w-[14rem] flex-1 bg-white font-mono"
          />
          <Button
            variant="soft"
            size="xs"
            disabled={!manualInput.trim()}
            onClick={() => {
              onSelectProfile(manualInput.trim());
              setShowManual(false);
              setSwitching(false);
            }}
          >
            {tw.ok}
          </Button>
        </div>
      )}

      <StatusLine msg={statusMsg} />
    </div>
  );
}
