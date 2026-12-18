import type { SchedulesConfig } from "./settingsTypes";

export type DomainId = string;
export type DomainScope = "all" | DomainId;

export interface DomainCollector { type: string; source_key: string; account?: string | null; label?: string; }
export interface DomainInfo {
  id: DomainId; label: string; short_label: string; brief_tag: string; aliases: string[];
  color: string; isolation: "strict" | "normal"; work: boolean; is_default: boolean;
  description: string; collectors: DomainCollector[];
}
export interface DomainsResponse { ok: boolean; default: DomainId; collector_labels: Record<string, string>; domains: DomainInfo[]; first_run?: boolean; error?: string; }

export interface TodoItem {
  id: string; version: string; domain: DomainId; line: number; end_line?: number;
  section: string; section_key: "triage" | "active" | "later" | "done" | null;
  done: boolean; rejected: boolean; priority: string; is_new: boolean; text: string; raw: string;
  due: string | null; due_has_time: boolean; snooze: string | null; snoozed: boolean; overdue: boolean;
  source_ids: string[]; children?: string[]; details: string[];
  /** `status:awaiting_confirmation`: an auto-started task session delivered and passed review; the owner confirms. */
  awaiting_confirmation?: boolean;
}
export interface TodoWriteResult { ok: boolean; todo: TodoItem | null; version: string; done?: boolean; line?: number; error?: string; code?: string; }
export interface TodoConflictBody { ok: false; code: "conflict"; error: string; version: string; todos?: TodoItem[]; }

export interface DaemonInfo { key: string; label: string; title: string; loaded: boolean; running: boolean; pid: string | null; last_exit: string | null; managed_by?: string; }
export interface FeishuStreamSpec { enabled: boolean; domain: string; profile: string; event_key: string; as: string; note?: string; }
export interface HealthAlert { key: string; level: "warn" | "error"; message: string; since?: string; kind?: string; }

export type BrainMode = "local_cli" | "webhook" | "disabled";
export type BrainProviderId = "claude" | "codex" | "agy" | "opencode" | "custom";
export type BrainPermissionMode = "triage_safe" | "workspace_auto";
export type ChatPermissionMode = "review" | "full_access";
export type FastBrainProviderId = "openai_compatible" | "anthropic" | "gemini" | "ollama";

interface FastBrainBase { enabled: boolean; provider: FastBrainProviderId; base_url: string; model: string; fallback_on_deep_failure: boolean; allow_oneshot_fallback?: boolean; }
export interface FastBrainConfig extends FastBrainBase { keychain_service: string; env_var: string; timeout_seconds: number; }
export interface FastBrainSummary extends FastBrainBase { key_configured: boolean; }
export interface BrainCustomConfig { binary: string; args: string[]; prompt_via: "stdin" | "arg"; }
export interface BrainWebhookConfig { keychain_service: string; env_var: string; }

interface BrainCore {
  mode: BrainMode; provider: BrainProviderId; model: string; effort: string;
  permission_mode: BrainPermissionMode; chat_permission_mode: ChatPermissionMode;
  timeout_seconds: number; coalesce_window_seconds: number;
}
export interface BrainConfig extends BrainCore {
  binary: string; extra_args: string[]; custom: BrainCustomConfig; webhook: BrainWebhookConfig; fast_brain?: FastBrainConfig;
}
export interface BrainProviderInfo {
  id: BrainProviderId; label: string; description: string; default_binary: string; installed: boolean;
  binary_path: string; version: string; models: string[]; efforts: string[]; supports_mcp_auto: boolean; note: string;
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
export interface BrainSummary extends BrainCore {
  source: string; label: string; ready: boolean; binary_path: string;
  running: BrainRunningStatus; recent_runs: BrainRunRecord[]; fast_brain?: FastBrainSummary;
}
export interface BrainSettingsResponse {
  ok: boolean; source: string; version: string; config: BrainConfig; providers: BrainProviderInfo[];
  running: BrainRunningStatus; recent_runs: BrainRunRecord[]; fast_key_configured?: boolean;
  schema: {
    modes: { id: BrainMode; label: string; hint: string }[];
    permission_modes: { id: BrainPermissionMode; label: string; hint: string }[];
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
  updated_at?: string; brain?: HealthEngineState; webhook?: HealthEngineState;
  sources?: Record<string, { status?: string; bad_runs?: number; last_error?: string | null }>;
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

export interface OverviewResponse {
  // `demo`: served from the demo root (`zeno-server --demo`); missing on older backends → false.
  // `first_run`: fresh data root without config/domains.json (no domains yet; `config_error` says why).
  generated_at: string; syncing: boolean; demo?: boolean; first_run?: boolean; config_error?: string; brain?: BrainSummary; health?: ZenoHealth | null;
  sync_status: {
    day?: string; last_sync_at?: string; duration_seconds?: number; schedule_hint?: string;
    daily_increments?: { wechat_buckets?: Record<string, number>; [sourceKey: string]: number | Record<string, number> | undefined };
    sources?: Record<string, Record<string, unknown>>;
  };
  event_state: {
    last_catchup_at?: string; last_catchup_result?: string; last_watch_trigger_at?: string;
    last_prescreen_at?: string; last_prescreen_result?: string; last_reminders_at?: string;
    last_housekeeping_at?: string;
  };
  schedules?: SchedulesConfig;
  events_config: {
    scheduled_task_id?: string; local_debounce_seconds: number; coalesce_window_seconds?: number;
    catchup: { schedule?: string; include_cnb_fallback?: boolean };
    triage_prescreen?: { enabled?: boolean; interval_minutes?: number; active_hours?: number[]; filehelper_todo_trigger?: boolean; self_aliases?: string[] };
    schedules?: SchedulesConfig; feishu_streams: FeishuStreamSpec[];
  };
  daemons: DaemonInfo[]; event_log: string[]; feishu_stream_log: string[];
  todo_versions?: Record<DomainId, string>; todos: Record<DomainId, TodoItem[]>;
  merge_hints?: Record<DomainId, Record<string, MergeHint>>;
  channels?: {
    domains?: Record<DomainId, { mail?: Record<string, MailAccountStatus>; [extra: string]: unknown }>;
    [extra: string]: unknown;
  };
}

/** Per-account mail sync status (`GET /api/sources/mail/status`, overview `channels.domains[d].mail[account]`). */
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
export interface RulesResponse { ok: boolean; policy: RulesPolicy; buckets: BucketsConfig; buckets_version: string; recent_chats: RecentChat[]; error?: string; }
export interface ClassifyResult {
  ok: boolean; bucket: string | null; domain: DomainId | null; matched_keyword: string | null;
  ignored: boolean; denied: boolean; mention_only: boolean;
  also_matched?: { bucket: string; domain: DomainId | string; matched_keyword: string }[]; error?: string;
}

// 域与数据源 (GET/POST /api/config) + Shared WeChat channel parameters
export interface DomainConfig {
  id: DomainId; label: string; short_label: string; brief_tag: string; aliases: string[];
  color: string; inbox_dir: string; isolation: "strict" | "normal"; work: boolean;
  is_default: boolean; description: string;
  /** Runs bound to this domain may read the system calendar; when no domain sets it, only the default domain may. */
  calendar?: boolean; [extra: string]: unknown;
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
export interface CollectorSchemaEntry { label: string; fields: CollectorField[]; }
export type SourcesConfig = Record<DomainId, Record<string, Record<string, unknown>>>;
export interface DomainUsage { todo_items: number; todo_open: number; buckets: string[]; feishu_streams: number | string[]; recent_messages: number; spellings_in_use: string[]; }
export interface ConfigVersions { domains: string; sources: string; buckets: string; policy: string; }

export type WechatFieldType = "bool" | "int" | "enum";
export interface WechatFieldOption { value: string; label: string; }
export interface WechatField { key: string; type: WechatFieldType; label: string; default?: boolean | number | string; placeholder?: string; help?: string; options?: WechatFieldOption[]; }
export interface WechatSchema { label: string; fields: WechatField[]; }
export type WechatConfig = Record<string, unknown>;
export type WechatPatch = Record<string, unknown>;

export interface ConfigResponse {
  ok: boolean; versions: ConfigVersions; domains_source: "file" | "example"; sources_source: "file" | "example" | "missing";
  domains: DomainConfig[]; sources: SourcesConfig; collector_schema: Record<string, CollectorSchemaEntry>;
  reserved_ids: string[]; id_pattern: string; usage: Record<DomainId, DomainUsage>;
  buckets: BucketsConfig; policy: RulesPolicy; buckets_error?: string; policy_error?: string; error?: string;
  /** Optional backend features; `wechat_vault: false` means WeChat is queue-drop only. */
  capabilities?: { wechat_vault?: boolean };
  /** Server runs on the bundled demo root (`zeno-server --demo`); missing on older backends → false. */
  demo?: boolean;
  /** No config/domains.json yet (fresh install); missing on older backends → false. */
  first_run?: boolean;
}
export type ConfigResponseWithWechat = ConfigResponse & { wechat?: WechatConfig; wechat_schema?: WechatSchema };
export type ConfigSaveResult =
  | { ok: true; versions: ConfigVersions; domains: DomainConfig[]; sources: SourcesConfig; buckets?: BucketsConfig; policy?: RulesPolicy; notices: string[] }
  | { ok: false; code: "invalid" | "conflict" | "in_use" | "confirm_required" | string; error: string; field?: string; versions?: ConfigVersions };

export interface ZenoDesktopInfo {
  version: string; platform: string; isPackaged: boolean; isFullScreen?: boolean; shortcut: string;
  launchAtLogin: boolean; closeToTray: boolean; releaseWindowOnHide: boolean; codeDir: string; zenoRoot: string; port: number;
}
export interface ZenoDesktopSettingsPatch { launchAtLogin?: boolean; closeToTray?: boolean; releaseWindowOnHide?: boolean; shortcut?: string; }
export type CalendarPermission = "granted" | "denied" | "not_determined" | "restricted" | "unknown";
export interface CalendarAccessResult { ok: boolean; permission: CalendarPermission; error?: string; }
export interface CalendarStatusResponse { ok: boolean; permission?: CalendarPermission; error?: string; }

export type DraftChannel = "wechat" | "feishu" | "other";
export type DraftStatus = "draft" | "copied" | "discarded";
export interface Draft { id: string; domain: string; channel: DraftChannel; to: string; text: string; intent?: string; todo_id?: string | null; source_ids: string[]; status: DraftStatus; created_at: string; updated_at: string; }

export interface ZenoDesktopBridge {
  platform: string;
  getInfo: () => Promise<ZenoDesktopInfo>;
  updateSettings: (patch: ZenoDesktopSettingsPatch) => Promise<ZenoDesktopInfo>;
  testNotification: () => Promise<{ ok: boolean }>;
  openPath: (kind: "logs" | "workspace") => Promise<{ ok: boolean }>;
  openLocalFile?: (filePath: string, opts?: { reveal?: boolean }) => Promise<{ ok: boolean; path?: string; error?: string }>;
  pickDirectory?: (opts?: { title?: string; defaultPath?: string }) => Promise<{ ok: boolean; canceled?: boolean; path?: string; error?: string }>;
  windowControl?: (action: "minimize" | "maximize" | "close") => Promise<{ ok: boolean }>;
  requestCalendarAccess?: () => Promise<CalendarAccessResult>;
  onAction: (cb: (action: "open-settings") => void) => () => void;
  onFullscreenChange?: (cb: (isFullScreen: boolean) => void) => () => void;
}

// Ask Zeno Chat, Schedules, Task Session Proposals & Settings Panels
export type {
  QuietHoursConfig, ReminderMinLevel, RuntimeSettingsConfig, RuntimeSettingsResponse,
  SchedulesConfig, SettingsExportResponse, SettingsInfoResponse,
} from "./settingsTypes";
export interface ChatToolRecord { id: string; name: string; status: "running" | "complete" | "error" | "pending" | "interrupted"; summary?: string; arguments?: Record<string, unknown>; }
export interface DomainRepo { name: string; path: string; exists: boolean; is_git: boolean; default_branch?: string | null; keywords: string[]; cnb_repo?: string | null; source: string; }

export interface RunnerCapabilities {
  id: string; label: string; manages_worktree: boolean; supports_followup: boolean;
  supports_design_mode: boolean; supports_model_catalog: boolean; supports_open_external: boolean;
  worktree_root?: string | null;
}
export type RunnerPermissionMode = "sandbox" | "full_access";
export interface RunnerSummary {
  id: string; label: string; active: boolean; available: boolean; error?: string | null;
  builtin: boolean; capabilities: RunnerCapabilities;
  /** Effective: Ask Zeno may start chat sub-agents on this runner (config + defaults + permission mode). */
  allow_spawn?: boolean;
  /** Configured execution permission mode for sandbox-capable built-in runners (`codex`, `agy`). */
  permission_mode?: RunnerPermissionMode | null;
}
export interface ExternalRunnerConfig {
  command: string; args?: string[]; env?: Record<string, string>; label?: string | null;
  start_timeout_secs?: number | null; allow_spawn?: boolean;
}
export interface RunnersConfigResponse {
  ok: boolean; active: string; timeout_secs: number;
  runners_config?: Record<string, Record<string, unknown>>;
  external: Record<string, ExternalRunnerConfig>;
  runners: RunnerSummary[];
}

export interface RunnerModelOptionDesc { id: string; label: string; values: string[]; default?: string | null; }
export interface RunnerModelEntry { id: string; label: string; option?: RunnerModelOptionDesc | null; }
export interface RunnerProviderOption { id: string; driver: string; label: string; models: RunnerModelEntry[]; }
/** Where a card's model came from (design task-sessions.md §16); absent on older cards. */
export type ModelSource = "explicit" | "type_default" | "global_default" | "runner_default";
/** What a card of a task type gets when it names no model (empty provider / model ⇒ runner default). */
export interface TaskModelPreview { provider: string; model: string; options: Record<string, string>; source: ModelSource; }
export interface RunnerModelsResponse {
  ok: boolean; runner_available: boolean; runner_id?: string; capabilities?: RunnerCapabilities | null;
  default?: { provider: string; model: string; options?: Record<string, string> } | null;
  providers: RunnerProviderOption[]; error?: string;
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
  /** Optional per-card permission override (`"sandbox"` | `"full_access"`); empty follows the runner default. */
  permission_mode?: RunnerPermissionMode | "";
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
  source_id?: string; attachment_id?: string; source_kind?: "mail" | "feishu" | "wechat";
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
  worktree_path?: string | null; verification_state?: VerificationState | null;
  verification_verdict?: "pass" | "pass_with_notes" | "block" | null; risk_tier?: RiskTier | null;
  design_phase?: DesignPhase | null; design_warning?: string | null;
  /** Session folder prepared at approval (task-session cards). */
  session_dir?: string | null; delivery?: TaskDelivery | null; workspace_reclaimed_at?: string | null;
}

// Coding Loop verification (质检与交付)
export type VerificationState =
  | "queued" | "collecting_diff" | "running_gates" | "running_review" | "building_delivery"
  | "passed" | "passed_with_notes" | "skipped_no_diff" | "needs_fix"
  | "dispatching_fix" | "waiting_session"
  | "ready" | "blocked" | "escalated" | "error";
export type RiskTier = "T0" | "T1" | "T2" | "T3";
export interface DiffFileStat { path: string; insertions: number | null; deletions: number | null; }
export interface DirtyFile { path: string; code: string; }
export interface GateResult {
  name: string; cmd: string[]; exit_code: number | null; duration_ms: number; passed: boolean; timed_out: boolean;
  skipped: boolean; skip_reason?: string | null; summary: string; tail_log: string; source: "config" | "auto";
  /** Only "failed" blocks delivery; timed_out / inconclusive (exit 127, deps missing) cap the verdict at pass_with_notes. */
  status: "passed" | "failed" | "timed_out" | "inconclusive" | "skipped";
}
export interface PausedGate { name: string; cmd: string[]; reason: string; }
export interface VerificationRound {
  round: number; started_at: string; finished_at?: string | null; base_sha?: string | null; head_sha?: string | null;
  diff: { files: DiffFileStat[]; total_files: number; insertions: number; deletions: number };
  dirty_files: DirtyFile[]; diff_hash?: string | null; gates: GateResult[]; paused_gates: PausedGate[];
  /** Notes on how the gates ran (e.g. a gate skipped because a tool is missing); any note keeps the conclusion off `pass`. */
  gate_notes?: string[];
  failure_fingerprint?: string | null; fix_dispatched_at?: string | null;
  risk_tier?: RiskTier | null; spread_alert?: string | null; auto_dispatched?: boolean;
  /** Non-code card: deterministic hard fails of this round. */
  hard_fails?: HardFail[];
  /** Non-code card: manifest version (`receipt.delivery.round`) the round checked. */
  delivery_round?: number | null;
}
export type HardFail = "missing_delivery_md" | "external_action_claim";
/** An owner dismiss / send-back action with its optional note (feedback for lesson drafting). */
export interface VerificationNote { action: "dismiss" | "fix"; note: string; at: string; round: number; }
export interface PrDraft { title: string; base: string; head: string; body: string; }
export interface VerificationDelivery {
  /** `unverified`: gates paused (the change modified build/test scripts) or none available for a non-empty diff. */
  conclusion: "pass" | "pass_with_notes" | "unverified" | "no_diff" | "unverifiable" | "blocked" | "escalated" | "dismissed" | "error";
  headline: string; summary_markdown: string;
  pr_draft?: PrDraft | null; reply_draft_id?: string | null; reply_draft_text?: string | null;
  reply_draft_error?: string | null; warnings: string[]; generated_at: string;
}
/** The session's own final report (`session`) or a non-code card's DELIVERY.md (`delivery_md`); redacted markdown. */
export interface SessionSummary { source: "session" | "delivery_md"; text: string; }
export interface VerificationRecord {
  /** `general` = non-code review of a session-folder card's deliverables; empty / `code` = git snapshot + gates. */
  kind?: "code" | "general" | "";
  notes?: VerificationNote[];
  proposal_id: string; domain: string; todo_id?: string | null; repo_name: string; repo_path: string;
  worktree_path?: string | null; branch?: string | null; base_ref?: string | null; runner_id: string; session_id: string;
  mode: "advisory" | "active"; state: VerificationState; risk_tier?: RiskTier | null; risk_reasons: string[];
  current_round: number; max_fix_rounds: number; budget_started_at: string; llm_calls: number;
  trust_modified_scripts: boolean; dismissed: boolean; trigger: "auto" | "manual" | "rework";
  rounds: VerificationRound[]; delivery?: VerificationDelivery | null; last_error?: string | null;
  session_summary?: SessionSummary | null;
  created_at: string; updated_at: string;
}
export interface VerificationResponse {
  ok: boolean; error?: string; enabled: boolean; general_enabled?: boolean; mode: "advisory" | "active"; verification: VerificationRecord | null;
  can_fix: boolean; fix_block_reason: string | null; can_dismiss: boolean;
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
  /** Full-auto mode: who started it, its auto state and queue times, and why it was left manual. */
  approved_by?: "owner" | "auto" | null; auto_state?: AutoState | null;
  queued_at?: string | null; dequeued_at?: string | null; auto_stopped_at?: string | null; auto_note?: string | null;
  /** Queued full-auto card held until its attachments arrive (WeChat files not downloaded yet / picks to make). */
  waiting_inputs?: WaitingInputs | null;
  /** Ask Zeno chat sub-agent (`created_by: "ask_zeno_spawn"`): the chat and run that spawned it. */
  spawn?: { chat_session: string; run_id: string; followup_at?: string | null; reported?: boolean } | null;
  /** Owner-approved Ask Zeno task-session card follow-up state. */
  chat_followup?: { chat_session: string; followup_at?: string | null; reported?: boolean } | null;
}
export interface WaitingInputs { files: string[]; picks?: string[]; since: string; }
export type AutoState = "queued" | "started" | "stopped" | "manual";
export type TaskGroupStatus = "pending" | "running" | "partial" | "summarizing" | "done" | "cancelled";
export type TaskGroupReviewState = "approved_pending" | "not_approved" | "started" | "start_failed" | "finished" | "skipped";
export interface TaskGroupChildResult { id: string; ok: boolean; status: string; code?: string | null; error?: string | null; }
export interface TaskGroup {
  id: string; domain: DomainId; goal: string; session_id?: string | null; todo_id?: string | null;
  children: string[]; review_id?: string | null; status: TaskGroupStatus;
  summary?: string | null; summary_by?: "fast_brain" | "fallback" | null;
  review_state?: TaskGroupReviewState | null; review_error?: string | null; results?: TaskGroupChildResult[];
  created_at: string; updated_at: string; approved_at?: string | null; finished_at?: string | null;
  rejected_at?: string | null; reject_reason?: string | null;
  /** Domain of every card by id (`domain` is `"all"` when they span several). */
  card_domains?: Record<string, DomainId>; todo_domain?: DomainId | null; inferred_domain?: boolean;
}
/** `GET /api/task_groups` shape: the group with its cards (children in order, optional review card). */
export interface TaskGroupView { group: TaskGroup; children: ActionProposal[]; review?: ActionProposal | null; }
export interface DesignResponse { ok: boolean; design_phase: DesignPhase | null; plan: string | null; design_warning: string | null; }
export type EscalationReason = "round_cap" | "same_error" | "spread" | "budget" | "timeout" | "other";
export interface LoopRate { rate: number | null; }
export interface LoopStats {
  verifications: number; rounds: number;
  first_pass: LoopRate & { passed: number; total: number };
  rework: LoopRate & { converged: number; total: number };
  dismissed: number; avg_duration_s: number | null;
  escalations: Record<EscalationReason, number>;
  by_tier: Record<RiskTier, number>;
}
/** `config/events.json` → `coding_loop`, the keys the console edits (`repos: null` ⇒ every repository). */
export interface CodingLoopConfig {
  enabled: boolean; domains: string[]; exclude_domains: string[]; repos: string[] | null;
  max_fix_rounds: number; budget_minutes: number;
  notify_on_harvest: boolean; auto_draft_reply: boolean;
  /** Non-code (session-folder) review; independent of the code loop's domain scope. */
  general: CodingLoopGeneralConfig;
  /** Full-auto mode per domain (absent domain ⇒ manual). */
  auto_mode: AutoModeConfig;
  /** Legacy runner-independent default models (design task-sessions.md §16); used for a runner without its own entry. */
  models: TaskModelsConfig;
  /** Default models per task runner id; an entry is authoritative for its runner (absent on older backends). */
  models_by_runner?: Record<string, RunnerTaskModels>;
  /** Triage auto-drafting of task-session cards, code and non-code (`config/events.json` → `auto_session_proposals`). */
  auto_draft: AutoDraftConfig;
}
/** `domains: ["*"]` ⇒ every domain; `expire_days: 0` ⇒ unapproved cards never expire. */
export interface AutoDraftConfig {
  enabled: boolean; domains: string[]; exclude_domains: string[]; expire_days: number; notify: boolean;
}
/** One saved default model (`options` like a card's `model_options`). */
export interface TaskModelSel { provider: string; model: string; options?: Record<string, string>; }
/** `null` follows the next layer (type ⇒ global ⇒ runner); `"runner_default"` (type rows only) stops at the runner's default. */
export type TypeModelValue = TaskModelSel | "runner_default" | null;
export interface TaskModelsConfig { default: TaskModelSel | null; code: TypeModelValue; general: TypeModelValue; }
/** One runner's saved defaults (`coding_loop.models_by_runner.<runner id>`). */
export interface RunnerTaskModels extends TaskModelsConfig { updated_at?: string; }
export type AutoDomainMode = "manual" | "auto";
export interface AutoModeConfig { domains: Record<string, AutoDomainMode>; max_running: number; paused: boolean; }
export interface AutoQueueItem { domain: DomainId; id: string; title: string; group_id?: string | null; queued_at: string; waiting_inputs?: WaitingInputs | null; spawn?: boolean; }
export interface AutoModeStatus {
  paused: boolean; max_running: number; running: number; queued: number; waiting?: number; queue: AutoQueueItem[];
}
export interface CodingLoopGeneralConfig {
  enabled: boolean; domains: string[]; exclude_domains: string[]; auto_rework: boolean; max_input_mb: number; max_delivery_mb: number;
}
export type CodingLoopPatch = Partial<Omit<CodingLoopConfig, "general" | "auto_mode" | "models" | "models_by_runner" | "auto_draft">> & {
  general?: Partial<CodingLoopGeneralConfig>; auto_mode?: Partial<AutoModeConfig>;
  /** Replaces the named runners' entries (all three keys each); the legacy `models` block is no longer written. */
  models_by_runner?: Record<string, Partial<TaskModelsConfig>>;
  auto_draft?: Partial<AutoDraftConfig>;
};
export interface CodingLoopRepo { path: string; name: string; domains: string[]; auto_rework: boolean; }
export interface CodingLoopConfigResponse {
  ok: true; config: CodingLoopConfig; version: string;
  limits: Record<"max_fix_rounds" | "budget_minutes" | "general.max_input_mb" | "general.max_delivery_mb"
    | "auto_mode.max_running"
    | "auto_draft.expire_days", { min: number; max: number }>;
  repos: CodingLoopRepo[];
  auto_status?: AutoModeStatus;
  /** Keys of the active runner's effective defaults it no longer lists (the console recomputes this client-side). */
  stale_models?: ("default" | TaskType)[];
}
export interface LoopMetricsResponse { ok: true; days: number; total: LoopStats; by_domain: Record<string, LoopStats>; }

export interface ChatTriageRef { date: string; keys: string[]; }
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
/** State of a chat sub-agent (a task session `zeno_spawn_agent` started without approval); `GET /api/chat/spawns`. */
export type SpawnState = "queued" | "running" | "completed" | "failed" | "cancelled" | "not_started" | "stopped" | "expired";
/** A sub-agent on a spawning reply (`state` unset) or on a `subagent_report` record (terminal `state`). */
export interface SpawnItem { proposal_id: string; domain: DomainId; title: string; state?: SpawnState; }
/** One child of `GET /api/chat/spawns?session_id=&run_id=`; `reason` is set for `not_started` / `stopped`. */
export interface SpawnChild {
  proposal_id: string; domain: DomainId; title: string; state: SpawnState; reason?: string | null;
  started_at?: string | null; finished_at?: string | null; latest_text?: string | null;
  /** When a follow-up turn reported this child (null until then). */
  followup_at?: string | null;
}
export interface ChatRecord {
  /** `subagent_report`: the stored "user side" of a sub-agent follow-up turn (content = digest of the batch). */
  role: "user" | "assistant" | "system_event" | "subagent_report"; content: string; at: string; engine?: string; model?: string;
  attachments?: ChatAttachmentMeta[];
  tool_calls?: ChatToolRecord[]; proposal_ids?: string[]; proposals?: ActionProposal[]; drafts?: Draft[];
  group_ids?: string[]; task_groups?: TaskGroupView[];
  duration_seconds?: number; cancelled?: boolean; error?: string; usage?: TokenUsage;
  channel?: string; event_kind?: string; event_domain?: string; event_ref?: string; triage?: ChatTriageRef;
  /** A message the owner inserted into the following assistant reply while it ran; `steer_at` = char offset in that reply. */
  steer?: boolean; steer_at?: number;
  /** Run of a reply that started sub-agents, or the batch a `subagent_report` record reports on. */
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
  running?: boolean; pending_permission?: boolean; queue_count?: number;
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

export interface ChatPermissionRequestEvent { request_id: string; tool: string; title: string; full_input: string; allow_session_available: boolean; allow_session_label: string; expires_in_seconds: number; }
export type ChatPermissionDecision = "allow_once" | "allow_session" | "deny";
export type ChatPermissionStatus = ChatPermissionDecision | "expired";
export interface ChatEnginePref { engine: "local_cli" | "fast_brain"; provider: string; model: string; effort: string; }
export interface ChatEngineOption { engine: "local_cli" | "fast_brain"; provider: string; label: string; installed: boolean; models: string[]; efforts: string[]; configured: boolean; effort_needs_model?: boolean; no_effort_models?: string[]; }
export interface ChatEngines { default: ChatEnginePref | null; options: ChatEngineOption[]; chat_permission_mode?: ChatPermissionMode; }

/** `delivered`: the engine took it into the running reply; `deferred`: too late, queue it; `dropped`: never reached it. */
export type ChatSteerStatus = "delivered" | "deferred" | "dropped";
export type ChatSteerRefusal = "unsupported" | "pending_permission" | "has_pending_approval" | "has_attachments" | "no_active_run" | "deferred" | "steer_limit" | "too_long";
export type ChatSteerResult = { ok: true; steer_id: string; mode: "steer" } | { ok: false; code?: ChatSteerRefusal; error?: string };
/** Who started a chat run: the console, the private Feishu bot, the server-side queue dispatcher, or a sub-agent follow-up. */
export type ChatRunOrigin = "console" | "feishu_bot" | "queue" | "subagents";
/** A follow-up run's user side is the batch report (`role: "subagent_report"`, `text` = digest). */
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
export type ChatStreamEvent =
  | { event: "run_started"; data: ChatRunStarted }
  | { event: "meta"; data: { session_id: string; domain: DomainScope; engine: string; model: string; engine_pref?: ChatEnginePref; engine_notice?: string; chat_permission_mode?: ChatPermissionMode } }
  | { event: "tool"; data: { id?: string; name: string; status: "running" | "done"; ok?: boolean; summary?: string; arguments?: Record<string, unknown> } }
  | { event: "proposal"; data: ActionProposal }
  | { event: "task_group"; data: TaskGroupView }
  | { event: "draft"; data: Draft }
  | { event: "permission_request"; data: ChatPermissionRequestEvent }
  | { event: "permission_resolved"; data: { request_id: string; decision: ChatPermissionStatus } }
  | { event: "delta"; data: { text: string } }
  | { event: "steer"; data: { steer_id: string; status: ChatSteerStatus; steer_at?: number } }
  /** The reply started a sub-agent (no `proposal` frame follows for it). */
  | { event: "spawn"; data: { proposal_id: string; domain: DomainId; title: string; state: "queued"; status: ProposalStatus; run_id: string } }
  | { event: "done"; data: {
      ok: true; session_id?: string; domain: DomainScope; engine: string; model: string; full_text: string; proposals?: ActionProposal[]; drafts?: Draft[];
      task_groups?: TaskGroupView[];
      duration_seconds: number; cancelled?: boolean; usage?: TokenUsage; user_attachments?: ChatAttachmentMeta[];
      steers?: Array<{ steer_id: string; text: string; steer_at: number }>; undelivered_steers?: Array<{ steer_id: string; status: ChatSteerStatus }>;
      run_id?: string; spawns?: SpawnItem[];
    } }
  | { event: "error"; data: { ok: false; error: string; code?: string; run_id?: string; spawns?: SpawnItem[] } };
/** A parsed SSE frame; `seq` comes from the `id:` line (or `data.seq`) on backends with run reattach. */
export type ChatStreamFrame = ChatStreamEvent & { seq?: number };

declare global {
  interface Window { zenoDesktop?: ZenoDesktopBridge; }
}
