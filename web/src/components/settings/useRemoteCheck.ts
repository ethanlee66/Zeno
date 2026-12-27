import { useState } from "react";
import { checkRemoteConnectivity } from "../../api";
import { useT } from "../../i18n";
import type { RemoteCheckChannel, RemoteCheckResponse } from "../../types";
import { errMsg } from "../../utils/common";
import { usePolling } from "../../utils/usePolling";

/** `result`: null while there is none. `again` drops it, so the check runs once more. */
export interface RemoteCheck { result: RemoteCheckResponse | null; again: () => void }

/**
 * Checks once whether phones get in from outside, as soon as it is `ready`. The answer counts only for the settings it was
 * made with (`key`) and until the page is left (`active`).
 */
export function useRemoteCheck({ channel, key, active, ready }: { channel: RemoteCheckChannel; key: string; active: boolean; ready: boolean }): RemoteCheck {
  const failed = useT().settings.remote.check.failed;
  const [checked, setChecked] = useState<{ key: string; result: RemoteCheckResponse } | null>(null);
  if (checked && !active) setChecked(null);
  const result = checked?.key === key ? checked.result : null;
  usePolling(async (signal) => {
    let next: RemoteCheckResponse;
    try { next = await checkRemoteConnectivity(channel, signal); } catch (err) { next = { ok: false, error: errMsg(err, failed) }; }
    if (!signal.aborted) setChecked({ key, result: next });
  }, ready && !result ? "once" : null, key);
  return { result, again: () => setChecked(null) };
}
