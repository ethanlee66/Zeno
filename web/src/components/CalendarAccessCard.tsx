import { useCallback, useEffect, useState } from "react";
import { CalendarDays, Loader2, RefreshCw } from "lucide-react";
import { fetchCalendarStatus } from "../api";
import { tr, useT } from "../i18n";
import type { CalendarPermission } from "../types";
import { errMsg } from "../utils/common";
import type { ToastFn } from "../utils/useTodoActions";
import { FieldError } from "./FormBits";
import { Badge, Button, type BadgeTone } from "./ui";

const PERMISSION_TONE: Record<CalendarPermission, BadgeTone> = {
  granted: "success", not_determined: "warn", denied: "danger", restricted: "danger", unknown: "neutral",
};

/** Status → Apple Calendar: read-only EventKit access via `zeno-calendar` (TCC prompt only in Zeno.app). */
export function CalendarAccessCard({ onToast }: { onToast: ToastFn }) {
  const tc = useT().settings.status.calendar;
  const [permission, setPermission] = useState<CalendarPermission | null>(null), [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false), [requesting, setRequesting] = useState(false);
  const bridge = typeof window !== "undefined" ? window.zenoDesktop : undefined;
  const canRequest = Boolean(bridge?.requestCalendarAccess) && bridge?.platform === "darwin";

  const refresh = useCallback(async () => {
    setLoading(true);
    try { const res = await fetchCalendarStatus(); setPermission(res.permission ?? "unknown"); setError(res.ok ? null : res.error || null); }
    catch (err) { setPermission("unknown"); setError(errMsg(err, tr().settings.status.calendar.readFailed)); }
    finally { setLoading(false); }
  }, []);
  useEffect(() => { void refresh(); }, [refresh]);

  async function requestAccess() {
    if (!bridge?.requestCalendarAccess) return;
    setRequesting(true);
    try {
      const res = await bridge.requestCalendarAccess();
      if (res.permission === "granted") onToast(tc.grantedToast);
      else if (res.error) onToast(res.error, { tone: "error" });
      else if (res.permission === "denied") onToast(tc.deniedToast, { tone: "error" });
    } catch (err) { onToast(errMsg(err, tc.requestFailed), { tone: "error" }); }
    finally { setRequesting(false); void refresh(); }
  }

  const meta = permission ? { label: tc[permission], tone: PERMISSION_TONE[permission] } : null;
  return (
    <div className="rounded-xl border border-stone-200/90 bg-white p-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <CalendarDays className="h-4 w-4 text-stone-700" /><h3 className="text-sm font-semibold text-stone-900">{tc.title}</h3>
          {meta && <Badge tone={meta.tone} className="rounded-full px-2">{meta.label}</Badge>}
        </div>
        <div className="flex items-center gap-2">
          <Button variant="ghost" size="xs" disabled={loading} onClick={() => void refresh()}>{loading ? <Loader2 className="h-3 w-3 animate-spin" /> : <RefreshCw className="h-3 w-3" />}{tc.refresh}</Button>
          {canRequest && (permission === "not_determined" || permission === "unknown") && (
            <Button variant="secondary" size="xs" disabled={requesting} onClick={() => void requestAccess()}>{requesting ? <Loader2 className="h-3 w-3 animate-spin" /> : <CalendarDays className="h-3 w-3" />}{tc.request}</Button>
          )}
        </div>
      </div>
      {permission === "denied" && (
        <p className="mt-2 text-xs leading-relaxed text-stone-500">
          {tc.deniedHint}
        </p>
      )}
      {permission === "not_determined" && (
        <p className="mt-2 text-xs leading-relaxed text-stone-500">
          {canRequest ? tc.readOnlyHint : tc.desktopHint}
        </p>
      )}
      {permission !== "granted" && <FieldError message={error} className="mt-1" />}
    </div>
  );
}
