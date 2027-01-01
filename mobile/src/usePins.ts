import { useState, useSyncExternalStore } from "react";
import native from "../modules/zeno-link/src/ZenoLink";
import { PinStore, type PinnedMap, type PinWire } from "./logic/pinStore.ts";

const pinWire: PinWire = {
  load: () => (typeof native.getPinnedItems === "function" ? native.getPinnedItems() : {}),
  save: (entries) => {
    if (typeof native.rememberPinnedItems === "function") native.rememberPinnedItems(entries);
  },
};

export const usePinned = (store: PinStore): PinnedMap =>
  useSyncExternalStore(store.subscribe, store.current);

/** Kept above the lock, so pinned state survives lock/unlock and resets on unpair. */
export function usePinStore(): PinStore {
  const [store] = useState(() => new PinStore(pinWire));
  return store;
}
