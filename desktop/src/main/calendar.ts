import { execFile } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { t, type Locale } from "./i18n";

export type CalendarPermission = "granted" | "denied" | "not_determined" | "restricted" | "unknown";
export interface CalendarHelperResult { ok: boolean; permission: CalendarPermission; error?: string }

const KNOWN_PERMISSIONS: readonly string[] = ["granted", "denied", "not_determined", "restricted"];

export const calendarHelperPath = (codeDir: string): string => {
  const bundled = path.join(codeDir, "bin", "zeno-calendar");
  return fs.existsSync(bundled) ? bundled : path.join(codeDir, "desktop", "native", "bin", "zeno-calendar");
};

export function parseCalendarHelperOutput(stdout: string, locale: Locale = "zh-CN"): CalendarHelperResult {
  const line = stdout.trim().split(/\r?\n/).filter(Boolean).pop() || "";
  try {
    const parsed = JSON.parse(line) as Record<string, unknown>;
    const raw = typeof parsed.permission === "string" ? parsed.permission : "";
    const permission: CalendarPermission = KNOWN_PERMISSIONS.includes(raw) ? (raw as CalendarPermission) : "unknown";
    const result: CalendarHelperResult = { ok: parsed.ok === true, permission };
    if (typeof parsed.error === "string" && parsed.error) result.error = parsed.error;
    return result;
  } catch {
    return { ok: false, permission: "unknown", error: t(locale, "calendar.parse_error") };
  }
}

export function requestCalendarAccess(codeDir: string, timeoutMs = 310_000, locale: Locale = "zh-CN"): Promise<CalendarHelperResult> {
  if (process.platform !== "darwin") return Promise.resolve({ ok: false, permission: "unknown", error: t(locale, "calendar.macos_only") });
  const helper = calendarHelperPath(codeDir);
  if (!fs.existsSync(helper)) {
    return Promise.resolve({ ok: false, permission: "unknown", error: t(locale, "calendar.missing_helper") });
  }
  return new Promise((resolve) => {
    execFile(helper, ["request"], { timeout: timeoutMs, encoding: "utf-8" }, (err, stdout) => {
      resolve(stdout?.trim() ? parseCalendarHelperOutput(stdout, locale) : { ok: false, permission: "unknown", error: err ? err.message : t(locale, "calendar.no_output") });
    });
  });
}
