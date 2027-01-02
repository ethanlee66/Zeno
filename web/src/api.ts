import type {
  ActionProposal, AttachmentNote, BotConfig, DesignResponse, BotConfigResponse, BrainConfig, BrainSettingsResponse, BrainTestResponse, EngineConnection,
  CalendarStatusResponse, CodingLoopConfigResponse, CodingLoopPatch, ChatEnginePref, ChatEngines,
  ChatActiveRun, CodeChangesResponse, DiffHunk, ChatPermissionDecision, ChatPermissionMode, ChatQueue, ChatRecord, ChatSession, ChatSessionSummary, ChatSteerResult, ChatStreamFrame, ChatUploadedAttachment, ClassifyResult, ConfigResponse,
  ConfigSaveResult, ConfigVersions, ConnectionPayload, MergeRequest, MergeResponse, DomainConfig, DomainId, DomainRepo, RepoPayload, DomainScope, DomainsResponse,
  Draft, DraftStatus, EvolutionProposal, FastBrainConfig, FilePreviewResponse, FilePreviewTarget, HealthAlert, HistorySearchHit, HookRule, HooksConfigResponse,
  LocalSkillDoc, MailAccountStatus, MessageContextResponse, OverviewResponse, OverviewStatus, PersonasConfig, PersonasConfigResponse, PluginInspection, SpawnRow, ChildView, DispatchView,
  RemoteCheckChannel, RemoteCheckResponse, RemoteConfig, RemotePairingResponse, RemoteScope, RemoteStatusResponse, RemoteTailscaleResponse,
  RemoteTailscaleServeResponse,
  ExternalRunnerConfig, RulesPolicy, RulesResponse, RunnerModelsResponse, RunnersConfigResponse, RuntimeSettingsConfig, RuntimeSettingsResponse, ScheduledTask, ScheduledTaskPayload, SchedulesConfig, SessionQueuedTurnView, SessionQueueView, SettingsExportResponse, SettingsInfoResponse, TaskInputRef, TodoArtifactDoc, TodoCard, WorkspaceKind,
  HtmlViewPage, HtmlViewQuery, TodoWriteResult, UsageBreakdownResponse, UsageRange, WechatChatsResponse, WechatPatch, WechatPluginCheck, WechatPluginInstalled, WechatRoutingEntry,
  WechatRoutingSuggestRequest, WechatRoutingSuggestResponse,
} from "./types";
import type { SessionEventsResponse } from "./sessionDetailTypes";
import { getLocale, tr, type Messages } from "./i18n";
import { polledLoader } from "./utils/polled";
import { scopeFields, type SessionScope } from "./utils/sessionScope";

export class ApiError extends Error {
  status: number;
  data: unknown;
  /** Machine error code from the response body (`{ error, code }`), when the backend sent one. */
  code?: string;
  constructor(message: string, status: number, data: unknown) {
    super(message);
    this.name = "ApiError";
    this.status = status;
    this.data = data;
    const code = (data as { code?: unknown } | null)?.code;
    if (typeof code === "string" && code) this.code = code;
  }
}

type ErrorCode = keyof Messages["errors"]["codes"];
const isKnownCode = (code: unknown): code is ErrorCode => typeof code === "string" && Object.prototype.hasOwnProperty.call(tr().errors.codes, code);
/** Codes whose `error` names what to fix, so a translation must not hide it. */
const DETAIL_CODES: ReadonlySet<unknown> = new Set(["invalid_draft"]);
const HAS_CJK = /[\u3400-\u9fff]/;

/**
 * User-facing text for a backend error body `{ error?, code? }`. A known `code` is translated via the `errors`
 * namespace when the body has no `error`, or when the UI is not zh-CN and `error` is still Chinese (an older or
 * non-localized backend); `DETAIL_CODES` keep `error` behind the translation. Otherwise `error` is shown as-is (it is usually more specific), then `fallback`.
 */
export function apiErrorText(data: unknown, fallback: string): string {
  const body = (data && typeof data === "object" ? data : {}) as { error?: unknown; code?: unknown };
  const error = typeof body.error === "string" && body.error ? body.error : "";
  if (isKnownCode(body.code) && (!error || (getLocale() !== "zh-CN" && HAS_CJK.test(error)))) {
    const text = tr().errors.codes[body.code];
    return error && DETAIL_CODES.has(body.code) ? `${text}: ${error}` : text;
  }
  return error || fallback;
}

type QueryParams = Record<string, string | number | boolean | undefined>;
/** Endpoint label key (errors.endpoints) used in the "<label> unavailable" message. */
type EndpointKey = keyof Messages["errors"]["endpoints"];
type OkErr = { ok: boolean; error?: string };
type KeychainRes = OkErr & { keychain_service: string; configured: boolean; username?: string };

function withQuery(url: string, params?: QueryParams): string {
  if (!params) return url;
  const sp = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) if (v !== undefined && v !== "") sp.set(k, String(v));
  const qs = sp.toString();
  return qs ? `${url}?${qs}` : url;
}

function requireOk<T>(data: T | null, what: EndpointKey): T {
  if (!data || typeof data !== "object") throw new ApiError(tr().errors.unavailable(tr().errors.endpoints[what]), 0, data);
  return data;
}

async function jsonFetch<T>(url: string, init?: RequestInit): Promise<T> {
  const res = await fetch(url, { headers: { "Content-Type": "application/json" }, ...init });
  const data = await res.json().catch(() => null);
  if (!res.ok) throw new ApiError(apiErrorText(data, tr().errors.http(res.status)), res.status, data);
  return data as T;
}

const get = async <T,>(url: string, params?: QueryParams, what?: EndpointKey, signal?: AbortSignal): Promise<T> => {
  const data = await jsonFetch<T | null>(withQuery(url, params), signal ? { signal } : undefined);
  return what ? requireOk(data, what) : (data as T);
};

const post = async <T,>(url: string, body?: unknown, what?: EndpointKey, signal?: AbortSignal): Promise<T> => {
  const data = await jsonFetch<T | null>(url, { method: "POST", body: JSON.stringify(body ?? {}), signal });
  return what ? requireOk(data, what) : (data as T);
};

async function rawPost(url: string, body: unknown) {
  const res = await fetch(url, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
  return { res, data: await res.json().catch(() => null) };
}

// ---------------- Overview, Todos & Config ----------------

const pollError = (body: unknown, status: number) => new ApiError(apiErrorText(body, tr().errors.http(status)), status, body);
/** Pass `true` after a change, see {@link polledLoader}. */
export const fetchOverview = polledLoader<OverviewResponse>("/api/overview", pollError);
export const fetchOverviewStatus = polledLoader<OverviewStatus>("/api/overview/status", pollError);
export const fetchDomains = () => get<DomainsResponse>("/api/domains");
export const triggerSync = (only = "all") => post<OkErr & { duration_seconds?: number; busy?: boolean; stderr?: string }>("/api/sync", { only });
export const toggleTodo = (payload: { domain: DomainId; id: string; version: string }) => post<TodoWriteResult>("/api/todos/toggle", payload);
export const updateTodo = (payload: {
  domain: DomainId; id: string; version: string; done?: boolean; due?: string | null;
  snooze?: string | null; rejected?: boolean; move_to_section?: "triage" | "active" | "later" | "done";
}) => post<TodoWriteResult>("/api/todos/update", payload);
export const addTodo = (payload: { domain: DomainId; section: "triage" | "active" | "later"; priority: "P0" | "P1" | "P2" | ""; text: string; due?: string }) =>
  post<{ ok: boolean; line: number }>("/api/todos/add", payload);
export const fetchTodoCard = (domain: DomainId, todoId: string, signal?: AbortSignal) =>
  get<OkErr & { card: TodoCard | null }>("/api/todos/card", { domain, todo_id: todoId }, "todoCard", signal);
export const runCatchup = (dryRun = true) => post<{ ok: boolean; stdout: string; stderr: string }>("/api/catchup", { dry_run: dryRun });
export const runAiTriage = (force = true, dryRun = false) =>
  post<OkErr & { async?: boolean; busy?: boolean; mode?: string; provider?: string; force?: boolean; dry_run?: boolean; stdout?: string; stderr?: string }>(
    "/api/triage/run", { force, dry_run: dryRun }
  );
export const fetchMessageContext = (domain: DomainId, id: string) => get<MessageContextResponse>("/api/message/context", { domain, id }, "messageContext");
export const fetchWechatChats = () => get<WechatChatsResponse>("/api/wechat/chats", undefined, "recentChats");
export const fetchRules = () => get<RulesResponse>("/api/rules", undefined, "recentChats");
export const classifyChat = (payload: { chat_name: string; content?: string }, signal?: AbortSignal) =>
  post<ClassifyResult>("/api/rules/classify", payload, "rulesTest", signal);
export const suggestWechatRouting = (payload: WechatRoutingSuggestRequest, signal?: AbortSignal) =>
  post<WechatRoutingSuggestResponse>("/api/wechat/routing/suggest", payload, "wechatSuggest", signal);
/** Stops a running suggestion on the server; aborting the request alone would leave the AI engine running. */
export const cancelWechatSuggest = (runId: string) => post<{ ok: boolean; cancelled: boolean }>("/api/wechat/routing/suggest/cancel", { run_id: runId });
export const fetchWechatPlugin = () => get<{ ok: boolean; installed: WechatPluginInstalled | null }>("/api/wechat/plugin", undefined, "wechatPlugin");
/** Runs the installed collector plugin's self-check with unsaved options. */
export const checkWechatPlugin = (options: Record<string, string>) =>
  post<{ ok: boolean; check: WechatPluginCheck | null; error: string | null }>("/api/wechat/plugin/test", { options }, "wechatPlugin");
export const uninstallWechatPlugin = () => post<{ ok: boolean; installed: null }>("/api/wechat/plugin/uninstall", {}, "wechatPlugin");
/** Checks a plugin package without storing or running anything. */
export const inspectWechatPlugin = (file: File) => uploadPlugin<PluginInspection>("/api/wechat/plugin/inspect", file);
/** Installs the package the owner confirmed; `sha256` is the value the confirmation showed. */
export const installWechatPlugin = (file: File, sha256: string) =>
  uploadPlugin<{ installed: WechatPluginInstalled; check: WechatPluginCheck }>(`/api/wechat/plugin/install?sha256=${encodeURIComponent(sha256)}`, file);

async function uploadPlugin<T>(url: string, file: File): Promise<T> {
  const t = tr().plugins.drop;
  let res: Response;
  try {
    res = await fetch(url, { method: "POST", headers: { "Content-Type": "application/octet-stream" }, body: file });
  } catch {
    // The browser reads the file while sending. Moved or changed on disk since it was dropped, it can't be read any more.
    const readable = await file.slice(0, 1).arrayBuffer().then(() => true, () => false);
    throw new ApiError(readable ? t.unreachable : t.fileChanged, 0, null);
  }
  const data = await res.json().catch(() => null);
  if (!res.ok || !data?.ok) throw new ApiError(apiErrorText(data, res.status === 413 ? t.tooBig : tr().errors.http(res.status)), res.status, data);
  return data as T;
}
export const fetchConfig = () => get<ConfigResponse>("/api/config", undefined, "config");

export async function saveConfig(payload: {
  domains?: DomainConfig[]; connections?: ConnectionPayload[]; wechat_routing?: WechatRoutingEntry[]; wechat?: WechatPatch; repos?: RepoPayload[];
  policy?: Partial<RulesPolicy>; expected_versions: Partial<ConfigVersions>; confirm_default_change?: boolean;
}): Promise<ConfigSaveResult> {
  const { res, data } = await rawPost("/api/config", payload);
  if (data && typeof data === "object" && typeof data.ok === "boolean" && (data.ok || typeof data.code === "string")) return data as ConfigSaveResult;
  throw new ApiError(apiErrorText(data, tr().errors.http(res.status)), res.status, data);
}

/** Merge a workspace into another one (dry run or apply). Refusals come back as `{ok: false, code, reasons?}`. */
export async function mergeWorkspace(payload: MergeRequest): Promise<MergeResponse> {
  const { res, data } = await rawPost("/api/config/merge", payload);
  if (data && typeof data === "object" && typeof data.ok === "boolean" && (data.ok || typeof data.code === "string")) return data as MergeResponse;
  throw new ApiError(apiErrorText(data, tr().errors.http(res.status)), res.status, data);
}

export const openLocalFileApi = (path: string, reveal = false) =>
  post<OkErr & { path?: string; reveal?: boolean }>("/api/files/open", { path, reveal }, "openLocalFile");

// ---------------- Brain & Usage ----------------

export const fetchBrainSettings = () => get<BrainSettingsResponse>("/api/brain", undefined, "brain");

export async function saveBrainSettings(payload: { config: BrainConfig; expected_version: string }) {
  const { res, data } = await rawPost("/api/brain", payload);
  if (data && typeof data === "object" && typeof data.ok === "boolean") {
    return data as OkErr & { code?: string; version?: string; config?: BrainConfig; providers?: BrainSettingsResponse["providers"]; fast_key_configured?: boolean };
  }
  throw new ApiError(apiErrorText(data, tr().errors.http(res.status)), res.status, data);
}

export async function updateChatPermissionMode(mode: ChatPermissionMode): Promise<OkErr & { mode?: ChatPermissionMode; code?: string; unsupported?: boolean }> {
  for (let attempt = 0; attempt < 2; attempt++) {
    const current = await fetchBrainSettings();
    const res = await saveBrainSettings({ expected_version: current.version, config: { ...current.config, chat_permission_mode: mode } });
    if (res.ok && res.config) {
      if (res.config.chat_permission_mode !== mode) {
        return { ok: false, unsupported: true, error: tr().errors.chatPermission.unsupported };
      }
      return { ok: true, mode: res.config.chat_permission_mode };
    }
    if (res.code === "conflict" && attempt === 0) continue;
    return { ok: false, code: res.code, error: apiErrorText(res, tr().errors.chatPermission.saveFailed) };
  }
  return { ok: false, code: "conflict", error: tr().errors.chatPermission.conflict };
}

export async function fetchUsageBreakdown(range: UsageRange) {
  const data = await get<UsageBreakdownResponse | null>("/api/usage/breakdown", { range });
  if (!data || typeof data !== "object" || !Array.isArray(data.rows)) throw new ApiError(tr().errors.usageUnavailable, 0, data);
  return data;
}

export const testBrainSettings = (config?: BrainConfig) => post<BrainTestResponse>("/api/brain/test", config ? { config } : {});
export const dismissHealthAlert = (key: string) => post<OkErr & { dismissed?: string; alerts?: HealthAlert[] }>("/api/health/dismiss", { key });
export const saveFastBrainKey = (payload: { keychain_service?: string; api_key?: string; clear?: boolean }) =>
  post<OkErr & { keychain_service?: string; key_configured?: boolean }>("/api/brain/fast-key", payload);
type EngineConnections = OkErr & { engines: EngineConnection[] };
export const fetchEngineConnections = (signal?: AbortSignal) => get<EngineConnections>("/api/brain/connect", undefined, "brain", signal);
/** Downloads the engine if it is missing and signs in; the answer comes at once, the job goes on. */
export const connectEngine = (id: EngineConnection["id"], cancel = false) => post<OkErr & { engine: EngineConnection }>("/api/brain/connect", { id, cancel }, "brain");
export const testFastBrain = (fastBrain?: FastBrainConfig) => post<BrainTestResponse>("/api/brain/fast/test", fastBrain ? { fast_brain: fastBrain } : {});

// ---------------- Source Discovery & Keychain ----------------

export interface LarkProfileInfo { name: string; brand: string; authenticated: boolean; user_name: string; token_status: string; }
export interface WecomProfileInfo { name: string; authenticated: boolean; bot_id: string; status: string; }
export interface SourceDiscovery {
  ok: boolean; macos: boolean; keychain_supported?: boolean; lark_cli: { installed: boolean; profiles: LarkProfileInfo[] };
  wecom_cli?: { installed: boolean; profiles: WecomProfileInfo[] };
  gh: { installed: boolean; authenticated: boolean }; github_device_flow_ready?: boolean;
  git_credentials?: { cnb: boolean; github: boolean };
  git_remotes?: { gitlab_hosts: string[]; cnb_repos: string[]; github_repos: string[] };
  keychain: Record<string, boolean>;
}
export interface FeishuChatItem { chat_id: string; name: string; chat_type: string; }
export interface GithubDeviceStartResponse {
  ok: boolean; client_id: string; device_code: string; user_code: string; verification_uri: string; expires_in: number; interval: number; error?: string;
}

export const discoverSources = (services: string[] = []) => get<SourceDiscovery>("/api/sources/discover", services.length ? { services: services.join(",") } : undefined);
export const getSourceKeychainStatus = (service: string) => get<KeychainRes>("/api/sources/keychain", { service });
export const saveSourceKeychainToken = (payload: { keychain_service: string; token?: string; clear?: boolean }) => post<KeychainRes>("/api/sources/keychain", payload);
/** Tests a draft collector config. `primary: false` (an extra connection) makes the server use only its own credential. */
export const testSourceCollector = (type: string, config: Record<string, unknown>, primary?: boolean) =>
  post<OkErr & { message?: string }>("/api/sources/test", primary === false ? { type, config, primary } : { type, config });
/** Tests one stored connection (sources.json v2) by id; the server uses its saved config and credentials. */
export const testSourceConnection = (connection_id: string) => post<OkErr & { message?: string }>("/api/sources/test", { connection_id });
export type MailTestResult = OkErr & { message?: string; code?: string; detail?: string; retry_after?: number; field?: string };
/** Tests one mail account: a draft `account` object or a saved `account_id`. Never sends a password. */
export const testMailAccount = (payload: { domain: DomainId; account?: Record<string, unknown>; account_id?: string }) =>
  post<MailTestResult>("/api/sources/test", { type: "mail", ...payload });
export const fetchMailStatus = (domain: DomainId) =>
  get<{ ok: boolean; domain: DomainId; accounts: Record<string, MailAccountStatus> }>("/api/sources/mail/status", { domain });
export const fetchFeishuChats = (profile: string) => post<OkErr & { chats: FeishuChatItem[] }>("/api/sources/feishu/chats", { profile });
export const startFeishuAuth = (profile: string) =>
  post<OkErr & { profile: string; verification_url: string; device_code: string; user_code?: string }>("/api/sources/feishu/auth-start", { profile });
export const completeFeishuAuth = (profile: string, device_code: string) =>
  post<OkErr & { profile: string; authenticated: boolean; user_name?: string }>("/api/sources/feishu/auth-complete", { profile, device_code });
export const startFeishuInit = (payload: { name?: string; brand?: "feishu" | "lark" } = {}) =>
  post<OkErr & { session_id: string; profile: string; verification_url: string; done?: boolean }>("/api/sources/feishu/init-start", payload);
export const getFeishuInitStatus = (session_id: string) =>
  get<OkErr & { session_id: string; status: "starting" | "pending" | "done" | "error"; profile: string; verification_url: string }>("/api/sources/feishu/init-status", { session_id });
export const startWecomInit = (payload: { profile?: string; config_dir?: string } = {}) =>
  post<OkErr & { session_id: string; profile: string; verification_url: string; done?: boolean }>("/api/sources/wecom/init-start", payload);
export const getWecomInitStatus = (session_id: string) =>
  get<OkErr & { session_id: string; status: "starting" | "pending" | "done" | "error"; profile: string; verification_url: string }>("/api/sources/wecom/init-status", { session_id });
export const importGitCredential = (payload: { type: "cnb" | "gitlab" | "github"; host?: string; keychain_service: string }) =>
  post<KeychainRes>("/api/sources/git/import-credential", payload);
export const importGithubFromGh = (keychain_service: string) => post<KeychainRes>("/api/sources/github/import-gh", { keychain_service });
export const startGithubDeviceFlow = (client_id?: string) => post<GithubDeviceStartResponse>("/api/sources/github/device-start", client_id ? { client_id } : {});
export const pollGithubDeviceFlow = (payload: { client_id: string; device_code: string; keychain_service: string }) =>
  post<OkErr & { status: "authorized" | "pending"; interval?: number; keychain_service?: string; configured?: boolean }>("/api/sources/github/device-poll", payload);

// ---------------- Schedules, Bot, Evolution, Skills, Hooks, Personas ----------------

export const fetchSchedules = () => get<OkErr & { schedules: SchedulesConfig; event_state?: Record<string, string> }>("/api/schedules", undefined, "schedules");
export const saveSchedules = (schedules: SchedulesConfig) => post<OkErr & { schedules: SchedulesConfig }>("/api/schedules", { schedules });
/** Pass `true` after a change, see {@link polledLoader}. */
export const fetchScheduledTasks = polledLoader<OkErr & { tasks: ScheduledTask[] }>("/api/scheduled-tasks", pollError);
type ScheduledTaskRes = OkErr & { task: ScheduledTask };
export const saveScheduledTask = (payload: ScheduledTaskPayload) => post<ScheduledTaskRes>("/api/scheduled-tasks/save", payload, "scheduledTasks");
export const enableScheduledTask = (id: string, enabled: boolean) => post<ScheduledTaskRes>("/api/scheduled-tasks/enable", { id, enabled }, "scheduledTasks");
/** Starts it now; the planned times stay. */
export const runScheduledTask = (id: string) => post<ScheduledTaskRes>("/api/scheduled-tasks/run", { id }, "scheduledTasks");
/** Keeps its topic. */
export const deleteScheduledTask = (id: string) => post<OkErr>("/api/scheduled-tasks/delete", { id }, "scheduledTasks");
export const fetchRuntimeSettings = () => get<RuntimeSettingsResponse>("/api/settings/runtime", undefined, "runtimeSettings");
export const saveRuntimeSettings = (config: Partial<RuntimeSettingsConfig>) => post<RuntimeSettingsResponse>("/api/settings/runtime", { config }, "runtimeSettings");
export const fetchSettingsInfo = () => get<SettingsInfoResponse>("/api/settings/info", undefined, "settingsInfo");
export const fetchSettingsExport = () => get<SettingsExportResponse>("/api/settings/export", undefined, "settingsExport");
export const fetchCodingLoopConfig = () =>
  get<CodingLoopConfigResponse>("/api/coding-loop/config", undefined, "codingLoopConfig");
/** Throws `ApiError` with status 409 when `version` is stale (reload, then edit again). */
export const saveCodingLoopConfig = (patch: CodingLoopPatch, version: string) =>
  post<CodingLoopConfigResponse>("/api/coding-loop/config", { patch, version }, "saveCodingLoopConfig");
export const runRhythm = (kind: "reminders" | "housekeeping", options?: { dry_run?: boolean; skip_sync?: boolean }) =>
  post<OkErr & { async?: boolean; busy?: boolean; stdout?: string; stderr?: string }>("/api/rhythm/run", { kind, ...options });

export const fetchMainChatSession = () => get<{ ok: boolean; session: ChatSession }>("/api/chat/main", undefined, "mainChat");
export const fetchChatSessions = (domain?: DomainScope) =>
  get<{ ok: boolean; sessions: ChatSessionSummary[]; max_concurrent?: number | null }>("/api/chat/sessions", domain ? { domain } : undefined, "chatSessions");
export const fetchChatSession = (id: string) =>
  get<{ ok: boolean; session: ChatSession }>("/api/chat/session", { id }, "chatSession");
export const deleteChatSession = (id: string) =>
  post<{ ok: boolean; id: string }>("/api/chat/session/delete", { id }, "deleteChatSession");
export const renameChatSession = (id: string, title: string) =>
  post<{ ok: boolean; title: string }>("/api/chat/session/rename", { id, title }, "renameChatSession");
export const pinChatSession = (id: string, pinned: boolean) =>
  post<{ ok: boolean; pinned: boolean }>("/api/chat/session/pin", { id, pinned }, "pinChatSession");
/** Main-chat messages older than its live window, oldest first; without `before`, the newest page. */
export const fetchMainChatHistory = (before?: string) =>
  get<{ ok: boolean; messages: ChatRecord[]; next_before: string | null }>("/api/chat/main/history", { limit: "30", ...(before ? { before } : {}) }, "chatHistory");
export const fetchBotConfig = () => get<BotConfigResponse>("/api/bot", undefined, "botConfig");
export const saveBotConfig = (config: BotConfig) => post<OkErr & { config: BotConfig; ready: boolean }>("/api/bot", { config }, "saveBotConfig");
export const testBotPush = () => post<OkErr & { message_id?: string; message?: string }>("/api/bot/test", {}, "botTestCard");

export const approveEvolutionProposal = (id: string, contentHash: string) =>
  post<OkErr & { proposal: EvolutionProposal; applied_path?: string }>("/api/evolution/approve", { id, confirm: true, content_hash: contentHash }, "approveEvolution");
export const rejectEvolutionProposal = (id: string) => post<OkErr & { proposal: EvolutionProposal }>("/api/evolution/reject", { id }, "rejectEvolution");
export const fetchLocalSkills = () => get<{ ok: boolean; skills: LocalSkillDoc[] }>("/api/skills", undefined, "localSkills");
export const searchHistoryIndex = (p: { domain: string; q: string; channel?: string; since?: string; limit?: number }) =>
  get<{ ok: boolean; count: number; hits: HistorySearchHit[] }>("/api/search/history", {
    domain: p.domain, q: p.q, channel: p.channel && p.channel !== "all" ? p.channel : undefined, since: p.since || undefined, limit: p.limit || undefined,
  }, "historySearch");
export const fetchHooksConfig = () => get<HooksConfigResponse>("/api/hooks", undefined, "hooksConfig");
export const saveHooksConfig = (config: { allowed_hosts: string[]; hooks: HookRule[] }) => post<HooksConfigResponse>("/api/hooks", { config }, "saveHooksConfig");
export const saveHookSecret = (secretKeychain: string, secret: string, clear = false) =>
  post<OkErr>("/api/hooks/secret", { secret_keychain: secretKeychain, secret, clear }, "saveHookSecret");
export const fetchPersonasConfig = () => get<PersonasConfigResponse>("/api/personas", undefined, "personasConfig");
export const savePersonasConfig = (config: PersonasConfig) => post<PersonasConfigResponse>("/api/personas", { config }, "savePersonasConfig");

// ---------------- Ask Zeno Streaming Chat ----------------

/** Stops the session's running reply. `replace`: an interrupt-and-restart (steer fallback) — the server queue is not paused. */
export async function cancelAskZeno(sessionId: string, reason?: "replace"): Promise<boolean> {
  try { await post<{ ok: boolean }>("/api/chat/cancel", { session_id: sessionId, ...(reason ? { reason } : {}) }); return true; }
  catch { return false; }
}

/** The generic 404 an older backend answers for routes it does not know (run reattach / server queue / session handoff). */
export const isMissingRoute = (err: unknown): boolean =>
  err instanceof ApiError && err.status === 404 && (err.data as { error?: unknown } | null)?.error === "not found";

export const fetchActiveChatRun = (sessionId: string) =>
  get<{ ok: boolean; run: ChatActiveRun | null }>("/api/chat/active", { session_id: sessionId }, "activeRun");
export const fetchChatQueue = (sessionId: string) => get<{ ok: boolean; queue: ChatQueue }>("/api/chat/queue", { session_id: sessionId }, "chatQueue");
export const enqueueChatMessage = (payload: { session_id: string; text: string; attachment_ids?: string[]; domain: DomainScope; todo_id?: string }) =>
  post<{ ok: boolean; queue: ChatQueue }>("/api/chat/queue", payload, "chatQueue");
export const removeChatQueueItem = (sessionId: string, id: string) =>
  post<{ ok: boolean; queue: ChatQueue }>("/api/chat/queue/remove", { session_id: sessionId, id }, "chatQueue");
export const updateChatQueueItem = (payload: { session_id: string; id: string; text: string; attachment_ids: string[] }) =>
  post<{ ok: boolean; queue: ChatQueue }>("/api/chat/queue/update", payload, "chatQueue");
/** `to`: the new place in the queue, from 0. */
export const moveChatQueueItem = (sessionId: string, id: string, to: number) =>
  post<{ ok: boolean; queue: ChatQueue }>("/api/chat/queue/move", { session_id: sessionId, id, to }, "chatQueue");
/** Inserts the message into the running reply, or stops that reply and sends it next, or just sends it. */
export const sendChatQueueItemNow = (sessionId: string, id: string) =>
  post<{ ok: boolean; queue: ChatQueue; mode: "steered" | "interrupted" | "started"; steer_id?: string }>("/api/chat/queue/send_now", { session_id: sessionId, id }, "chatQueue");
export const resumeChatQueue = (sessionId: string) => post<{ ok: boolean; queue: ChatQueue }>("/api/chat/queue/resume", { session_id: sessionId }, "chatQueue");
/** POSTs and returns any `{ok: boolean}` body, refusals included; anything else throws (`notFound`: message for a 404). */
async function postOkBody<T>(url: string, body: unknown, notFound?: string): Promise<T> {
  const { res, data } = await rawPost(url, body);
  if (data && typeof data === "object" && typeof (data as { ok?: unknown }).ok === "boolean") return data as T;
  throw new ApiError(res.status === 404 && notFound ? notFound : tr().errors.http(res.status), res.status, data);
}
/** Stops the running reply and goes on with it as background work: in the topic's to-do, else in a new child topic. */
export const handoffChatToSession = (sessionId: string) =>
  postOkBody<OkErr & { dispatch?: DispatchView; code?: string }>("/api/chat/handoff_session", { session_id: sessionId }, tr().errors.handoffNeedsBackend);
/** Inserts a text-only message into the session's running reply; refusals come back as `{ok:false, code}` (not thrown). */
export const steerAskZeno = (sessionId: string, message: string) =>
  postOkBody<ChatSteerResult>("/api/chat/steer", { session_id: sessionId, message });
export const decideChatPermission = (payload: {
  session_id: string; request_id: string; decision: ChatPermissionDecision;
  answers?: Record<string, string>;
}) => post<OkErr>("/api/chat/permission/decide", payload);
export const fetchChatEngines = () => get<{ ok: boolean } & ChatEngines>("/api/chat/engines", undefined, "chatEngines");

/** Uploads one attachment's raw bytes; rejects with the server's message (ApiError) on failure. */
export async function uploadChatAttachment(sessionId: string, name: string, body: Blob, signal?: AbortSignal): Promise<ChatUploadedAttachment> {
  const url = `/api/chat/attachments/${encodeURIComponent(sessionId)}?name=${encodeURIComponent(name)}`;
  const res = await fetch(url, { method: "POST", headers: { "Content-Type": "application/octet-stream" }, body, signal });
  const data = await res.json().catch(() => null);
  if (!res.ok || !data?.ok || !data.attachment) {
    const fallback = res.status === 413 ? tr().errors.attachmentTooLarge : tr().errors.attachmentUploadFailed(res.status);
    throw new ApiError(apiErrorText(data, fallback), res.status, data);
  }
  return data.attachment as ChatUploadedAttachment;
}

/** What a reply handed out (`run_id` of that reply) with live state; polled while any is unfinished. */
export const fetchChatSpawns = (sessionId: string, runId: string, signal?: AbortSignal) =>
  get<OkErr & { children: SpawnRow[] }>("/api/chat/spawns", { session_id: sessionId, run_id: runId }, "chatSpawns", signal);
export const stopDispatch = (id: string) => post<OkErr & { dispatch: DispatchView }>("/api/chat/dispatch/stop", { id }, "childTopic");
export const retryDispatch = (id: string) => post<OkErr & { dispatch: DispatchView }>("/api/chat/dispatch/retry", { id }, "childTopic");
/** A child topic and everything Zeno sent there, newest last. */
export const fetchChildTopic = (id: string, signal?: AbortSignal) =>
  get<OkErr & { child: ChildView; dispatches: DispatchView[] }>("/api/chat/child", { id }, "childTopic", signal);
export const markChildSeen = (id: string) => post<OkErr>("/api/chat/children/seen", { id });
/** Takes a child topic off the list only; its session and to-do stay. */
export const hideChildTopic = (id: string) => post<OkErr>("/api/chat/children/hide", { id });
export const renameChildTopic = (id: string, title: string) => post<OkErr>("/api/chat/children/rename", { id, title });

export async function streamAskZeno(
  payload: {
    domain: DomainScope; message: string; todo_id?: string; session_id?: string;
    /** Ids returned by `uploadChatAttachment` for the same session (the backend still accepts legacy inline `attachments`). */
    attachment_ids?: string[];
    /** Replaces this sent message and removes everything after it; `created_at` is its stored time. */
    rewind?: { seq: number; created_at: string };
  } & (Partial<ChatEnginePref> | { engine: "default" }),
  onEvent: (ev: ChatStreamFrame) => void,
  signal?: AbortSignal
): Promise<void> {
  const res = await fetch("/api/chat/ask", {
    method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ ...payload, stream: true }), signal,
  });
  await readChatSse(res, onEvent);
}

/**
 * Re-attaches to the session's running reply: replays frames with `seq > afterSeq`, then streams live until done / error.
 * With no running reply the server sends a single `error` frame with `code: "no_active_run"`.
 */
export async function attachAskZeno(sessionId: string, afterSeq: number, onEvent: (ev: ChatStreamFrame) => void, signal?: AbortSignal): Promise<void> {
  const res = await fetch("/api/chat/attach", {
    method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ session_id: sessionId, after_seq: afterSeq }), signal,
  });
  await readChatSse(res, onEvent);
}

async function readChatSse(res: Response, onEvent: (ev: ChatStreamFrame) => void): Promise<void> {
  if (!res.ok) {
    const errData = await res.json().catch(() => null);
    throw new ApiError(apiErrorText(errData, tr().errors.http(res.status)), res.status, errData);
  }
  if (!res.body) throw new Error(tr().errors.noStream);
  const reader = res.body.getReader();
  const decoder = new TextDecoder("utf-8");
  let buffer = "";

  const processBlock = (block: string) => {
    let eventName = "message", id = "";
    const dataLines: string[] = [];
    for (const line of block.split(/\r?\n/)) {
      if (line.startsWith("event:")) eventName = line.slice(6).trim();
      else if (line.startsWith("data:")) dataLines.push(line.slice(5).trim());
      else if (line.startsWith("id:")) id = line.slice(3).trim();
    }
    if (!dataLines.length) return;
    let data: unknown;
    try { data = JSON.parse(dataLines.join("\n")); } catch { return; /* ignore malformed SSE frame */ }
    const raw = Number(id || (data as { seq?: unknown } | null)?.seq);
    const seq = Number.isFinite(raw) && raw > 0 ? raw : undefined;
    onEvent({ event: eventName, data, seq } as ChatStreamFrame);
  };

  while (true) {
    const { value, done } = await reader.read();
    if (done) break;
    buffer += decoder.decode(value, { stream: true });
    let sepIdx: number;
    while ((sepIdx = buffer.indexOf("\n\n")) !== -1) {
      const block = buffer.slice(0, sepIdx);
      buffer = buffer.slice(sepIdx + 2);
      if (block.trim()) processBlock(block);
    }
  }
  if (buffer.trim()) processBlock(buffer);
}

// ---------------- Calendar, Outbox, Domain Repos & Task Session Proposals ----------------

export const fetchCalendarStatus = () => get<CalendarStatusResponse>("/api/calendar/status");
export const fetchOutbox = (opts?: { domain?: string; status?: DraftStatus; todoId?: string }) =>
  get<OkErr & { items: Draft[] }>("/api/outbox", { domain: opts?.domain, status: opts?.status, todo_id: opts?.todoId }, "outbox");
export const updateOutboxDraft = (payload: { id: string; status: DraftStatus } | { id: string; text: string }) =>
  post<OkErr & { draft: Draft }>("/api/outbox/update", payload, "outboxUpdate");
export const upsertTodoOutboxDraft = (payload: { domain: DomainId; todo_id: string; text: string; channel?: Draft["channel"]; to?: string; intent?: string }) =>
  post<OkErr & { draft: Draft }>("/api/outbox/upsert-todo", payload, "outboxUpdate");
export const fetchDomainRepos = (domain: DomainId) =>
  get<OkErr & { domain: DomainId; repos: DomainRepo[] }>("/api/domains/repos", { domain }, "domainRepos");
export const fetchProposals = (opts?: { domain?: DomainId; id?: string; todoId?: string; sessionId?: string; sessionLive?: boolean }) =>
  get<OkErr & { proposals: ActionProposal[] }>("/api/proposals", {
    domain: opts?.domain, id: opts?.id, todo_id: opts?.todoId, session_id: opts?.sessionId, session_live: opts?.sessionLive ? "1" : undefined,
  }, "proposals");
/** Input materials of a send: a chat upload, an owner-chosen absolute path, or a collected source-message attachment. */
export type TaskInputParam = { session: string; id: string } | { path: string } | { kind: "source_attachment"; source_id: string; attachment_id: string };
/** Owner's choice for an ambiguous source attachment (`payload.source_attachments[].key`). */
export interface AttachmentPick { key: string; attachment_id: string; }

export const fetchSessionProposalEvents = (domain: DomainId, id: string, afterSeq = 0, limit = 600) =>
  get<SessionEventsResponse>("/api/proposals/session/events", { domain, id, after_seq: afterSeq, limit }, "sessionEvents");
export const sessionProposalStreamUrl = (domain: DomainId, id: string, afterSeq = 0) =>
  `/api/proposals/session/stream?domain=${encodeURIComponent(domain)}&id=${encodeURIComponent(id)}&after_seq=${afterSeq}`;
export const fetchHtmlView = (query: HtmlViewQuery) => get<{ ok: boolean; page: HtmlViewPage | null }>("/api/html_view", { ...query });
export const fetchRunners = () => get<RunnersConfigResponse>("/api/runners", undefined, "runners");
export const saveRunners = (body: { active?: string; runners_config?: Record<string, Record<string, unknown>>; external?: Record<string, ExternalRunnerConfig> }) =>
  post<RunnersConfigResponse>("/api/runners", body, "runners");
/** Checks a runner plugin package without storing or running anything. */
export const inspectRunnerPlugin = (file: File) => uploadPlugin<PluginInspection>("/api/runners/plugin/inspect", file);
export const installRunnerPlugin = (file: File, sha256: string) =>
  uploadPlugin<RunnersConfigResponse & { installed_id: string }>(`/api/runners/plugin/install?sha256=${encodeURIComponent(sha256)}`, file);
export const uninstallRunnerPlugin = (id: string) => post<RunnersConfigResponse>("/api/runners/plugin/uninstall", { id }, "runners");
export const fetchRunnerModels = (runner?: string) =>
  get<RunnerModelsResponse>("/api/runners/models", runner ? { runner } : undefined, "runnerModels");
export const inspectLocalDirectory = (path: string) =>
  get<OkErr & { repo: DomainRepo }>("/api/projects/inspect", { path });
export const openSessionExternal = (domain: DomainId, id: string) => post<OkErr & { repo_path?: string }>("/api/proposals/session/open", { domain, id }, "openSession");
export const stopTaskSession = (domain: DomainId, id: string) => post<OkErr & { proposal: ActionProposal }>("/api/proposals/session/stop", { domain, id }, "sessionFollowup");
interface SessionModelFields {
  runner_id?: string;
  provider?: string;
  model?: string;
  model_options?: Record<string, string>;
  /** Bound session back to the default model; sent instead of the runner / model fields. */
  follow_default?: boolean;
}
export const sendSessionMessage = ({ scope, ...fields }: SessionModelFields & {
  scope: SessionScope;
  message?: string;
  /** Instead of a message: the action of the to-do's card that was clicked; the server has its text. */
  card_action?: string;
  /** The owner clicked the predicted next input and sends it unchanged. */
  suggestion?: boolean;
  interrupt?: boolean;
  /** Puts the message into the running reply. */
  steer?: boolean;
  /** Replaces the message of this turn and removes the turns after it. */
  rewind_turn?: number;
  repo?: string;
  workspace_kind?: WorkspaceKind;
  use_worktree?: boolean;
  inputs?: TaskInputParam[];
  extra_inputs?: TaskInputParam[];
  attachment_picks?: AttachmentPick[];
}) => post<OkErr & {
  mode: "started" | "followup" | "queued" | "steered";
  /** Why a message that was to join the running reply waits instead. */
  steer_refused?: string | null;
  proposal?: ActionProposal | null;
  queue?: SessionQueueView;
  todo_moved?: boolean;
}>("/api/sessions/send", { ...scopeFields(scope), ...fields }, "todoAdeSend");

/** How often the owner sent exactly the predicted next input, per workspace. */
export const fetchNextInputStats = () =>
  get<OkErr & { domains: Record<DomainId, { answered: number; hits: number }> }>("/api/sessions/next_stats", undefined, "memoryEval");

export const fetchSessionQueue = (scope: SessionScope) =>
  get<OkErr & { queue: SessionQueueView }>("/api/sessions/queue", scopeFields(scope), "chatQueue");

export const removeSessionQueueItem = (scope: SessionScope, id: string) =>
  post<OkErr & { removed: SessionQueuedTurnView; queue: SessionQueueView }>("/api/sessions/queue/remove", { ...scopeFields(scope), id }, "chatQueue");

export const updateSessionQueueItem = ({ scope, ...fields }: SessionModelFields & { scope: SessionScope; id: string; message: string; inputs: TaskInputParam[] }) =>
  post<OkErr & { queue: SessionQueueView }>("/api/sessions/queue/update", { ...scopeFields(scope), ...fields }, "chatQueue");

/** `to`: the new place in the queue, from 0. */
export const moveSessionQueueItem = (scope: SessionScope, id: string, to: number) =>
  post<OkErr & { queue: SessionQueueView }>("/api/sessions/queue/move", { ...scopeFields(scope), id, to }, "chatQueue");

/** Stops the running turn, if any, and sends this message. */
export const sendSessionQueueItemNow = (scope: SessionScope, id: string) =>
  post<OkErr & { mode?: "started" | "followup" | "interrupted" | "steered"; proposal?: ActionProposal | null; queue?: SessionQueueView; todo_moved?: boolean }>(
    "/api/sessions/queue/send_now", { ...scopeFields(scope), id }, "chatQueue");

export const resumeSessionQueue = (scope: SessionScope) =>
  post<OkErr & {
    dispatched: boolean;
    result?: { mode?: "started" | "followup"; proposal?: ActionProposal; todo_moved?: boolean } | null;
    queue: SessionQueueView;
  }>("/api/sessions/queue/resume", scopeFields(scope), "chatQueue");

/** What a session changed in code, by repository; `repos` is empty when there is nothing to show. */
export const fetchCodeChanges = (scope: SessionScope, signal?: AbortSignal) =>
  get<CodeChangesResponse>("/api/sessions/changes", scopeFields(scope), "codeChanges", signal);

/** One file of {@link fetchCodeChanges} and the commits it is compared between, all as the list gave them. */
export interface FileDiffRef { repo: string; base: string; end: string | null; path: string; oldPath: string | null }

/** The diff of one file; only for `view: "text"`. */
export const fetchFileDiff = (scope: SessionScope, { repo, base, end, path, oldPath }: FileDiffRef, signal?: AbortSignal) =>
  get<{ ok: boolean; hunks: DiffHunk[] }>("/api/sessions/changes/file", {
    ...scopeFields(scope), repo, base, path, ...(end ? { end } : {}), ...(oldPath ? { old_path: oldPath } : {}),
  }, "codeChanges", signal);

export const openChangedRepo = (scope: SessionScope, repo: string, app: string) =>
  post<OkErr>("/api/sessions/changes/open", { ...scopeFields(scope), repo, app }, "codeChanges");

export const fetchTodoAttachments = (domain: DomainId, todoId: string, refresh = false) =>
  get<OkErr & { domain: DomainId; todo_id: string; inputs: TaskInputRef[]; source_attachments: AttachmentNote[]; refresh_error?: string }>(
    "/api/todos/attachments",
    { domain, todo_id: todoId, refresh: refresh ? 1 : undefined },
  );

export const removeSessionAttachment = (scope: SessionScope, attachmentId: string) =>
  post<OkErr & { removed?: boolean }>("/api/todos/attachments/remove", { ...scopeFields(scope), attachment_id: attachmentId });

/** Stores a file with the to-do, or with the session of a child topic without one. */
export async function uploadSessionAttachment(
  scope: SessionScope,
  name: string,
  body: Blob,
  signal?: AbortSignal,
): Promise<TaskInputRef> {
  const qs = new URLSearchParams({ ...scopeFields(scope), name });
  const res = await fetch(`/api/todos/attachments/upload?${qs.toString()}`, {
    method: "POST",
    headers: { "Content-Type": "application/octet-stream" },
    body,
    signal,
  });
  const data = await res.json().catch(() => null);
  if (!res.ok || !data?.ok || !data.input) {
    const fallback = res.status === 413 ? tr().errors.attachmentTooLarge : tr().errors.attachmentUploadFailed(res.status);
    throw new ApiError(apiErrorText(data, fallback), res.status, data);
  }
  return data.input as TaskInputRef;
}
/** Download URL of an archived deliverable (1-based manifest index; only `stored` files). */
export const deliverableUrl = (domain: string, id: string, index: number) =>
  `/api/deliverables/${encodeURIComponent(domain)}/${encodeURIComponent(id)}/${index}`;

function fileTargetParams(target: FilePreviewTarget): Record<string, string | number> {
  if (target.kind === "source_attachment") {
    return {
      kind: "source_attachment",
      domain: target.domain,
      source_id: target.source_id,
      attachment_id: target.attachment_id,
    };
  }
  if (target.kind === "chat_attachment") {
    return { kind: "chat_attachment", session: target.session, id: target.id };
  }
  return {
    kind: "deliverable",
    domain: target.domain,
    proposal_id: target.proposal_id,
    index: target.index,
  };
}

export function buildFileRawUrl(target: FilePreviewTarget, inline = false): string {
  const qs = new URLSearchParams();
  for (const [k, v] of Object.entries(fileTargetParams(target))) {
    qs.set(k, String(v));
  }
  if (inline) qs.set("inline", "1");
  return `/api/files/raw?${qs.toString()}`;
}

export const fetchFilePreview = (
  target: FilePreviewTarget,
  extractText = false,
  signal?: AbortSignal,
) =>
  get<FilePreviewResponse>(
    "/api/files/preview",
    { ...fileTargetParams(target), ...(extractText ? { extract_text: 1 } : {}) },
    undefined,
    signal,
  );
export const fetchTodoArtifact = (domain: DomainId, todoId: string) =>
  get<OkErr & { artifact: TodoArtifactDoc | null }>("/api/todos/artifacts", { domain, todo_id: todoId }, "todoArtifacts");

// Shared request helpers for feature API modules (memoryApi.ts).
export { get, post };

// Plan first (先出方案): `expected_hash` is the `plan_hash` the owner saw; a changed plan answers 409.
const proposalPath = (domain: string, id: string) => `/api/proposals/${encodeURIComponent(domain)}/${encodeURIComponent(id)}`;
export const fetchDesign = (domain: string, id: string) =>
  get<DesignResponse>(`${proposalPath(domain, id)}/design`, undefined, "design");
export const approveDesign = (domain: string, id: string, body: { expected_hash: string; note?: string }) =>
  post<OkErr & { proposal: ActionProposal; message: string }>(`${proposalPath(domain, id)}/design/approve`, body, "approveDesign");
export const reviseDesign = (domain: string, id: string, note: string) =>
  post<OkErr & { proposal: ActionProposal; message: string }>(`${proposalPath(domain, id)}/design/revise`, { note }, "reviseDesign");
// Worktree inventory (read-only)
interface WorktreeLink { domain: DomainId; proposal_id: string; todo_id: string | null; title: string; executed_at: string }
export interface WorktreeEntry {
  repo_path: string; repo: string; path: string; branch: string | null; head: string | null;
  detached: boolean; locked: boolean; prunable: boolean;
  match: "branch" | "path" | "dir_prefix" | null; linked: WorktreeLink | null;
  merged: boolean | null; target: string | null;
  dirty: { modified: number; untracked: number } | null; size_bytes: number | null;
  /** All reclaim conditions hold; `confirmable`: only soft blockers (guessed match / unlinked) — needs an explicit confirm. */
  reclaimable: boolean; confirmable: boolean; reclaim_blockers: string[];
}
interface WorktreeMissing extends WorktreeLink { repo_path: string; repo: string; branch: string | null; repo_exists: boolean }
export interface SessionDirEntry {
  domain: DomainId; proposal_id: string; todo_id: string | null; title: string; path: string; size_bytes: number | null;
  harvested_at: string | null; archived_at: string | null; reclaimable: boolean; reclaim_blockers: string[];
}
interface WorktreeStray { path: string; repo: string; size_bytes: number | null }
interface PrunableRepo { repo_path: string; repo: string; paths: string[] }
export interface WorktreesResponse {
  ok: boolean; scope: DomainScope; worktrees: WorktreeEntry[]; missing: WorktreeMissing[];
  errors: { repo_path: string; error: string }[];
  session_dirs: SessionDirEntry[]; strays: WorktreeStray[]; prunable: PrunableRepo[];
  totals: {
    count: number; total_size_bytes: number; merged: number; dirty: number; linked: number; unlinked: number;
    reclaimable: number; reclaimable_bytes: number;
  };
  sizes_pending: boolean; generated_at: string;
}
export const fetchWorktrees = (domain: DomainScope = "all", refresh = false) =>
  get<WorktreesResponse>("/api/worktrees", { domain, refresh: refresh ? 1 : undefined }, "worktrees");
// Reclaim (design §10): preview, then execute; every item is re-validated server-side.
export type ReclaimItem =
  | { kind: "worktree"; repo_path: string; path: string; head: string; confirm_guess?: boolean }
  | { kind: "session_dir"; domain: DomainId; proposal_id: string }
  | { kind: "prune"; repo_path: string };
export interface ReclaimStep { op: string; ref?: string; head?: string; path?: string; branch?: string; count?: number; paths?: string[] }
interface ReclaimHead {
  kind: ReclaimItem["kind"] | "unknown"; path?: string; repo_path?: string; domain?: DomainId; proposal_id?: string;
  title?: string; branch?: string; head?: string;
}
interface ReclaimIgnored { count: number; total_bytes: number; entries: { path: string; bytes: number; dir: boolean }[]; truncated: boolean }
export interface ReclaimPreviewItem extends ReclaimHead {
  ok: boolean; skipped_reason?: string; detail?: string; needs_confirm: boolean; steps: ReclaimStep[];
  archive_ref?: string; ignored?: ReclaimIgnored; bytes: number | null;
}
export interface ReclaimResult extends ReclaimHead {
  at: string; ok: boolean; skipped_reason?: string; detail?: string; freed_bytes: number;
  archive_ref?: string; restore_hint?: string; branch_deleted?: boolean; pruned?: number;
}
export const previewReclaim = (items: ReclaimItem[], domain: DomainScope = "all") =>
  post<OkErr & { items: ReclaimPreviewItem[] }>("/api/reclaim/preview", { items, domain }, "reclaim");
export const runReclaim = (items: ReclaimItem[], domain: DomainScope = "all") =>
  post<OkErr & { results: ReclaimResult[]; freed_bytes: number }>("/api/reclaim", { items, domain }, "reclaim");
export const fetchReclaimLog = (domain: DomainScope = "all", limit = 30) =>
  get<OkErr & { entries: ReclaimResult[] }>("/api/reclaim/log", { domain, limit }, "reclaim");

// Remote access for paired phones (design remote-access.md); console port only.
export const fetchRemoteStatus = (signal?: AbortSignal) => get<RemoteStatusResponse>("/api/remote", undefined, "remoteAccess", signal);
export const saveRemoteConfig = (config: RemoteConfig) => post<RemoteStatusResponse>("/api/remote/config", config, "remoteAccess");
export const createRemotePairing = (scopes: RemoteScope[]) => post<RemotePairingResponse>("/api/remote/pairing", { scopes }, "remoteAccess");
export const cancelRemotePairing = () => post<OkErr>("/api/remote/pairing/cancel", {}, "remoteAccess");
export const revokeRemoteDevice = (id: string) => post<OkErr>("/api/remote/devices/revoke", { id }, "remoteAccess");
export const fetchRemoteTailscale = (signal?: AbortSignal) => get<RemoteTailscaleResponse>("/api/remote/tailscale", undefined, "remoteAccess", signal);
export const enableRemoteTailscaleServe = () => post<RemoteTailscaleServeResponse>("/api/remote/tailscale/serve", {}, "remoteAccess");
export const resetRemoteLanKey = (revokeDevices: boolean) =>
  post<RemoteStatusResponse>("/api/remote/lan/rotate-key", { revoke_devices: revokeDevices }, "remoteAccess");
export const checkRemoteConnectivity = (channel: RemoteCheckChannel, signal?: AbortSignal) =>
  post<RemoteCheckResponse>("/api/remote/check", { channel }, "remoteAccess", signal);
