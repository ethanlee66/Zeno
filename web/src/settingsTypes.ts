export type ReminderMinLevel = "all" | "high" | "overdue";

export interface QuietHoursConfig {
  enabled: boolean;
  start: string;
  end: string;
}

export interface SchedulesConfig {
  reminders: {
    enabled: boolean;
    interval_minutes: number;
    min_level?: ReminderMinLevel;
    quiet_hours?: QuietHoursConfig;
  };
}

export interface RuntimeSettingsConfig {
  http_proxy: string;
  home_timezone: string;
  display_timezone: string;
  extra_path: string[];
}

export interface RuntimeSettingsResponse {
  ok: boolean;
  config: RuntimeSettingsConfig;
  effective: {
    home_offset: string;
    display_offset: string;
    proxy_reachable: boolean | null;
  };
}

export type ZenoUpdateStatus =
  | "idle"
  | "checking"
  | "available"
  | "up_to_date"
  | "downloading"
  | "downloaded"
  | "installing"
  | "error";

export type ZenoUpdateDisabledReason =
  | "dev_mode"
  | "private_build"
  | "readonly_volume"
  | "unwritable_dir"
  | "external_package"
  | "unsupported_arch";

export interface ZenoUpdateState {
  status: ZenoUpdateStatus;
  currentVersion: string;
  edition: "public" | "private";
  autoCheck: boolean;
  latestVersion: string | null;
  releaseTag: string | null;
  releaseUrl: string | null;
  releaseNotes: string | null;
  publishedAt: string | null;
  assetName: string | null;
  assetSize: number | null;
  downloadedBytes: number;
  totalBytes: number;
  lastCheckedAt: string | null;
  installSupported: boolean;
  installDisabledReason: ZenoUpdateDisabledReason | null;
  error: string | null;
}

export interface SettingsInfoResponse {
  ok: boolean;
  version: string;
  edition?: "public" | "private";
  platform: string;
  arch: string;
  data_root: string;
  demo: boolean;
  locale: string;
  domains_count: number;
  todos_open: number;
  todos_done: number;
}

export interface SettingsExportResponse {
  ok: boolean;
  exported_at: string;
  version: string;
  todos: Array<{ domain: string; label: string; markdown: string }>;
  memory: {
    global: Record<string, string>;
    domains: Array<{ domain: string; label: string; markdown: string }>;
  };
  markdown: string;
}
