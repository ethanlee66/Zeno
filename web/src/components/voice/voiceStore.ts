import { useSyncExternalStore } from "react";
import { readJsonStorage, writeJsonStorage } from "../../utils/common";
import { fetchVoiceStatus, type VoiceStatusResponse } from "./voiceApi";

const AUTO_SEND_KEY = "zeno.ask.voiceAutoSend";

export interface VoiceStoreState {
  /** Null until the first answer. */
  status: VoiceStatusResponse | null;
  autoSend: boolean;
}

let state: VoiceStoreState = {
  status: null,
  autoSend: readJsonStorage<boolean>(AUTO_SEND_KEY, false),
};

const listeners = new Set<() => void>();
let statusInflight: Promise<VoiceStatusResponse | null> | null = null;

function emit() {
  for (const fn of listeners) fn();
}

function patchState(patch: Partial<VoiceStoreState>) {
  state = { ...state, ...patch };
  emit();
}

/** Whoever shows dictation asks whether there is any; after a "no" the next one asks again, as an engine may have been
 *  installed since. */
function subscribe(fn: () => void): () => void {
  listeners.add(fn);
  if (!isDictationOffered(state.status)) void ensureVoiceStatus(true);
  return () => {
    listeners.delete(fn);
  };
}

function getSnapshot(): VoiceStoreState {
  return state;
}

export function useVoiceStore(): VoiceStoreState {
  return useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
}

export function getVoiceState(): VoiceStoreState {
  return state;
}

/** Whether to show dictation at all. An engine that is there but cannot be used stays visible with its reason; without any
 *  engine, in demo mode and until the status is known there is nothing to show. */
export function isDictationOffered(status: VoiceStatusResponse | null): boolean {
  if (!status || status.demo) return false;
  return status.stt.available || status.stt.reason_code !== "cli_not_found";
}

export function useDictationOffered(): boolean {
  return isDictationOffered(useVoiceStore().status);
}

export function ensureVoiceStatus(force = false): Promise<VoiceStatusResponse | null> {
  if (!force && state.status) return Promise.resolve(state.status);
  if (statusInflight) return statusInflight;
  const req = fetchVoiceStatus()
    .then((res) => {
      patchState({ status: res });
      return res;
    })
    .catch(() => state.status)
    .finally(() => {
      if (statusInflight === req) statusInflight = null;
    });
  statusInflight = req;
  return req;
}

export function toggleVoiceAutoSend(): boolean {
  const next = !state.autoSend;
  writeJsonStorage(AUTO_SEND_KEY, next);
  patchState({ autoSend: next });
  return next;
}
