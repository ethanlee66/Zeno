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

export interface SettingsInfoResponse {
  ok: boolean;
  version: string;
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
