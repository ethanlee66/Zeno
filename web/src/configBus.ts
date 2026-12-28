import type { SettingsSection } from "./components/SettingsModal";

/**
 * Tiny in-page event bus for jumping into the settings modal from elsewhere in the console:
 * - settingsSectionRequest: open the settings modal on a section (App listens).
 */

type Listener<T> = (value: T) => void;

function channel<T>() {
  const listeners = new Set<Listener<T>>();
  return {
    emit(value: T) {
      for (const l of Array.from(listeners)) l(value);
    },
    on(l: Listener<T>): () => void {
      listeners.add(l);
      return () => {
        listeners.delete(l);
      };
    },
  };
}

export const settingsSectionRequest = channel<SettingsSection>();

export type GeneralSettingsTab = "appearance" | "notifications" | "network" | "data";
const generalTabChannel = channel<GeneralSettingsTab>();
let pendingGeneralTab: GeneralSettingsTab | null = null;
export const generalSettingsTabRequest = {
  emit(tab: GeneralSettingsTab) {
    pendingGeneralTab = tab;
    generalTabChannel.emit(tab);
  },
  on: generalTabChannel.on,
  peekPending(): GeneralSettingsTab | null {
    return pendingGeneralTab;
  },
  consumePending(): GeneralSettingsTab | null {
    const t = pendingGeneralTab;
    pendingGeneralTab = null;
    return t;
  },
};

export type BrainConfigChangeSource = "settings" | "ask";

/** Fired after POST /api/brain succeeds so BrainConfigPanel and Ask Zeno stay in sync. */
export const brainConfigChanged = channel<BrainConfigChangeSource>();

export type DomainsConfigChangeSource = "settings" | "ask";

/** Fired when domains or collector configs change (either in Settings or via conversational setup tools). */
export const domainsConfigChanged = channel<DomainsConfigChangeSource>();

/** Fired to switch to Ask Zeno for conversational domain & source setup (optional starter prompt). */
export const conversationalSetupRequest = channel<string | undefined>();

export type ZenoReactionKind = "wink" | "happy_orbit" | "curious";

/** Fired on user accomplishments (closing high-priority todos, inbox zero, approvals) so Zeno's mascot reacts. */
export const zenoReaction = channel<ZenoReactionKind>();
