import { AlertCircle, ArrowUpCircle, Check } from "lucide-react";
import { useT } from "../../i18n";
import type { ZenoDesktopInfo, ZenoDesktopSettingsPatch, ZenoUpdateState } from "../../types";
import { Badge, Button, Switch } from "../ui";
import { SettingRow, SettingSection } from "./SettingRow";

function formatCheckTimestamp(iso: string | null): string | null {
  if (!iso) return null;
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return null;
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

export interface DesktopUpdateSectionProps {
  desktopInfo: ZenoDesktopInfo;
  updateState: ZenoUpdateState | null;
  onPatchDesktop: (patch: ZenoDesktopSettingsPatch) => Promise<boolean>;
}

/** Version, status and the auto-check switch; downloading and installing happen in the update window. */
export function DesktopUpdateSection({ desktopInfo, updateState, onPatchDesktop }: DesktopUpdateSectionProps) {
  const td = useT().settings.general.data;
  const openUpdateWindow = window.zenoDesktop?.openUpdateWindow;
  if (!openUpdateWindow) return null;

  const status = updateState?.status ?? "idle";
  const latestVersion = updateState?.latestVersion ?? null;
  const isReady = status === "downloaded" || status === "installing";
  const hasNewer = isReady || status === "available" || status === "downloading";
  const checkedClock = formatCheckTimestamp(updateState?.lastCheckedAt ?? null);

  return (
    <SettingSection
      icon={<ArrowUpCircle className="h-4 w-4" />}
      title={td.updatesTitle}
      subtitle={td.updatesSubtitle}
      action={(
        <Button variant="secondary" size="sm" onClick={() => void openUpdateWindow().catch(() => {})}>
          {hasNewer ? td.viewUpdate : td.checkNow}
        </Button>
      )}
    >
      <div className="divide-y divide-border-subtle rounded-xl border border-border-default bg-white px-4 py-1">
        <div className="space-y-1 py-3">
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-sm font-medium text-stone-900">{td.currentVersionLabel}</span>
            <span className="font-mono text-xs font-medium text-stone-700">v{updateState?.currentVersion || desktopInfo.version}</span>
            {status === "up_to_date" && (
              <Badge tone="success" className="rounded-full px-2">
                <Check className="h-3 w-3" aria-hidden="true" />
                {td.statusUpToDate}
              </Badge>
            )}
            {hasNewer && latestVersion && (
              <Badge tone={isReady ? "success" : "warn"} className="rounded-full px-2">
                {isReady && <Check className="h-3 w-3" aria-hidden="true" />}
                {isReady ? td.statusDownloaded(latestVersion) : td.statusAvailable(latestVersion)}
              </Badge>
            )}
            {status === "error" && (
              <Badge tone="danger" className="rounded-full px-2">
                <AlertCircle className="h-3 w-3" aria-hidden="true" />
                {td.statusError}
              </Badge>
            )}
          </div>
          {checkedClock && <p className="text-xs tabular-nums text-stone-500">{td.lastChecked(checkedClock)}</p>}
        </div>

        <SettingRow label={td.autoCheckLabel} hint={td.autoCheckHint}>
          <Switch
            checked={updateState?.autoCheck ?? desktopInfo.autoCheckUpdates ?? true}
            aria-label={td.autoCheckLabel}
            onCheckedChange={(checked) => void onPatchDesktop({ autoCheckUpdates: checked })}
          />
        </SettingRow>
      </div>
    </SettingSection>
  );
}
