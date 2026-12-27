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
  | "local_build"
  | "readonly_volume"
  | "unwritable_dir"
  | "external_package"
  | "unsupported_arch";

export interface ZenoUpdateState {
  status: ZenoUpdateStatus;
  currentVersion: string;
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

/** What a paired phone may do; `read` is always included. */
export type RemoteScope = "read" | "operate" | "approve";

export interface RemoteDevice {
  id: string;
  name: string;
  scopes: RemoteScope[];
  created_at: string;
  last_used_at: string;
  expired: boolean;
}

export interface RemoteConfig {
  enabled: boolean;
  port: number;
  allowed_hosts: string[];
}

export interface RemoteStatusResponse {
  ok: boolean;
  config: RemoteConfig;
  /** The stored settings are invalid, so remote access is off whatever `config.enabled` says. */
  config_error?: string;
  base_url?: string;
  apk_release_url?: string;
  listener: { listening: boolean; port: number | null; error?: string };
  devices: RemoteDevice[];
  devices_error?: string;
  pairing: { expires_in_seconds: number; scopes: RemoteScope[] } | null;
}

export interface RemotePairingResponse {
  ok: boolean;
  /** Holds the one-time secret: component state only, never logged, stored or shown as text. */
  pair_uri: string;
  base_url: string;
  expires_in_seconds: number;
  scopes: RemoteScope[];
}

export interface RemoteTailscaleResponse {
  ok: boolean;
  state: "not_installed" | "stopped" | "needs_login" | "running";
  host?: string;
  serving: boolean;
  funnel: boolean;
  serve_command: string;
}

export type RemoteTailscaleServeCode =
  | "tailscale_not_installed"
  | "tailscale_needs_login"
  | "tailscale_stopped"
  | "tailscale_serve_disabled"
  | "tailscale_permission_denied"
  | "tailscale_timeout"
  | "tailscale_serve_failed";

export interface RemoteTailscaleServeResponse {
  ok: boolean;
  code?: RemoteTailscaleServeCode | string;
  error?: string;
  action_url?: string;
  tailscale: RemoteTailscaleResponse;
}

export type RemoteCheckCode =
  | "remote_disabled"
  | "listener_not_ready"
  | "dns_failed"
  | "tls_error"
  | "serve_not_ready"
  | "host_mismatch"
  | "funnel_rejected"
  | "proxy_interference"
  | "timeout"
  | "unexpected_response";

export interface RemoteCheckResponse {
  ok: boolean;
  reachable: boolean;
  host?: string;
  via?: "direct" | "tailscale_ip";
  code?: RemoteCheckCode | string;
  error?: string;
}
