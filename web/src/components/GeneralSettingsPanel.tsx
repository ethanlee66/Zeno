import { useEffect, useState } from "react";
import { generalSettingsTabRequest, type GeneralSettingsTab } from "../configBus";
import { useT } from "../i18n";
import type {
  OverviewStatus, ZenoDesktopInfo, ZenoDesktopSettingsPatch, ZenoUpdateState,
} from "../types";
import type { ToastFn } from "../utils/useTodoActions";
import { hasPendingUpdate } from "../utils/updatePrompt";
import type { NavView } from "./SidebarParts";
import type { GroupBy } from "./TodayCockpit";
import { GeneralAppearanceTab } from "./settings/GeneralAppearanceTab";
import { GeneralDataAboutTab } from "./settings/GeneralDataAboutTab";
import { GeneralNetworkShortcutsTab } from "./settings/GeneralNetworkShortcutsTab";
import { GeneralNotificationsTab } from "./settings/GeneralNotificationsTab";
import { SettingsTabBar } from "./settings/SettingsTabBar";
import { SegmentedControl } from "./ui";

export interface GeneralSettingsPanelProps {
  data: OverviewStatus | null;
  defaultView: NavView;
  onDefaultViewChange: (v: NavView) => void;
  groupBy: GroupBy;
  onGroupByChange: (g: GroupBy) => void;
  onResetLayout: () => void;
  desktopInfo: ZenoDesktopInfo | null;
  updateState: ZenoUpdateState | null;
  onPatchDesktop: (patch: ZenoDesktopSettingsPatch) => Promise<boolean>;
  onUpdateStateChange: (next: ZenoUpdateState) => void;
  onReload: () => void;
  onReopenWelcome: () => void;
  onToast: ToastFn;
  onDirtyChange?: (dirty: boolean) => void;
}

export function GeneralSettingsPanel({
  data, defaultView, onDefaultViewChange, groupBy, onGroupByChange, onResetLayout,
  desktopInfo, updateState, onPatchDesktop, onUpdateStateChange, onReload, onReopenWelcome, onToast, onDirtyChange,
}: GeneralSettingsPanelProps) {
  const tg = useT().settings.general;
  const [tab, setTab] = useState<GeneralSettingsTab>(() => generalSettingsTabRequest.peekPending() ?? "appearance");
  const [visited, setVisited] = useState<ReadonlySet<GeneralSettingsTab>>(() => new Set([tab]));
  if (!visited.has(tab)) {
    const next = new Set(visited);
    next.add(tab);
    setVisited(next);
  }
  const [notificationsDirty, setNotificationsDirty] = useState(false);
  const [networkDirty, setNetworkDirty] = useState(false);

  useEffect(() => {
    const pending = generalSettingsTabRequest.consumePending();
    if (pending) setTab(pending);
    return generalSettingsTabRequest.on((next) => {
      generalSettingsTabRequest.consumePending();
      setTab(next);
    });
  }, []);

  useEffect(() => {
    onDirtyChange?.(notificationsDirty || networkDirty);
  }, [notificationsDirty, networkDirty, onDirtyChange]);

  return (
    <div className="space-y-5">
      <SettingsTabBar tab={tab}>
        <SegmentedControl<GeneralSettingsTab>
          className="overflow-x-auto"
          size="md"
          value={tab}
          onChange={setTab}
          options={[
            { value: "appearance", label: tg.tabs.appearance },
            {
              value: "notifications",
              label: (
                <span className="inline-flex items-center gap-1.5">
                  {tg.tabs.notifications}
                  {notificationsDirty && <span className="h-1.5 w-1.5 rounded-full bg-brand" />}
                </span>
              ),
            },
            {
              value: "network",
              label: (
                <span className="inline-flex items-center gap-1.5">
                  {tg.tabs.network}
                  {networkDirty && <span className="h-1.5 w-1.5 rounded-full bg-brand" />}
                </span>
              ),
            },
            {
              value: "data",
              label: (
                <span className="inline-flex items-center gap-1.5">
                  {tg.tabs.data}
                  {hasPendingUpdate(updateState) && (
                    <span className="h-1.5 w-1.5 rounded-full bg-brand" />
                  )}
                </span>
              ),
            },
          ]}
        />
      </SettingsTabBar>

      <div className={tab === "appearance" ? "" : "hidden"}>
        {visited.has("appearance") && (
          <GeneralAppearanceTab
            defaultView={defaultView}
            onDefaultViewChange={onDefaultViewChange}
            groupBy={groupBy}
            onGroupByChange={onGroupByChange}
            onResetLayout={onResetLayout}
            onToast={onToast}
          />
        )}
      </div>

      <div className={tab === "notifications" ? "" : "hidden"}>
        {visited.has("notifications") && (
          <GeneralNotificationsTab
            data={data}
            desktopInfo={desktopInfo}
            onPatchDesktop={onPatchDesktop}
            onReload={onReload}
            onToast={onToast}
            onDirtyChange={setNotificationsDirty}
          />
        )}
      </div>

      <div className={tab === "network" ? "" : "hidden"}>
        {visited.has("network") && (
          <GeneralNetworkShortcutsTab
            desktopInfo={desktopInfo}
            onPatchDesktop={onPatchDesktop}
            onToast={onToast}
            onDirtyChange={setNetworkDirty}
          />
        )}
      </div>

      <div className={tab === "data" ? "" : "hidden"}>
        {visited.has("data") && (
          <GeneralDataAboutTab
            data={data}
            desktopInfo={desktopInfo}
            updateState={updateState}
            onPatchDesktop={onPatchDesktop}
            onUpdateStateChange={onUpdateStateChange}
            onReopenWelcome={onReopenWelcome}
            onToast={onToast}
          />
        )}
      </div>
    </div>
  );
}
