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
    /** The proxy in use right now; null: direct. */
    proxy?: { source: "env" | "config" | "system"; url: string; reachable: boolean } | null;
    /** Whether `config.http_proxy` can be reached; null when it is empty. */
    proxy_reachable: boolean | null;
    system_proxy?: string | null;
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
  /** Set when the last check, download or install failed, whatever the status is. */
  error: string | null;
  /** A newer version is known and the owner has not skipped it. */
  pending: boolean;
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

/** Direct connections in the same network. `host`: the address for the pairing code; empty: chosen automatically. */
export interface RemoteLanConfig { enabled: boolean; port: number; host: string }

/** Access over a public address. `provider`: who ends TLS in front of this computer. */
export interface RemoteTunnelConfig { enabled: boolean; provider: "cloudflare" | "self_hosted_proxy"; port: number; host: string }

export interface RemoteListenerStatus { listening: boolean; port: number | null; error?: string }

export interface RemoteLanStatus extends RemoteListenerStatus {
  /** What the pairing code will say; null while there is none, or the chosen one is gone. */
  address: string | null;
  candidates: { ip: string; interface: string; is_virtual: boolean }[];
  /** Null before the first start; missing when the stored key cannot be used. */
  fingerprint?: string | null;
}

export interface RemoteConfig {
  enabled: boolean;
  port: number;
  allowed_hosts: string[];
  lan: RemoteLanConfig;
  tunnel: RemoteTunnelConfig;
}

export interface RemoteStatusResponse {
  ok: boolean;
  config: RemoteConfig;
  /** The stored settings are invalid, so remote access is off whatever `config.enabled` says. */
  config_error?: string;
  base_url?: string;
  apk_release_url?: string;
  listener: RemoteListenerStatus;
  lan: RemoteLanStatus;
  tunnel: RemoteListenerStatus;
  devices: RemoteDevice[];
  devices_error?: string;
  pairing: { expires_in_seconds: number; scopes: RemoteScope[] } | null;
}

export interface RemotePairingResponse {
  ok: boolean;
  /** Holds the one-time secret: component state only, never logged, stored or shown as text. */
  pair_uri: string;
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

export interface RemoteTailscaleServeResponse {
  ok: boolean;
  error?: string;
  /** The Tailscale page where the owner has to allow forwarding first. */
  action_url?: string;
  tailscale: RemoteTailscaleResponse;
}

/** The way in from outside that is checked. */
export type RemoteCheckChannel = "remote" | "tunnel";

export interface RemoteCheckResponse { ok: boolean; error?: string }
