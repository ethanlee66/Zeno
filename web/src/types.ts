import type { CrewChildMember, CrewMemberRef, CrewOfTopic } from "./crewTypes";
import type { SchedulesConfig } from "./settingsTypes";

export type DomainId = string;
export type DomainScope = "all" | DomainId;

export interface DomainCollector { type: string; source_key: string; account?: string | null; label?: string; }
export interface DomainInfo {
  id: DomainId; label: string; short_label: string; brief_tag: string; aliases: string[];
  color: string; work: boolean; is_default: boolean;
  description: string; collectors: DomainCollector[];
}
export interface DomainsResponse { ok: boolean; default: DomainId; collector_labels: Record<string, string>; domains: DomainInfo[]; error?: string; }

export interface TodoItem {
  id: string; version: string; domain: DomainId; line: number; end_line?: number;
  section: string; section_key: "triage" | "active" | "later" | "done" | null;
  done: boolean; rejected: boolean; priority: string; is_new: boolean; text: string; raw: string;
  due: string | null; due_has_time: boolean; snooze: string | null; snoozed: boolean; overdue: boolean;
  source_ids: string[]; children?: string[]; details: string[];
  /** `#tag` labels parsed from the task line (omitted when none). */
  tags?: string[];
  /** `text` without its tags (backend `display_untagged`, same grammar as `tags`); omitted when equal to `text`. */
  text_untagged?: string;
}
export interface TodoWriteResult { ok: boolean; todo: TodoItem | null; version: string; done?: boolean; line?: number; error?: string; code?: string; }
export interface TodoConflictBody { ok: false; code: "conflict"; error: string; version: string; todos?: TodoItem[]; }

export interface DaemonInfo { key: string; label: string; title: string; loaded: boolean; running: boolean; pid: string | null; last_exit: string | null; managed_by?: string; }
export interface FeishuStreamSpec { enabled: boolean; domain: string; profile: string; event_key: string; as: string; note?: string; }
export interface HealthAlert { key: string; level: "warn" | "error"; message: string; since?: string; kind?: string; }

export type BrainMode = "local_cli" | "webhook" | "disabled";
export type BrainProviderId = "claude" | "codex" | "agy" | "opencode" | "custom";
export type ChatPermissionMode = "sandbox" | "review" | "full_access";
export type FastBrainProviderId = "openai_compatible" | "anthropic" | "gemini" | "ollama";

interface FastBrainBase { enabled: boolean; provider: FastBrainProviderId; base_url: string; model: string; fallback_on_deep_failure: boolean; allow_oneshot_fallback?: boolean; }
export interface FastBrainConfig extends FastBrainBase { keychain_service: string; env_var: string; timeout_seconds: number; }
export interface BrainCustomConfig { binary: string; args: string[]; prompt_via: "stdin" | "arg"; }
export interface BrainWebhookConfig { keychain_service: string; env_var: string; }

interface BrainCore {
  mode: BrainMode; provider: BrainProviderId; model: string; effort: string;
  chat_permission_mode: ChatPermissionMode;
  timeout_seconds: number; coalesce_window_seconds: number;
}
export interface BrainConfig extends BrainCore {
  binary: string; extra_args: string[]; custom: BrainCustomConfig; webhook: BrainWebhookConfig; fast_brain?: FastBrainConfig;
}
export interface BrainProviderInfo {
  id: BrainProviderId; label: string; description: string; default_binary: string; installed: boolean;
  binary_path: string; version: string; models: string[]; efforts: string[]; supports_mcp_auto: boolean; note: string;
  model_labels?: Record<string, string>;
  model_efforts?: Record<string, string[]>;
}
/** An engine Zeno can download and sign in to by itself (`/api/brain/connect`). `signed_in` is null while unknown. */
export interface EngineConnection {
  id: "claude" | "codex" | "agy"; installed: boolean; signed_in: boolean | null;
  running: "installing" | "signing_in" | null; failed: { phase: "installing" | "signing_in"; detail: string } | null;
  auth_url?: string;
}
export interface BrainRunRecord {
  at: string; event_id?: string; mode: string; provider: string; model?: string; effort?: string;
  domain: string; source: string; ok: boolean; exit_code?: number; duration_seconds?: number;
  num_turns?: number | null; cost_usd?: number | null; summary?: string; error?: string | null;
}
export interface BrainRunningStatus {
  running: boolean; pid?: number; mode?: string; provider?: string; model?: string;
  effort?: string; domain?: string; source?: string; event_id?: string; started_at?: string;
}
export interface BrainSettingsResponse {
  ok: boolean; source: string; version: string; config: BrainConfig; providers: BrainProviderInfo[];
  running: BrainRunningStatus; recent_runs: BrainRunRecord[]; fast_key_configured?: boolean;
  schema: {
    modes: { id: BrainMode; label: string; hint: string }[];
    chat_permission_modes?: { id: ChatPermissionMode; label: string; hint: string }[];
    efforts: { id: string; label: string }[];
    fast_providers?: { id: FastBrainProviderId; label: string; default_base_url: string; default_model: string }[];
  };
}
export interface BrainTestResponse {
  ok: boolean; mode: string; provider?: string; model?: string; duration_seconds?: number; exit_code?: number;
  num_turns?: number | null; cost_usd?: number | null; summary?: string; message?: string; error?: string | null; command_preview?: string;
}

interface HealthEngineState { mode?: string; provider?: string; label?: string; last_ok_at?: string | null; last_error?: string | null; last_error_at?: string | null; consecutive_failures?: number; }
export interface ZenoHealth {
  brain?: HealthEngineState | null; webhook?: HealthEngineState | null;
  alerts: HealthAlert[];
}

export interface MergeHintCommit {
  repo: string; sha: string; subject: string; merged: boolean; via: "ref" | "session" | string; target?: string;
  merged_at?: string; merge_sha?: string; merge_subject?: string; squash?: boolean;
}
/** Local merge watch: commits linked to an open 进行中 todo and whether they reached the default branch. */
export interface MergeHint {
  todo_id: string; title: string; merged_count: number; total_count: number; all_merged: boolean;
  target: string; repos: string[]; commits: MergeHintCommit[]; checked_at: string; unresolved?: number;
}

export interface TodoWorkbenchSummary {
  open_draft_count: number; draft_id?: string; draft_to?: string; draft_channel?: DraftChannel; draft_updated_at?: string;
  proposal_id?: string; proposal_status?: string; runner_id?: string | null; session_id?: string | null; session_status?: string | null; finished_at?: string | null;
  has_attachments?: boolean;
  /** Changes with the to-do's card (`TodoCard`); absent without one. */
  card_rev?: number;
}

/** `GET /api/overview`: the to-dos and what is shown on them. */
export interface OverviewResponse {
  todo_versions?: Record<DomainId, string>; todos: Record<DomainId, TodoItem[]>;
  merge_hints?: Record<DomainId, Record<string, MergeHint>>;
  todo_workbenches?: Record<DomainId, Record<string, TodoWorkbenchSummary>>;
}
/** `GET /api/overview/status`: services, health, sync and schedules. */
export interface OverviewStatus {
  // `demo`: served from the demo root (`zeno-server --demo`).
  demo: boolean; health?: ZenoHealth | null;
  brain?: { label: string; ready: boolean; running: BrainRunningStatus };
  sync_status: { last_sync_at?: string | null };
  event_state: {
    last_catchup_at?: string; last_catchup_result?: string;
    last_prescreen_at?: string; last_prescreen_result?: string; last_reminders_at?: string;
    last_housekeeping_at?: string;
  };
  schedules?: SchedulesConfig;
  events_config: {
    scheduled_task_id?: string; coalesce_window_seconds?: number;
    catchup: { schedule?: string; include_cnb_fallback?: boolean };
    triage_prescreen?: { enabled?: boolean; interval_minutes?: number; active_hours?: number[]; filehelper_todo_trigger?: boolean; self_aliases?: string[] };
    schedules?: SchedulesConfig; feishu_streams: FeishuStreamSpec[];
  };
  daemons: DaemonInfo[];
  /** Per workspace, then per account. */
  mail_accounts?: Record<DomainId, Record<string, MailAccountStatus>>;
}

/** Per-account mail sync status (`GET /api/sources/mail/status`, overview status `mail_accounts`). */
export interface MailAccountStatus {
  label: string; source_key: string; enabled?: boolean; synced_at?: string | null; api_status?: string | null; last_ok_at?: string | null;
  stale?: boolean | null; messages_count?: number | null; bulk_count?: number | null; new_count?: number | null;
  folders?: Array<{ name: string; is_sent: boolean }> | null; errors?: string[] | null; warnings?: string[] | null; keychain_configured?: boolean | null;
}
export interface ContextMessage { id: string; timestamp: string; chat_name: string; chat_type: string; sender: string; direction: "in" | "out" | string; content: string; }
export interface MessageContextResponse { ok: boolean; domain: DomainId; message: ContextMessage; before: ContextMessage[]; after: ContextMessage[]; code?: string; error?: string; }

export interface RulesPolicy {
  deny_chats: string[]; mention_only_chats: string[]; allow_chats: string[];
  redaction_mode: "none" | "standard" | "strict";
  ignore_official_accounts: boolean; ignore_filehelper: boolean; ignore_system_messages: boolean;
}
export interface BucketRule { domain: string; chat_keywords: string[]; content_keywords?: string[]; scoped_rules?: { chat_keywords: string[]; content_keywords: string[] }[]; }
export interface BucketsConfig { default_bucket: string; buckets: Record<string, BucketRule>; }
export interface RecentChat { chat_name: string; chat_type: string; last_at: string | null; denied: boolean; mention_only: boolean; bucket: string | null; domain: string | null; }
/** Collector plugin outcome of the last sync; `state` is null until the first sync with the plugin on. */
export interface WechatPluginSync { enabled: boolean; state: string | null; message?: string | null; }
export interface WechatChat { chat_name: string; chat_type: string; last_at: string | null; }
/** Every known WeChat chat, newest first; `source` is null when nothing supplies a list. */
export interface WechatChatsResponse { ok: boolean; chats: WechatChat[]; source: "plugin" | null; plugin?: WechatPluginSync; error?: string; }
export interface RulesResponse { ok: boolean; policy: RulesPolicy; buckets: BucketsConfig; buckets_version: string; recent_chats: RecentChat[]; plugin?: WechatPluginSync; error?: string; }
export interface ClassifyResult {
  ok: boolean; bucket: string | null; domain: DomainId | null; matched_keyword: string | null;
  ignored: boolean; denied: boolean; mention_only: boolean;
  also_matched?: { bucket: string; domain: DomainId | string; matched_keyword: string }[]; error?: string;
}

// 域与数据源 (GET/POST /api/config) + Shared WeChat channel parameters
export interface DomainConfig {
  id: DomainId; label: string; short_label: string; brief_tag: string; aliases: string[];
  color: string; inbox_dir: string; work: boolean;
  is_default: boolean; description: string;
  /** Runs bound to this domain may read the system calendar; when no domain sets it, only the default domain may. */
  calendar?: boolean;
  /** Requirement for messages drafted from this workspace; absent when not set. */
  reply_style?: string; [extra: string]: unknown;
}
// `object_list` (e.g. mail accounts) carries nested `item_fields` for structured list editors.
export type CollectorFieldType = "bool" | "int" | "string" | "string_list" | "object_list";
/** Field visibility condition: every listed sibling key must hold one of the values (missing → the sibling's default). */
export type CollectorShowIf = Record<string, Array<string | number | boolean>>;
export interface CollectorFieldOption { value: string; label: string; hint?: string; disabled?: boolean; show_if?: CollectorShowIf; }
export interface CollectorField {
  key: string; type: CollectorFieldType; label: string; required?: boolean; placeholder?: string; help?: string; default?: unknown;
  advanced?: boolean; section?: "scope"; options?: CollectorFieldOption[]; show_if?: CollectorShowIf; pattern?: string;
  /** object_list: identity key, display-name key, noun for buttons, and nested fields. */
  item_key?: string; item_label?: string; item_noun?: string; item_fields?: CollectorField[];
}
/** `setup_url`: page where the credential for this kind is created (Slack: a prefilled app). */
export interface CollectorSchemaEntry { label: string; setup_url?: string; fields: CollectorField[]; }
export interface DomainUsage { todo_items: number; todo_open: number; buckets: string[]; recent_messages: number; spellings_in_use: string[]; }
export interface ConfigVersions { domains: string; sources: string; buckets: string; policy: string; repos: string; }
/** One source connection (sources.json v2 `connections[]`); `config` carries no `enabled` and secrets come back masked. */
export interface ConnectionInfo {
  id: string; kind: string; label: string; enabled: boolean; workspace: DomainId; primary: boolean;
  config: Record<string, unknown>; source_key?: string; out_rel?: string;
}
/** POST `/api/config` `connections[]` entry: omitted `id` / `workspace` / `primary` are derived by the server. */
export interface ConnectionPayload {
  id?: string; kind: string; label?: string; enabled: boolean; workspace?: DomainId; primary?: boolean; config: Record<string, unknown>;
}
/** How agents edit a registered repository; null = the default (a separate worktree). */
export type RepoEditMode = "direct" | "worktree" | null;
/** One registered repository (config/repos.json); `stored_path` is the path as written there, `path` the resolved one. */
export interface RepoConfig {
  workspace: DomainId; name: string; path: string; stored_path: string; keywords: string[]; about: string; cnb_repo: string | null; edit_mode: RepoEditMode;
  has_verify: boolean; exists: boolean; is_git: boolean;
}
/** POST `/api/config` `repos[]` entry (the full list is sent); `stored_path` is omitted for a new entry. */
export interface RepoPayload {
  workspace: DomainId; name: string; path: string; stored_path?: string; keywords: string[]; about: string; cnb_repo: string | null; edit_mode: RepoEditMode;
}
/** One WeChat routing rule (derived view of inbox/wechat/buckets.json, in match order); `bucket` is a hidden stable name. */
export interface WechatRoutingEntry {
  bucket?: string; workspace: DomainId; chat_keywords: string[]; content_keywords: string[];
  scoped_rules: { chat_keywords: string[]; content_keywords: string[] }[]; is_default: boolean;
}

export type WechatSuggestScope = "recent" | "all";
export type WechatSuggestAction = "workspace" | "deny" | "mention_only";
/** POST `/api/wechat/routing/suggest`: the unsaved draft goes along, `exclude_chats` are names already reviewed. */
export interface WechatRoutingSuggestRequest {
  run_id: string; include_messages: boolean; scope: WechatSuggestScope; exclude_chats: string[];
  draft_domains: DomainConfig[]; draft_routing: WechatRoutingEntry[]; draft_policy: RulesPolicy;
}
export interface WechatRoutingSuggestion {
  chat_name: string; chat_type: "group" | "p2p" | null; last_at: string | null; action: WechatSuggestAction; workspace: DomainId | null;
  confidence: "high" | "low"; reason: string; evidence: "messages" | "name";
}
/** `matched_chats`: every unrouted chat the pattern catches, not only this batch's. */
export interface WechatPatternSuggestion { workspace: DomainId; pattern: string; matched_chats: string[]; reason: string; }
export interface WechatCleanupItem { workspace: DomainId; pattern: string; kind: "blacklisted" | "dead"; reason: string; }
/** `analyzed_chats` = suggestions + `kept_default` + `unanswered`; `remaining`: chats in scope not reviewed yet. */
export interface WechatRoutingSuggestResponse {
  ok: boolean; ai_called: boolean; used_messages: boolean; model: string | null;
  analyzed_chats: number; reviewed_chats: string[]; kept_default: number; unanswered: number; remaining: number; total_unrouted: number;
  suggestions: WechatRoutingSuggestion[]; pattern_suggestions: WechatPatternSuggestion[]; cleanup: WechatCleanupItem[]; error?: string; code?: string;
}

export type WechatFieldType = "bool" | "int" | "enum" | "string" | "string_list" | "string_map";
export interface WechatFieldOption { value: string; label: string; }
export interface WechatField { key: string; type: WechatFieldType; label: string; default?: boolean | number | string | string[]; placeholder?: string; help?: string; options?: WechatFieldOption[]; }
export interface WechatSchema { label: string; fields: WechatField[]; }
export type WechatConfig = Record<string, unknown>;
export type WechatPatch = Record<string, unknown>;
export type WechatPluginState = "ready" | "setup_required" | "tool_missing" | "error";
/** WeChat collector plugin: shapes of `/api/wechat/plugin…` (docs/design/collector-plugins.md §6). */
export interface WechatPluginOption { key: string; label: string; type: "choice" | "text"; help?: string; }
export interface WechatPluginInstalled { id: string; label: string; version: string; sha256: string; installed_at: string; options: WechatPluginOption[]; }
export interface WechatPluginCheck {
  state: WechatPluginState; message: string; hint: string; commands: string[]; warnings: string[]; choices: Record<string, string[]>;
}
/** A plugin package before it is installed (collector or task runner) and what it would replace. */
export interface PluginInspection {
  package: { id: string; label: string; version: string; size: number; sha256: string };
  /** `manual`: a runner added by hand, without a version. */
  installed: { id: string; label: string; version: string; manual?: boolean } | null;
}

export interface ConfigResponse {
  /** `builtin`: no config/domains.json yet, running on the built-in default pool. `missing`: no sources.json yet. */
  ok: boolean; versions: ConfigVersions; domains_source: "file" | "builtin"; sources_source: "file" | "missing";
  domains: DomainConfig[]; collector_schema: Record<string, CollectorSchemaEntry>;
  /** `usage` is absent when `usage_error` is set. */
  reserved_ids: string[]; id_pattern: string; usage?: Record<DomainId, DomainUsage>; usage_error?: string;
  policy: RulesPolicy; buckets_error?: string; policy_error?: string; error?: string;
  /** Server runs on the bundled demo root (`zeno-server --demo`). */
  demo: boolean;
  /** Onboarding not finished (no config/domains.json and no config/brain.json). */
  first_run: boolean;
  /** Source connections (sources.json `connections[]`, empty when the file is invalid: see `sources_error`). */
  connections: ConnectionInfo[]; multi_instance_kinds: string[]; wechat_routing: WechatRoutingEntry[]; sources_error?: string;
  /** Registered repositories of every workspace. */
  repos: RepoConfig[]; repos_error?: string;
}
export type ConfigResponseWithWechat = ConfigResponse & { wechat: WechatConfig; wechat_schema: WechatSchema };
export type ConfigSaveResult =
  | { ok: true; versions: ConfigVersions; domains: DomainConfig[]; policy: RulesPolicy; notices: string[]; connections: ConnectionInfo[]; wechat_routing: WechatRoutingEntry[]; repos: RepoConfig[] }
  | { ok: false; code: "invalid" | "conflict" | "in_use" | "confirm_required" | string; error: string; field?: string; versions?: ConfigVersions };
/** POST `/api/config/merge`: one planned (or performed) action of a merge step (counts and relative paths; text in the root locale). */
export interface MergeAction { step: string; summary: string; paths?: string[]; }
export interface MergePlan {
  from: DomainId; into: DomainId; from_label: string; into_label: string; tag: string | null;
  aliases: string[]; actions: MergeAction[]; notices: string[]; resume: boolean;
}
export interface MergeResult extends MergePlan { backup: string; steps_done: string[]; }
export interface MergeRequest {
  from: DomainId; into?: DomainId; /** omitted = default tag, `null` = no tag */ tag?: string | null;
  dry_run: boolean; expected_versions?: Partial<ConfigVersions>;
}
export type MergeResponse =
  | { ok: true; dry_run: true; plan: MergePlan; notices: string[]; versions: ConfigVersions }
  | { ok: true; dry_run: false; result: MergeResult; notices: string[]; versions: ConfigVersions }
  | { ok: false; code: "invalid" | "not_found" | "conflict" | "refused" | "busy" | "write_failed" | string; error: string; reasons?: string[]; versions?: ConfigVersions };

export interface ZenoDesktopInfo {
  version: string; platform: string; isPackaged: boolean; isFullScreen?: boolean; shortcut: string;
  launchAtLogin: boolean; closeToTray: boolean; releaseWindowOnHide: boolean; autoCheckUpdates?: boolean;
  codeDir: string; zenoRoot: string; port: number;
}
export interface ZenoDesktopSettingsPatch {
  launchAtLogin?: boolean; closeToTray?: boolean; releaseWindowOnHide?: boolean;
  autoCheckUpdates?: boolean; shortcut?: string;
}
export type CalendarPermission = "granted" | "denied" | "not_determined" | "restricted" | "unknown";
export interface CalendarAccessResult { ok: boolean; permission: CalendarPermission; error?: string; }
export interface CalendarStatusResponse { ok: boolean; permission?: CalendarPermission; error?: string; }

export type DraftChannel = "wechat" | "feishu" | "slack" | "other";
export type DraftStatus = "draft" | "copied" | "discarded";
/** Whose messages the draft's tone was learnt from (`reply_voice.rs`). */
export interface DraftVoice { level: "person" | "mixed" | "workspace"; chat: string; turns: number; }
export interface Draft { voice?: DraftVoice; unvoiced?: boolean; id: string; domain: string; channel: DraftChannel; to: string; text: string; intent?: string; todo_id?: string | null; source_ids: string[]; status: DraftStatus; created_at: string; updated_at: string; }

/** `GET /api/todos/card`: how Zeno puts an open to-do in its own words. */
export interface TodoCard {
  todo_id: string;
  lead: { sender: string; chat_name: string; chat_type: string; time: string; message_id: string; chat_url?: string | null };
  /** Follows the lead line, so it starts with what the sender did. */
  body: string;
  /** `prompt` is the complete instruction a click sends; `files` are paths in `repo`. */
  actions: { id: string; text: string; prompt: string; repo?: string; files?: string[]; used_at?: string | null }[];
  draft?: Pick<Draft, "id" | "text" | "to" | "channel" | "status"> | null;
  /** The owner's own answer in the original chat. */
  replied?: { text: string; message_id: string; at: string } | null;
  written_at: string;
}

/** What the tray and the app menu can open (`desktop/src/main/attention.ts`). */
export type DesktopAction =
  | "open-settings" | "open-updates" | "open-queue" | "quick-add"
  | { open: "todo"; domain: DomainId; id: string } | { open: "topic"; id: string } | { open: "chat"; id: string }
  | { open: "settings"; section: "sources" | "brain" };

export interface ZenoDesktopBridge {
  platform: string;
  getInfo: () => Promise<ZenoDesktopInfo>;
  updateSettings: (patch: ZenoDesktopSettingsPatch) => Promise<ZenoDesktopInfo>;
  testNotification: () => Promise<{ ok: boolean }>;
  openPath: (kind: "logs" | "workspace") => Promise<{ ok: boolean }>;
  openLocalFile?: (filePath: string, opts?: { reveal?: boolean }) => Promise<{ ok: boolean; path?: string; error?: string }>;
  pickDirectory?: (opts?: { title?: string; defaultPath?: string }) => Promise<{ ok: boolean; canceled?: boolean; path?: string; error?: string }>;
  windowControl?: (action: "minimize" | "maximize" | "close") => Promise<{ ok: boolean }>;
  setTheme?: (theme: "light" | "dark" | "system") => Promise<{ ok: boolean; theme: "light" | "dark" | "system"; isDark: boolean }>;
  /** PNG data URLs for the Dock and the menu bar; null: the app's own icons. */
  setLogo?: (logo: { app: string; tray: string } | null) => Promise<{ ok: boolean }>;
  requestCalendarAccess?: () => Promise<CalendarAccessResult>;
  getUpdateState?: () => Promise<import("./settingsTypes").ZenoUpdateState | null>;
  checkForUpdates?: () => Promise<import("./settingsTypes").ZenoUpdateState | null>;
  downloadUpdate?: () => Promise<import("./settingsTypes").ZenoUpdateState | null>;
  installUpdate?: () => Promise<{ ok: boolean; error?: string }>;
  /** `query`: which session, as `/changes.html` takes it. */
  openChangesWindow?: (page: { query: string; title: string }) => Promise<{ ok: boolean }>;
  openUpdateWindow?: () => Promise<{ ok: boolean }>;
  closeUpdateWindow?: () => Promise<{ ok: boolean }>;
  skipUpdateVersion?: () => Promise<{ ok: boolean }>;
  openUpdateSettings?: () => Promise<{ ok: boolean }>;
  /** Only useful to the panel under the menu bar icon (`src/tray`). */
  panel?: import("./tray/types").TrayPanelBridge;
  onAction: (cb: (action: DesktopAction) => void) => () => void;
  setDismissedTurns?: (turns: Record<string, string>) => Promise<void>;
  onFullscreenChange?: (cb: (isFullScreen: boolean) => void) => () => void;
  onUpdateState?: (cb: (state: import("./settingsTypes").ZenoUpdateState) => void) => () => void;
}

// Ask Zeno Chat, Schedules, Task Session Proposals & Settings Panels
export type {
  QuietHoursConfig, ReminderMinLevel, RemoteCheckChannel, RemoteCheckResponse, RemoteConfig, RemoteDevice, RemoteLanConfig, RemoteLanStatus, RemoteListenerStatus, RemotePairingResponse,
  RemoteScope, RemoteStatusResponse, RemoteTailscaleResponse, RemoteTailscaleServeResponse, RemoteTunnelConfig, RuntimeSettingsConfig, RuntimeSettingsResponse,
  SchedulesConfig, SettingsExportResponse, SettingsInfoResponse,
  ZenoUpdateDisabledReason, ZenoUpdateState, ZenoUpdateStatus,
} from "./settingsTypes";
export interface ChatToolRecord {
  id: string; name: string; status: "running" | "complete" | "error" | "pending" | "interrupted";
  summary?: string; arguments?: Record<string, unknown>;
  order?: number; at?: string; duration_ms?: number;
}
/** Finds the page of one `zeno_show_html` call by where and when it was made. */
export interface HtmlViewQuery { session: string; title: string; at?: string; duration_ms?: number; }
export interface HtmlViewPage { id: string; title: string; height: number; html: string; }
export interface ChatThoughtRecord { id: string; text: string; order?: number; at?: string; }
export interface DomainRepo { name: string; path: string; exists: boolean; is_git: boolean; default_branch?: string | null; keywords: string[]; cnb_repo?: string | null; source: string; }

export interface RunnerCapabilities {
  id: string; label: string; manages_worktree: boolean; supports_followup: boolean;
  supports_model_catalog: boolean; supports_open_external: boolean; supports_read_only: boolean;
  worktree_root?: string | null;
}
export interface RunnerSummary {
  id: string; label: string; active: boolean; available: boolean; error?: string | null;
  builtin: boolean; capabilities: RunnerCapabilities;
  /** Effective: Ask Zeno may start chat sub-agents on this runner. */
  allow_spawn?: boolean;
  /** Set for an external runner installed from a plugin package. */
  package?: { id: string; version: string; sha256: string; installed_at: string } | null;
}
export interface ExternalRunnerConfig {
  command: string; args?: string[]; env?: Record<string, string>; label?: string | null;
  start_timeout_secs?: number | null; allow_spawn?: boolean;
}
export interface RunnersConfigResponse {
  ok: boolean; active: string;
  runners_config?: Record<string, Record<string, unknown>>;
  external: Record<string, ExternalRunnerConfig>;
  runners: RunnerSummary[];
}

export interface RunnerModelOptionDesc { id: string; label: string; values: string[]; default?: string | null; }
export interface RunnerModelEntry { id: string; label: string; option?: RunnerModelOptionDesc | null; }
export interface RunnerProviderOption { id: string; driver: string; label: string; models: RunnerModelEntry[]; default_option?: RunnerModelOptionDesc; runner_id?: string; }
/** Where a card's model came from (design task-sessions.md §16); absent on older cards. */
export type ModelSource = "explicit" | "type_default" | "global_default" | "runner_default";
/** What a card of a task type gets when it names no model (empty provider / model ⇒ runner default). */
export interface TaskModelPreview { provider: string; model: string; options: Record<string, string>; source: ModelSource; }
export interface RunnerModelsResponse {
  ok: boolean; runner_available: boolean; runner_id?: string; capabilities?: RunnerCapabilities | null;
  default?: { provider: string; model: string; options?: Record<string, string> } | null;
  providers: RunnerProviderOption[]; all_providers?: RunnerProviderOption[]; error?: string;
  task_defaults?: Record<TaskType, TaskModelPreview>;
  runners?: RunnerSummary[];
}
/** Task type of a card: `worktree` / `repo` ⇒ code, `session_dir` ⇒ general (non-code). */
export type TaskType = "code" | "general";

export interface SessionProposalPayload {
  repo_name: string; repo_path: string; title: string; prompt: string; use_worktree: boolean;
  base_ref?: string | null; branch?: string | null; provider?: string | null; model?: string | null;
  model_options?: Record<string, string>; open_app: boolean; move_todo_to_active: boolean; reason?: string;
  /** Two-phase: runner first writes a 1-page plan (no code), implementation starts after the owner approves it. */
  design_first?: boolean;
  /** Task-session workspace (derived by the backend for old cards). */
  workspace_kind?: WorkspaceKind;
  /** Owner-editable acceptance checklist (0–7 items). */
  acceptance?: string[];
  /** Input materials copied into the session folder's `inputs/` on approval (session-folder cards only). */
  inputs?: TaskInputRef[];
  /** Source-message attachments waiting for a pick or not available (display only). */
  source_attachments?: AttachmentNote[];
  /** 0 = drafted before task sessions (legacy prompt, no acceptance / inputs / delivery). */
  task_session_version?: number;
  /** Where provider / model came from; absent on cards drafted before default models. */
  model_source?: ModelSource;
}
export type WorkspaceKind = "worktree" | "repo" | "session_dir";
export interface TaskInputRef {
  kind: "chat_attachment" | "local_file" | "source_attachment" | "group_deliverable"; session?: string; id?: string; path?: string; name: string; size: number;
  /** `source_attachment`: message id + sha256 of the collected file (`state/attachments/<domain>/…`). */
  source_id?: string; attachment_id?: string; source_kind?: "mail" | "feishu" | "wechat" | "upload";
  /** Added automatically from the todo's source messages. */
  auto?: boolean;
  /** Third-party file from a message (always set for `source_attachment`). */
  third_party?: boolean;
  /** `group_deliverable`: archived deliverable `index` of card `proposal` in task group `group` (review cards only). */
  group?: string; proposal?: string; index?: number;
  /** `group_deliverable` from a same-group child of another domain; `source_domain` is that child's domain. */
  cross_domain?: boolean; source_domain?: DomainId;
}
export interface AttachmentCandidate { attachment_id: string; name: string; size: number; time: string; }
/** A source-message attachment that is not an input: ambiguous (`pending_pick`) or `unavailable` with a reason. */
export interface AttachmentNote {
  key: string; source_id: string; source_kind: string; name: string; size: number;
  status: "pending_pick" | "unavailable"; reason?: string; candidates?: AttachmentCandidate[];
}
export interface TaskDeliveryFile { index: number; name: string; size: number; sha256?: string; stored: boolean; suspected_secret?: boolean; }
/** Harvest result of a session-folder card (`receipt.delivery`); files download via `/api/deliverables/<domain>/<id>/<index>`. */
export interface TaskDelivery {
  delivery_md: boolean; files: TaskDeliveryFile[]; stored_bytes: number; overflow: number; ignored: number; archived_at: string;
  /** Manifest version: 0 = first harvest, +1 per re-archive after a rework round. */
  round?: number;
  reply_draft_id?: string | null; reply_draft_error?: string | null;
}
export interface TodoArtifactRun { run_id: string; kind: string; title: string; markdown: string; created_at: string; provider: string; }
export interface TodoArtifactDoc { todo_id: string; domain: DomainId; status: string; updated_at: string; runs: TodoArtifactRun[]; }
export type DesignPhase = "design" | "design_ready" | "dispatching" | "implementing";
export interface SessionExecutionReceipt {
  runner_id: string; session_id: string; project_id?: string | null; title: string; link?: string | null; repo_path: string;
  worktree?: string | null; branch?: string | null; provider?: string | null; model?: string | null;
  todo_moved?: boolean; app_opened?: boolean; executed_at: string;
  /** Harvest: when the finished session was collected, and its normalized end status. */
  harvested_at?: string | null; session_status?: string | null; finished_at?: string | null; result_summary?: string | null;
  worktree_path?: string | null;
  design_phase?: DesignPhase | null; design_warning?: string | null;
  /** Session folder prepared at approval (task-session cards) or external read-only `inputs/` sidecar for code cards. */
  session_dir?: string | null; inputs_dir?: string | null; delivery?: TaskDelivery | null; workspace_reclaimed_at?: string | null;
}

export type ProposalStatus = "pending_approval" | "executing" | "executed" | "failed" | "rejected" | "expired";
export interface ActionProposal {
  id: string; kind: "task_session" | string; domain: DomainId; todo_id?: string | null; session_id?: string | null;
  status: ProposalStatus; content_hash: string; created_by: string; created_at: string; updated_at: string;
  payload: SessionProposalPayload; receipt?: SessionExecutionReceipt | null; last_error?: string | null; source_ids?: string[]; session_active?: boolean;
  /** Owner's optional reason when the pending card was rejected. */
  reject_reason?: string | null; rejected_at?: string | null;
  /** Task group (Ask Zeno split-and-summarize) this card is a child or the review card of. */
  group_id?: string | null;
  /** Drafted in the all view without a domain: Zeno picked `domain`; `domain_reason` says why. */
  inferred_domain?: boolean; domain_reason?: string | null;
}
/** A task group of an old chat; only its cards are still shown (`ask/legacyRows.ts`). */
export interface TaskGroupView { group: { id: string; goal: string }; children?: ActionProposal[]; review?: ActionProposal | null; }
/** `plan_hash` names the plan as shown; an approval sends it back as `expected_hash`. */
export interface DesignResponse { ok: boolean; design_phase: DesignPhase | null; plan: string | null; plan_hash?: string | null; design_warning: string | null; }
/** `config/events.json` → `coding_loop`, the keys the console edits. */
export interface CodingLoopConfig {
  auto_draft_reply: boolean;
  /** Agent turns Zeno starts: how many run at once, and whether new ones wait. */
  queue: DispatchQueueConfig;
  /** Legacy runner-independent default models (design task-sessions.md §16); used for a runner without its own entry. */
  models: TaskModelsConfig;
  /** Default models per task runner id; an entry is authoritative for its runner (absent on older backends). */
  models_by_runner?: Record<string, RunnerTaskModels>;
}
/** One saved default model (`options` like a card's `model_options`). */
export interface TaskModelSel { provider: string; model: string; options?: Record<string, string>; }
/** `null` follows the next layer (type ⇒ global ⇒ runner); `"runner_default"` (type rows only) stops at the runner's default. */
export type TypeModelValue = TaskModelSel | "runner_default" | null;
export interface TaskModelsConfig { default: TaskModelSel | null; code: TypeModelValue; general: TypeModelValue; }
/** One runner's saved defaults (`coding_loop.models_by_runner.<runner id>`). */
export interface RunnerTaskModels extends TaskModelsConfig { updated_at?: string; }
export interface DispatchQueueConfig { max_running: number; paused: boolean; }
export interface DispatchQueueStatus { waiting: number; running: number; }
export type CodingLoopPatch = Partial<Pick<CodingLoopConfig, "auto_draft_reply">> & {
  queue?: Partial<DispatchQueueConfig>;
  /** Replaces the named runners' entries (all three keys each); the legacy `models` block is no longer written. */
  models_by_runner?: Record<string, Partial<TaskModelsConfig>>;
};
export interface CodingLoopConfigResponse {
  ok: true; config: CodingLoopConfig; version: string;
  limits: Record<string, { min: number; max: number } | undefined>;
  queue_status?: DispatchQueueStatus;
  /** Keys of the active runner's effective defaults it no longer lists (the console recomputes this client-side). */
  stale_models?: ("default" | TaskType)[];
}

export interface TokenUsage { input_tokens: number; output_tokens: number; cache_read_tokens: number; cache_write_tokens: number; cost_usd?: number; metered: boolean; calls: number; }
export type UsageRange = "24h" | "7d" | "30d" | "90d";
export interface UsageBreakdownRow {
  bucket: string; kind: string; domain: string; engine: string; provider: string; model: string;
  input_tokens: number; output_tokens: number; cache_read_tokens: number; cache_write_tokens: number;
  cost_usd: number | null; calls: number; unmetered_calls: number; sessions: string[];
}
export interface UsageBreakdownResponse { range: UsageRange; bucket: "hour" | "day"; buckets: string[]; rows: UsageBreakdownRow[]; }

export type ChatAttachmentKind = "image" | "file";
/** Image or document stored on a user turn; served from `/api/chat/attachments/<session_id>/<id>`. Missing `kind` (old records) = image. */
export interface ChatAttachmentMeta { id: string; name: string; mime: string; size: number; kind?: ChatAttachmentKind; }
/** Upload response (`POST /api/chat/attachments/<session_id>`); `text_chars` / `note` are only set for files. */
export interface ChatUploadedAttachment extends ChatAttachmentMeta { kind: ChatAttachmentKind; text_chars?: number; note?: string; }
/** Raw state of one dispatch (docs/design/zeno-dispatcher.md §7.4). */
export type DispatchState = "waiting" | "queued" | "sending" | "running" | "needs_owner" | "completed" | "failed" | "not_started" | "stopped" | "superseded";
/** `cancelled` / `expired` only occur on records written before dispatches existed. */
export type SpawnState = DispatchState | "cancelled" | "expired";
/** Work a reply handed out, or one a `subagent_report` reports on. No `dispatch_id` = an old record (read-only). */
export interface SpawnItem {
  dispatch_id?: string; child_id?: string; proposal_id: string | null; todo_id?: string | null;
  domain: DomainId; title: string; state?: SpawnState; member?: CrewMemberRef;
}
/** Live row of a reply: `GET /api/chat/spawns?session_id=&run_id=`. */
export interface SpawnRow {
  dispatch_id: string; child_id: string; proposal_id: string | null; todo_id: string | null; domain: DomainId; title: string;
  message: string; plan_only: boolean; state: DispatchState; reason: string | null;
  started_at: string | null; finished_at: string | null; latest_text: string | null;
  /** When a report turn covered this one (null until then). */
  followup_at: string | null;
  member?: CrewMemberRef | null;
}
export type ChildState = "queued" | "running" | "needs_owner" | "completed" | "failed" | "stopped";
/** A child topic: the agent session of a to-do, or one Zeno opened without a to-do, listed under its source topic. */
export interface ChildView {
  id: string; parent_chat: string; kind: "todo" | "session"; title: string; domain: DomainId;
  todo_id: string | null; proposal_id: string | null; state: ChildState; reason: string | null;
  unseen: boolean; created_at: string; updated_at: string;
  member?: CrewChildMember;
}
export interface DispatchView {
  id: string; child_id: string; message: string; plan_only: boolean; state: DispatchState; reason: string | null;
  /** The owner said it to the crew's member itself. */
  own?: boolean;
  created_at: string; sent_at: string | null; finished_at: string | null;
}
/** A local picture a reply refers to: `src` as written in its markdown, `id` of the stored copy (null: the file was gone). */
export interface ReplyImage { src: string; id: string | null; }
export interface ChatRecord {
  /** `subagent_report`: the stored "user side" of a report turn (content = digest of the batch). */
  role: "user" | "assistant" | "system_event" | "subagent_report"; content: string; at: string; engine?: string; model?: string;
  /** Number in the stored session, from 1. */
  seq?: number;
  /** The owner may change this message and send it again; everything after it is then removed. */
  editable?: boolean;
  attachments?: ChatAttachmentMeta[]; images?: ReplyImage[];
  tool_calls?: ChatToolRecord[]; thoughts?: ChatThoughtRecord[]; proposal_ids?: string[]; proposals?: ActionProposal[]; drafts?: Draft[];
  group_ids?: string[]; task_groups?: TaskGroupView[];
  duration_seconds?: number; cancelled?: boolean; error?: string; error_code?: string; usage?: TokenUsage; context_usage?: ContextUsage;
  channel?: string; event_kind?: string; event_domain?: string; event_ref?: string;
  /** A message the owner inserted into the following assistant reply while it ran; `steer_at` = char offset in that reply. */
  steer?: boolean; steer_at?: number;
  /** Run of a reply that handed out work, or the batch a `subagent_report` record reports on. */
  run_id?: string; spawns?: SpawnItem[];
}
export interface ChatSession {
  id: string; domain: DomainScope; todo_id?: string | null; title: string; created_at: string; updated_at: string;
  messages: ChatRecord[]; engine_pref?: ChatEnginePref | null; rolling_summary?: string | null;
  last_compacted_at?: string | null; archived_count?: number;
}
export interface ChatSessionSummary {
  id: string; domain: DomainScope; todo_id?: string | null; title: string; created_at: string; updated_at: string;
  message_count: number; is_main: boolean; archived_count?: number; has_summary?: boolean; last_compacted_at?: string | null;
  running?: boolean; pending_permission?: boolean; queue_count?: number; pinned?: boolean;
  /** `updated_at`, or the start of the running turn. The list is ordered by it; unread marks compare `updated_at`. */
  active_at?: string;
  /** Child topics in dispatch order. */
  children?: ChildView[];
  /** The topic leads a crew. */
  crew?: CrewOfTopic;
}

export interface FeishuBotConfig { profile: string; owner_open_id: string; allow_all_domains: boolean; default_domain: string; push_events: string[]; engine_override?: string | null; }
export interface BotConfig { enabled: boolean; provider: "feishu"; feishu: FeishuBotConfig; }
export interface BotConfigResponse {
  ok: boolean; config: BotConfig; ready: boolean; available_push_events: string[];
  state: { started_at?: string; profile?: string; focus_domain?: string; last_message_at?: string; messages_handled?: number; last_action_at?: string; actions_handled?: number };
}

export interface EvolutionProposal {
  id: string; kind: "memory_update" | "skill_evolution" | "note_edit"; scope: string; title: string; reason: string;
  target: string; section_or_skill: string; local_only: boolean; content: string; evidence_ids: string[];
  status: "pending_approval" | "approved" | "rejected"; content_hash: string; created_by: string;
  created_at: string; updated_at: string; applied_path?: string | null; applied_at?: string | null;
}
export interface LocalSkillDoc { id: string; title: string; description: string; domains: string[]; triggers: string[]; mode: string; local: boolean; path: string; body: string; }
export interface HistorySearchHit { doc_id: string; domain: string; channel: string; title: string; sender: string; ts: string; snippet: string; source_file: string; }

export interface HookRule {
  id: string; enabled: boolean; domain: string; label: string; auth_type: "hmac_sha256" | "bearer";
  secret_keychain: string; secret_env: string; action: "ingest_signal" | "notify_main" | "run_skill";
  skill_id: string; min_interval_seconds: number; match_field: string; match_equals: string; has_secret?: boolean;
}
export interface HooksConfigResponse {
  ok: boolean;
  config: { allowed_hosts: string[]; hooks: HookRule[] };
  recent_logs: Array<{ at: string; hook_id: string; domain: string; action?: string; title?: string; status: string }>;
}

export interface PersonaDoc { id: string; label: string; description: string; domains: string[]; prompt_fragment: string; preferred_engine: string; preferred_model: string; preferred_effort: string; }
export interface PersonasConfig { default_persona: string; personas: PersonaDoc[]; }
export interface PersonasConfigResponse { ok: boolean; custom: boolean; config: PersonasConfig; }

export interface ContextUsage {
  total_tokens: number; max_tokens: number; percentage: number; auto_compact_threshold?: number;
}
export interface AskUserQuestionOption { label: string; description?: string; }
export interface AskUserQuestionSpec { question: string; header?: string; options?: AskUserQuestionOption[]; multiSelect?: boolean; }
export type ChatPermissionKind = "tool" | "ask_user_question";
export interface ChatPermissionRequestEvent {
  request_id: string; tool: string; title: string; full_input: string;
  allow_session_available: boolean; allow_session_label: string; expires_in_seconds: number;
  kind?: ChatPermissionKind; questions?: AskUserQuestionSpec[];
}
export type ChatPermissionDecision = "allow_once" | "allow_session" | "deny";
export type ChatPermissionStatus = ChatPermissionDecision | "expired";
/** `provider` is the runner id (`fast_brain`: its API provider); `instance` the provider id inside an external runner's catalog. */
export interface ChatEnginePref { engine: "local_cli" | "fast_brain"; provider: string; model: string; effort: string; instance?: string; }
/** `catalog` is the document of `GET /api/runners/models`, with the programs Zeno runs itself first. `default` is the one of non-code task sessions, unless a plugin runs those. */
export interface ChatEngines { default: ChatEnginePref | null; catalog: RunnerModelsResponse | null; chat_permission_mode?: ChatPermissionMode; }

/** When a scheduled task runs, in the wall clock of the home time zone. `days`: ISO weekdays, 1 = Monday; all seven = every day. */
export type ScheduledRepeat =
  | { kind: "once"; at: string }
  | { kind: "weekly"; days: number[]; time: string }
  | { kind: "monthly"; day: number; time: string }
  | { kind: "interval"; minutes: number };
export interface ScheduledRun { started_at: string; finished_at: string | null; state: "running" | "done" | "failed" | "stopped"; error: string | null; }
/** A request Zeno runs by itself at set times, every time in the task's own topic. */
export interface ScheduledTask {
  id: string; title: string; prompt: string; domain: DomainScope; repeat: ScheduledRepeat; engine: ChatEnginePref | null; enabled: boolean;
  /** Its topic, fixed from the start; `has_topic`: it exists by now. */
  session_id: string; has_topic: boolean;
  next_at: string | null; running: boolean; last_run: ScheduledRun | null; created_at: string; updated_at: string;
}
/** Without `id`: a new task. */
export interface ScheduledTaskPayload {
  id?: string; title: string; prompt: string; domain: DomainScope; repeat: ScheduledRepeat; engine: ChatEnginePref | null; enabled?: boolean;
}

/** `delivered`: the engine took it into the running reply; `deferred`: too late, queue it; `dropped`: never reached it. */
export type ChatSteerStatus = "delivered" | "deferred" | "dropped";
export type ChatSteerRefusal = "unsupported" | "pending_permission" | "has_pending_approval" | "has_attachments" | "no_active_run" | "deferred" | "steer_limit" | "too_long";
export type ChatSteerResult = { ok: true; steer_id: string; mode: "steer" } | { ok: false; code?: ChatSteerRefusal; error?: string };
/** Who started a chat run: the console, the private Feishu bot, the server-side queue dispatcher, a report on child topics, or a scheduled task. */
export type ChatRunOrigin = "console" | "feishu_bot" | "queue" | "subagents" | "schedule";
/** A report run's user side is the batch report (`role: "subagent_report"`, `text` = digest). */
export interface ChatRunUser { text: string; attachments?: ChatAttachmentMeta[]; role?: "user" | "subagent_report"; run_id?: string; spawns?: SpawnItem[]; }
/** First frame of every run (`run_started`). */
export interface ChatRunStarted { seq?: number; run_id: string; session_id: string; domain: DomainScope; origin: ChatRunOrigin; started_at: string; user: ChatRunUser; }
/** `GET /api/chat/active` → the session's running turn (null when idle). */
export interface ChatActiveRun { run_id: string; session_id: string; origin: ChatRunOrigin; started_at: string; user: ChatRunUser; steps: number; elapsed_seconds: number; pending_permission?: boolean; }
export type ChatQueuePauseReason = "stopped" | "needs_owner" | "error" | "restart";
export interface ChatQueueItem {
  id: string; text: string; attachment_ids: string[]; attachments?: ChatAttachmentMeta[]; domain: DomainScope; todo_id?: string | null; created_at: string;
}
/** Server-side FIFO queue of messages written while a reply was running (`state/chat_queue/<session>.json`). */
export interface ChatQueue { items: ChatQueueItem[]; paused: boolean; pause_reason?: ChatQueuePauseReason | null; }
/** The stored user message of a finished run. */
export interface ChatStoredUser { user_seq?: number; user_editable?: boolean; user_at?: string; }
export type ChatStreamEvent =
  | { event: "run_started"; data: ChatRunStarted }
  | { event: "meta"; data: { session_id: string; domain: DomainScope; engine: string; model: string; engine_pref?: ChatEnginePref; engine_notice?: string; chat_permission_mode?: ChatPermissionMode } }
  | { event: "tool"; data: { id?: string; name: string; status: "running" | "done"; ok?: boolean; summary?: string; arguments?: Record<string, unknown>; order?: number; at?: string; duration_ms?: number } }
  | { event: "thinking"; data: { id: string; text: string; order?: number; at?: string } }
  | { event: "draft"; data: Draft }
  | { event: "permission_request"; data: ChatPermissionRequestEvent }
  | { event: "permission_resolved"; data: { request_id: string; decision: ChatPermissionStatus } }
  | { event: "delta"; data: { text: string } }
  | { event: "steer"; data: { steer_id: string; status: ChatSteerStatus; steer_at?: number } }
  /** The reply handed out a piece of work. */
  | { event: "spawn"; data: SpawnItem & { run_id: string } }
  | { event: "done"; data: {
      ok: true; session_id?: string; domain: DomainScope; engine: string; model: string; full_text: string; proposals?: ActionProposal[]; drafts?: Draft[];
      task_groups?: TaskGroupView[];
      thoughts?: ChatThoughtRecord[];
      duration_seconds: number; cancelled?: boolean; usage?: TokenUsage; context_usage?: ContextUsage; user_attachments?: ChatAttachmentMeta[];
      steers?: Array<{ steer_id: string; text: string; steer_at: number }>; undelivered_steers?: Array<{ steer_id: string; status: ChatSteerStatus }>;
      run_id?: string; spawns?: SpawnItem[]; images?: ReplyImage[];
    } & ChatStoredUser }
  /** `persisted`: the failed turn is in the stored session. */
  | { event: "error"; data: { ok: false; error: string; code?: string; persisted?: boolean; run_id?: string; spawns?: SpawnItem[]; images?: ReplyImage[] } & ChatStoredUser };
/** A parsed SSE frame; `seq` comes from the `id:` line (or `data.seq`) on backends with run reattach. */
export type ChatStreamFrame = ChatStreamEvent & { seq?: number };

export type FilePreviewTarget =
  | { kind: "source_attachment"; domain: DomainId; source_id: string; attachment_id: string }
  | { kind: "chat_attachment"; session: string; id: string }
  | { kind: "deliverable"; domain: DomainId; proposal_id: string; index: number };

export type FilePreviewViewerKind = "image" | "pdf" | "spreadsheet" | "markdown" | "document" | "code" | "unsupported";

export interface FilePreviewSheet {
  name: string;
  rows: string[][];
  total_rows: number;
  total_cols: number;
  truncated: boolean;
}

export interface FilePreviewResponse {
  ok: boolean;
  error?: string;
  name: string;
  ext: string;
  size: number;
  mime?: string;
  viewer: FilePreviewViewerKind;
  subkind?: string;
  language?: string;
  text?: string;
  sheets?: FilePreviewSheet[];
  truncated?: boolean;
  can_extract_text?: boolean;
  reason?: string;
}

export interface SessionQueuedTurnView {
  id: string;
  domain: DomainId;
  todo_id?: string | null;
  proposal_id?: string | null;
  text: string;
  attachment_names?: string[];
  inputs?: unknown[];
  runner_id?: string;
  model?: string;
  created_at: string;
  /** On its way into the running reply: it can no longer be changed. */
  steering?: boolean;
}

export interface SessionQueueView {
  paused: boolean;
  pause_reason?: string;
  items: SessionQueuedTurnView[];
}

export interface ChangedFile {
  path: string;
  /** Before a rename. */
  old_path: string | null;
  status: "added" | "modified" | "deleted" | "renamed";
  /** `null` for binary files. */
  additions: number | null;
  deletions: number | null;
  uncommitted: boolean;
  /** Only the diff of `text` can be read; the others say why not. */
  view: "text" | "binary" | "generated" | "large" | "link";
  /** Changes whenever the content does, also when the numbers stay the same. */
  stamp: string;
}

/** What a session changed in one working directory. */
export interface ChangedRepo {
  id: string;
  name: string;
  path: string;
  branch: string | null;
  /** The branch it is compared with; `null` when the session worked in the repository itself. */
  target: string | null;
  /** `false`: no worktree of its own, so the owner's own changes may be included. */
  isolated: boolean;
  merged: boolean;
  /** The worktree no longer exists. */
  removed: boolean;
  /** The compared commits; no `end`: up to the files on disk. */
  base: string | null;
  end: string | null;
  uncommitted: number;
  additions: number;
  deletions: number;
  /** All changed files; `files` holds at most 500 of them. */
  total_files: number;
  files: ChangedFile[];
  error: "no_base" | "git_failed" | null;
}

export interface ChangesApp {
  id: string;
  name: string;
  kind: "editor" | "terminal" | "folder";
}

export interface CodeChangesResponse {
  ok: boolean;
  /** A turn of the session is at work. */
  running: boolean;
  repos: ChangedRepo[];
  apps: ChangesApp[];
}

export interface DiffHunk {
  old_start: number;
  new_start: number;
  heading: string;
  lines: [sign: " " | "-" | "+", text: string][];
}

declare global {
  interface Window { zenoDesktop?: ZenoDesktopBridge; }
}
