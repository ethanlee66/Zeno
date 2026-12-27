import { Check, ExternalLink, KeyRound, Lock, PlugZap, RefreshCw, SlidersHorizontal } from "lucide-react";
import { settingsSectionRequest } from "../../configBus";
import { DOM_CLS, domStyle } from "../../domains";
import { useT } from "../../i18n";
import { extractConfiguredSources, type ConfiguredSourceTarget } from "../../utils/sourceSetup";
import type { ToastFn } from "../../utils/useTodoActions";
import { SourceIcon } from "../SourceIcon";
import { ExtLink, SlackSetupSteps } from "../sources/AuthBannerBits";
import { Badge, Button, Input } from "../ui";
import { useSourceSetupCard } from "./useSourceSetupCard";

export { extractConfiguredSources, type ConfiguredSourceTarget };

export function SourceSetupCard({
  target, onToast, onSynced,
}: {
  target: ConfiguredSourceTarget;
  onToast: ToastFn;
  onSynced?: () => void;
}) {
  const t = useT().ask.sourceCard;
  const tk = useT().settings.domains.auth;
  const {
    loaded, missing, savedCfg, setupUrl, discovery, domInfo, kindLabel, enabled, isReady,
    keychainService, mailAccounts, verifiedAccts, secretInputs, setSecretInput, busyAction,
    statusLine, authUrl, deviceFlow, runTest, saveSecretAndTest, importGh,
    importGit, startGithubDevice, startCliOauth, syncNow,
  } = useSourceSetupCard({ target, onToast, onSynced });

  if (!loaded || missing) return null;

  const needsTokenInput = enabled && !isReady && (
    target.kind === "github" || target.kind === "gitlab" || target.kind === "cnb" || target.kind === "dingtalk" || target.kind === "slack"
    || (target.kind === "wecom" && savedCfg?.stream_enabled === true)
  );

  return (
    <div className="space-y-2.5 rounded-xl border border-stone-200/90 bg-white px-3.5 py-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex min-w-0 items-center gap-2">
          <SourceIcon source={target.kind} size={16} />
          <span className="text-sm font-semibold text-stone-900">{kindLabel}</span>
          {domInfo && (
            <span className={`inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-2xs font-medium ${DOM_CLS.chip}`} style={domStyle(domInfo.color)}>
              <span className={`size-1.5 rounded-full ${DOM_CLS.dot}`} />{domInfo.short_label}
            </span>
          )}
          <Badge tone={!enabled ? "neutral" : isReady ? "success" : "warn"}>
            {!enabled ? t.disabledBadge : isReady ? t.readyBadge : t.pendingBadge}
          </Badge>
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          {enabled && target.kind !== "mail" && (
            <Button variant="secondary" size="xs" loading={busyAction === "test"} onClick={() => void runTest()}>
              <PlugZap className="h-3 w-3" />{t.testBtn}
            </Button>
          )}
          {enabled && isReady && (
            <Button variant="soft" size="xs" loading={busyAction === "sync"} onClick={() => void syncNow()}>
              <RefreshCw className="h-3 w-3" />{busyAction === "sync" ? t.syncing : t.syncBtn}
            </Button>
          )}
          <Button variant="ghost" size="xs" onClick={() => settingsSectionRequest.emit("sources")}>
            <SlidersHorizontal className="h-3 w-3" />{t.openSettings}
          </Button>
        </div>
      </div>

      {/* Feishu / WeCom QR OAuth helpers */}
      {enabled && !isReady && (target.kind === "feishu" || (target.kind === "wecom" && savedCfg?.stream_enabled !== true)) && (
        <div className="flex flex-wrap items-center gap-2 border-t border-stone-100 pt-2.5">
          <Button
            variant="primary"
            size="xs"
            loading={busyAction === "oauth"}
            onClick={() => void startCliOauth(target.kind as "feishu" | "wecom")}
          >
            {target.kind === "feishu" ? t.feishuAuth : t.wecomAuth}
          </Button>
          {authUrl && (
            <a
              href={authUrl}
              target="_blank"
              rel="noopener noreferrer"
              className="inline-flex items-center gap-1 text-xs font-medium text-brand underline underline-offset-2"
            >
              <span>{t.openBrowser}</span>
              <ExternalLink className="h-3 w-3" aria-hidden="true" />
            </a>
          )}
          {authUrl && <span className="text-xs text-stone-500">{t.waitingAuth}</span>}
        </div>
      )}

      {/* GitHub / Git quick credential imports */}
      {enabled && !isReady && (target.kind === "github" || target.kind === "cnb" || target.kind === "gitlab") && (
        <div className="flex flex-wrap items-center gap-1.5 border-t border-stone-100 pt-2.5">
          {target.kind === "github" && discovery?.gh?.authenticated && (
            <Button variant="secondary" size="xs" loading={busyAction === "gh"} onClick={() => void importGh()}>
              <Check className="h-3 w-3" />{t.importGh}
            </Button>
          )}
          {target.kind === "github" && discovery?.github_device_flow_ready && (
            <Button variant="secondary" size="xs" loading={busyAction === "device"} onClick={() => void startGithubDevice()}>
              {t.deviceFlow}
            </Button>
          )}
          {((target.kind === "github" && discovery?.git_credentials?.github)
            || (target.kind === "cnb" && discovery?.git_credentials?.cnb)
            || target.kind === "gitlab") && (
            <Button variant="secondary" size="xs" loading={busyAction === "git"} onClick={() => void importGit()}>
              {t.importGit}
            </Button>
          )}
        </div>
      )}

      {deviceFlow && (
        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-stone-100 pt-2 text-xs text-stone-700">
          <span className="font-mono font-medium">{t.deviceCodeHint(deviceFlow.user_code)}</span>
          <a
            href={deviceFlow.verification_uri}
            target="_blank"
            rel="noopener noreferrer"
            className="inline-flex items-center gap-1 font-medium text-brand underline underline-offset-2"
          >
            <span>{t.openBrowser}</span>
            <ExternalLink className="h-3 w-3" aria-hidden="true" />
          </a>
        </div>
      )}

      {/* Direct Keychain secret input (single token/secret collectors) */}
      {needsTokenInput && keychainService && (
        <div className="space-y-1.5 border-t border-stone-100 pt-2.5">
          {target.kind === "slack" && (
            <>
              <SlackSetupSteps />
              {setupUrl && <div className="text-xs"><ExtLink href={setupUrl} label={tk.slackCreateApp} /></div>}
            </>
          )}
          <div className="flex flex-wrap items-center gap-2">
            <Input
              size="sm"
              type="password"
              leftIcon={<KeyRound className="h-3.5 w-3.5" />}
              value={secretInputs.main ?? ""}
              onChange={(e) => setSecretInput("main", e.target.value)}
              placeholder={target.kind === "slack" ? "User OAuth Token (xoxp-…)" : t.secretPlaceholder(kindLabel)}
              wrapperClassName="min-w-[200px] flex-1"
              className="font-mono"
            />
            <Button
              variant="primary"
              size="sm"
              loading={busyAction === "save:main"}
              disabled={!(secretInputs.main ?? "").trim()}
              onClick={() => void saveSecretAndTest(keychainService, "main")}
            >
              {t.saveAndTest}
            </Button>
          </div>
          <div className="flex items-center gap-1 text-xs text-stone-400">
            <Lock className="h-3 w-3 shrink-0" aria-hidden="true" />
            <span>{t.vaultHint}</span>
          </div>
        </div>
      )}

      {/* Per-account Mail Keychain password / app-password inputs */}
      {enabled && target.kind === "mail" && mailAccounts.length > 0 && (
        <div className="space-y-2 border-t border-stone-100 pt-2.5">
          {mailAccounts.map((acct) => {
            const acctReady = Boolean(discovery?.keychain?.[acct.keychain_service] || verifiedAccts[acct.id]);
            const val = secretInputs[acct.id] ?? "";
            return (
              <div key={acct.id} className="space-y-1.5">
                <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                  <span className="font-medium text-stone-700">{acct.label} · <span className="font-mono text-stone-500">{acct.username}</span></span>
                  <Button variant="secondary" size="xs" loading={busyAction === `test:${acct.id}`} onClick={() => void runTest(acct.id)}>
                    <PlugZap className="h-3 w-3" />{t.testBtn}
                  </Button>
                </div>
                {!acctReady && (
                  <div className="flex flex-wrap items-center gap-2">
                    <Input
                      size="sm"
                      type="password"
                      leftIcon={<KeyRound className="h-3.5 w-3.5" />}
                      value={val}
                      onChange={(e) => setSecretInput(acct.id, e.target.value)}
                      placeholder={t.mailSecretPlaceholder(acct.username || acct.label)}
                      wrapperClassName="min-w-[200px] flex-1"
                      className="font-mono"
                    />
                    <Button
                      variant="primary"
                      size="sm"
                      loading={busyAction === `save:${acct.id}`}
                      disabled={!val.trim()}
                      onClick={() => void saveSecretAndTest(acct.keychain_service, acct.id, acct.id)}
                    >
                      {t.saveAndTest}
                    </Button>
                  </div>
                )}
              </div>
            );
          })}
          {!isReady && (
            <div className="flex items-center gap-1 text-xs text-stone-400">
              <Lock className="h-3 w-3 shrink-0" aria-hidden="true" />
              <span>{t.vaultHint}</span>
            </div>
          )}
        </div>
      )}

      {statusLine && (
        <div role="status" className={`text-xs ${statusLine.ok ? "text-emerald-700" : "text-rose-600"}`}>
          {statusLine.text}
        </div>
      )}
    </div>
  );
}
