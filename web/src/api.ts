import type {
  ActionProposal, BotConfig, DesignResponse, LoopMetricsResponse, BotConfigResponse, BrainConfig, BrainSettingsResponse, BrainTestResponse,
  BriefData, BriefDecision, BucketsConfig, CalendarStatusResponse, ChatEnginePref, ChatEngines,
  ChatActiveRun, ChatPermissionDecision, ChatPermissionMode, ChatQueue, ChatSession, ChatSteerResult, ChatStreamFrame, ChatUploadedAttachment, ClassifyResult, ConfigResponse,
  ConfigSaveResult, ConfigVersions, DomainConfig, DomainId, DomainRepo, DomainScope, DomainsResponse,
  Draft, DraftStatus, EvolutionProposal, FastBrainConfig, HistorySearchHit, HookRule, HooksConfigResponse,
  LocalSkillDoc, MailAccountStatus, MessageContextResponse, OverviewResponse, PersonasConfig, PersonasConfigResponse,
  RulesPolicy, RulesResponse, SchedulesConfig, SourcesConfig, T3ModelsResponse, T3ProposalPayload,
  TodoItem, TodoWriteResult, UsageBreakdownResponse, UsageRange, VerificationRecord, VerificationResponse, WechatPatch,
} from "./types";
import { getLocale, tr, type Messages } from "./i18n";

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
const HAS_CJK = /[\u3400-\u9fff]/;

/**
 * User-facing text for a backend error body `{ error?, code? }`. A known `code` is translated via the `errors`
 * namespace when the body has no `error`, or when the UI is not zh-CN and `error` is still Chinese (an older or
 * non-localized backend). Otherwise `error` is shown as-is (it is usually more specific), then `fallback`.
 */
export function apiErrorText(data: unknown, fallback: string): string {
  const body = (data && typeof data === "object" ? data : {}) as { error?: unknown; code?: unknown };
  const error = typeof body.error === "string" && body.error ? body.error : "";
  if (isKnownCode(body.code) && (!error || (getLocale() !== "zh-CN" && HAS_CJK.test(error)))) return tr().errors.codes[body.code];
  return error || fallback;
}

type QueryParams = Record<string, string | number | boolean | undefined>;
/** Endpoint label key (errors.endpoints) used in the "<label> unavailable" message. */
export type EndpointKey = keyof Messages["errors"]["endpoints"];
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

const get = async <T,>(url: string, params?: QueryParams, what?: EndpointKey): Promise<T> => {
  const data = await jsonFetch<T | null>(withQuery(url, params));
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

// ---------------- Overview, Todos, Brief & Config ----------------

export const fetchOverview = () => get<OverviewResponse>("/api/overview");
export const fetchDomains = () => get<DomainsResponse>("/api/domains");
export const triggerSync = (only = "all") => post<OkErr & { duration_seconds?: number; busy?: boolean }>("/api/sync", { only });
export const toggleTodo = (payload: { domain: DomainId; id: string; version: string }) => post<TodoWriteResult>("/api/todos/toggle", payload);
export const updateTodo = (payload: {
  domain: DomainId; id: string; version: string; done?: boolean; due?: string | null;
  snooze?: string | null; rejected?: boolean; move_to_section?: "triage" | "active" | "later" | "done";
}) => post<TodoWriteResult>("/api/todos/update", payload);
export const briefDecision = (payload: { date: string; key: string; decision: BriefDecision }) =>
  post<OkErr & { decision: BriefDecision; key: string; todo: TodoItem | null }>("/api/brief/decision", payload);
export const addTodo = (payload: { domain: DomainId; section: "triage" | "active" | "later"; priority: "P0" | "P1" | "P2" | ""; text: string; due?: string }) =>
  post<{ ok: boolean; line: number }>("/api/todos/add", payload);
export const runCatchup = (dryRun = true) => post<{ ok: boolean; stdout: string; stderr: string }>("/api/catchup", { dry_run: dryRun });
export const runAiTriage = (force = true, dryRun = false) =>
  post<OkErr & { async?: boolean; busy?: boolean; mode?: string; provider?: string; force?: boolean; dry_run?: boolean; stdout?: string; stderr?: string }>(
    "/api/triage/run", { force, dry_run: dryRun }
  );
export const fetchMessageContext = (domain: DomainId, id: string) => get<MessageContextResponse>("/api/message/context", { domain, id }, "messageContext");
export const fetchRules = () => get<RulesResponse>("/api/rules", undefined, "recentChats");
export const classifyChat = (payload: { chat_name: string; content?: string }, signal?: AbortSignal) =>
  post<ClassifyResult>("/api/rules/classify", payload, "rulesTest", signal);
export const fetchConfig = () => get<ConfigResponse>("/api/config", undefined, "config");

export async function saveConfig(payload: {
  domains?: DomainConfig[]; sources?: SourcesConfig; wechat?: WechatPatch;
  buckets?: Partial<Pick<BucketsConfig, "default_bucket">> & Pick<BucketsConfig, "buckets">;
  policy?: Partial<RulesPolicy>; expected_versions: Partial<ConfigVersions>; confirm_default_change?: boolean;
}): Promise<ConfigSaveResult> {
  const { res, data } = await rawPost("/api/config", payload);
  if (data && typeof data === "object" && typeof data.ok === "boolean" && (data.ok || typeof data.code === "string")) return data as ConfigSaveResult;
  throw new ApiError(apiErrorText(data, tr().errors.http(res.status)), res.status, data);
}

export const restartDaemon = (name: string) => post<OkErr & { label?: string }>("/api/daemons/restart", { name });
export const openLocalFileApi = (path: string, reveal = false) =>
  post<OkErr & { path?: string; reveal?: boolean }>("/api/files/open", { path, reveal }, "openLocalFile");

// ---------------- Brain & Usage ----------------

export const fetchBrainSettings = () => get<BrainSettingsResponse>("/api/brain", undefined, "brain");

export async function saveBrainSettings(payload: { config: BrainConfig; expected_version: string }) {
  const { res, data } = await rawPost("/api/brain", payload);
  if (data && typeof data === "object" && typeof data.ok === "boolean") {
    return data as OkErr & { code?: string; version?: string; config?: BrainConfig; providers?: BrainSettingsResponse["providers"] };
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
export const saveFastBrainKey = (payload: { keychain_service?: string; api_key?: string; clear?: boolean }) =>
  post<OkErr & { keychain_service?: string; key_configured?: boolean }>("/api/brain/fast-key", payload);
export const testFastBrain = (fastBrain?: FastBrainConfig) => post<BrainTestResponse>("/api/brain/fast/test", fastBrain ? { fast_brain: fastBrain } : {});

// ---------------- Source Discovery & Keychain ----------------

export interface LarkProfileInfo { name: string; brand: string; authenticated: boolean; user_name: string; token_status: string; }
export interface SourceDiscovery {
  ok: boolean; macos: boolean; lark_cli: { installed: boolean; profiles: LarkProfileInfo[] };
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
export const testSourceCollector = (type: string, config: Record<string, unknown>) => post<OkErr & { message?: string }>("/api/sources/test", { type, config });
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
export const importGitCredential = (payload: { type: "cnb" | "gitlab" | "github"; host?: string; keychain_service: string }) =>
  post<KeychainRes>("/api/sources/git/import-credential", payload);
export const importGithubFromGh = (keychain_service: string) => post<KeychainRes>("/api/sources/github/import-gh", { keychain_service });
export const startGithubDeviceFlow = (client_id?: string) => post<GithubDeviceStartResponse>("/api/sources/github/device-start", client_id ? { client_id } : {});
export const pollGithubDeviceFlow = (payload: { client_id: string; device_code: string; keychain_service: string }) =>
  post<OkErr & { status: "authorized" | "pending"; interval?: number; keychain_service?: string; configured?: boolean }>("/api/sources/github/device-poll", payload);

// ---------------- Schedules, Briefs, Bot, Evolution, Skills, Hooks, Personas ----------------

export const fetchSchedules = () => get<OkErr & { schedules: SchedulesConfig; event_state?: Record<string, string> }>("/api/schedules", undefined, "schedules");
export const saveSchedules = (schedules: SchedulesConfig) => post<OkErr & { schedules: SchedulesConfig }>("/api/schedules", { schedules });
export const runRhythm = (kind: "reminders" | "morning-brief" | "evening-wrapup" | "weekly-review", options?: { dry_run?: boolean; skip_sync?: boolean }) =>
  post<OkErr & { async?: boolean; busy?: boolean; stdout?: string; stderr?: string }>("/api/rhythm/run", { kind, ...options });
export const fetchBriefFile = (file: string) => get<BriefData & OkErr & { is_weekly?: boolean }>("/api/brief", { file }, "briefRead");

export const fetchMainChatSession = () => get<{ ok: boolean; session: ChatSession }>("/api/chat/main", undefined, "mainChat");
export const fetchBotConfig = () => get<BotConfigResponse>("/api/bot", undefined, "botConfig");
export const saveBotConfig = (config: BotConfig) => post<OkErr & { config: BotConfig; ready: boolean }>("/api/bot", { config }, "saveBotConfig");
export const testBotPush = () => post<OkErr & { message_id?: string; message?: string }>("/api/bot/test", {}, "botTestCard");

export const fetchEvolutionProposals = (status?: string) => get<{ ok: boolean; proposals: EvolutionProposal[] }>("/api/evolution/proposals", status ? { status } : undefined, "evolutionProposals");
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

/** The generic 404 an older backend answers for routes it does not know (run reattach / server queue / T3 handoff). */
export const isMissingRoute = (err: unknown): boolean =>
  err instanceof ApiError && err.status === 404 && (err.data as { error?: unknown } | null)?.error === "not found";

export const fetchActiveChatRun = (sessionId: string) =>
  get<{ ok: boolean; run: ChatActiveRun | null }>("/api/chat/active", { session_id: sessionId }, "activeRun");
export const fetchChatQueue = (sessionId: string) => get<{ ok: boolean; queue: ChatQueue }>("/api/chat/queue", { session_id: sessionId }, "chatQueue");
export const enqueueChatMessage = (payload: { session_id: string; text: string; attachment_ids?: string[]; domain: DomainScope; todo_id?: string }) =>
  post<{ ok: boolean; queue: ChatQueue }>("/api/chat/queue", payload, "chatQueue");
export const removeChatQueueItem = (sessionId: string, id: string) =>
  post<{ ok: boolean; queue: ChatQueue }>("/api/chat/queue/remove", { session_id: sessionId, id }, "chatQueue");
export const resumeChatQueue = (sessionId: string) => post<{ ok: boolean; queue: ChatQueue }>("/api/chat/queue/resume", { session_id: sessionId }, "chatQueue");
/** POSTs and returns any `{ok: boolean}` body, refusals included; anything else throws (`notFound`: message for a 404). */
async function postOkBody<T>(url: string, body: unknown, notFound?: string): Promise<T> {
  const { res, data } = await rawPost(url, body);
  if (data && typeof data === "object" && typeof (data as { ok?: unknown }).ok === "boolean") return data as T;
  throw new ApiError(res.status === 404 && notFound ? notFound : tr().errors.http(res.status), res.status, data);
}
/** Cancels the running reply and turns it into a T3 card; `{ok:false, code:"need_domain"}` comes back (not thrown) when a domain is required. */
export const handoffChatToT3 = (sessionId: string, domain: DomainId) =>
  postOkBody<OkErr & { proposal?: ActionProposal; code?: string }>("/api/chat/handoff_t3", { session_id: sessionId, domain }, tr().errors.handoffNeedsBackend);
/** Inserts a text-only message into the session's running reply; refusals come back as `{ok:false, code}` (not thrown). */
export const steerAskZeno = (sessionId: string, message: string) =>
  postOkBody<ChatSteerResult>("/api/chat/steer", { session_id: sessionId, message });
export const decideChatPermission = (payload: { session_id: string; request_id: string; decision: ChatPermissionDecision }) =>
  post<OkErr>("/api/chat/permission/decide", payload);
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

export async function streamAskZeno(
  payload: {
    domain: DomainScope; message: string; todo_id?: string; session_id?: string;
    /** Ids returned by `uploadChatAttachment` for the same session (the backend still accepts legacy inline `attachments`). */
    attachment_ids?: string[];
  } & Partial<ChatEnginePref>,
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

// ---------------- Calendar, Outbox, Domain Repos & T3 Proposals ----------------

export const fetchCalendarStatus = () => get<CalendarStatusResponse>("/api/calendar/status");
export const fetchOutbox = (opts?: { domain?: string; status?: DraftStatus }) =>
  get<OkErr & { items: Draft[] }>("/api/outbox", { domain: opts?.domain, status: opts?.status }, "outbox");
export const updateOutboxDraft = (payload: { id: string; status: DraftStatus } | { id: string; text: string }) =>
  post<OkErr & { draft: Draft }>("/api/outbox/update", payload, "outboxUpdate");
export const fetchDomainRepos = (domain: DomainId) =>
  get<OkErr & { domain: DomainId; repos: DomainRepo[] }>("/api/domains/repos", { domain }, "domainRepos");
export const fetchAllDomainRepos = () =>
  get<OkErr & { by_domain: Record<DomainId, DomainRepo[]> }>("/api/domains/repos", { domain: "all" }, "domainRepos");
export const fetchProposals = (opts?: { domain?: DomainId; todoId?: string; sessionId?: string; t3Live?: boolean }) =>
  get<OkErr & { proposals: ActionProposal[] }>("/api/proposals", {
    domain: opts?.domain, todo_id: opts?.todoId, session_id: opts?.sessionId, t3_live: opts?.t3Live ? "1" : undefined,
  }, "proposals");
export const draftT3Proposal = (payload: {
  domain: DomainId; todo_id?: string; title?: string; details?: string[]; source_ids?: string[]; repo?: string; use_worktree?: boolean; design_first?: boolean;
}) => post<OkErr & { proposal: ActionProposal; repos: DomainRepo[] }>("/api/proposals/t3/draft", payload, "draftT3");

export async function approveT3Proposal(body: { domain: DomainId; id: string; expected_hash?: string; payload: Partial<T3ProposalPayload> }) {
  const { res, data } = await rawPost("/api/proposals/t3/approve", { ...body, confirm: true });
  const typed = data as (OkErr & { proposal?: ActionProposal; todo_moved?: boolean; code?: string }) | null;
  if (!res.ok || !typed?.ok) throw new ApiError(apiErrorText(typed, tr().errors.http(res.status)), res.status, data);
  return typed;
}

export const rejectT3Proposal = (domain: DomainId, id: string) =>
  post<OkErr & { proposal: ActionProposal }>("/api/proposals/t3/reject", { domain, id }, "rejectT3");
export const fetchT3ProposalStatus = (domain: DomainId, id: string) =>
  get<OkErr & { proposal: ActionProposal; t3: Record<string, unknown> }>("/api/proposals/t3/status", { domain, id }, "t3Status");
export const fetchT3Models = () => get<T3ModelsResponse>("/api/proposals/t3/models", undefined, "t3Models");
export const openT3App = (domain: DomainId, id: string) => post<OkErr & { repo_path?: string }>("/api/proposals/t3/open", { domain, id }, "openT3");

// Coding Loop verification (质检与交付)
const proposalPath = (domain: string, id: string) => `/api/proposals/${encodeURIComponent(domain)}/${encodeURIComponent(id)}`;
export const fetchVerification = (domain: string, id: string) =>
  get<VerificationResponse>(`${proposalPath(domain, id)}/verification`, undefined, "verification");
export const runVerification = (domain: string, id: string, body: { trust_modified_scripts?: boolean } = {}) =>
  post<OkErr & { queued: boolean; verification: VerificationRecord }>(`${proposalPath(domain, id)}/verify`, body, "runVerification");
export const sendVerificationFix = (domain: string, id: string, body: { note?: string } = {}) =>
  post<OkErr & { verification: VerificationRecord; message: string }>(`${proposalPath(domain, id)}/fix`, body, "verificationFix");
export const dismissVerification = (domain: string, id: string) =>
  post<OkErr & { verification: VerificationRecord }>(`${proposalPath(domain, id)}/verification/dismiss`, {}, "dismissVerification");

// Shared request helpers for feature API modules (memoryApi.ts).
export { get, post };

// Coding Loop M3: pre-dispatch (先定位) + design-first (先出方案)
export const runPreDispatch = (domain: string, id: string) =>
  post<OkErr & { proposal: ActionProposal }>(`${proposalPath(domain, id)}/predispatch`, {}, "preDispatch");
export const draftPreDispatchClarify = (domain: string, id: string) =>
  post<OkErr & { proposal: ActionProposal }>(`${proposalPath(domain, id)}/predispatch/clarify`, {}, "preDispatchClarify");
export const fetchDesign = (domain: string, id: string) =>
  get<DesignResponse>(`${proposalPath(domain, id)}/design`, undefined, "design");
export const approveDesign = (domain: string, id: string, body: { note?: string } = {}) =>
  post<OkErr & { proposal: ActionProposal; message: string }>(`${proposalPath(domain, id)}/design/approve`, body, "approveDesign");
export const reviseDesign = (domain: string, id: string, note: string) =>
  post<OkErr & { proposal: ActionProposal; message: string }>(`${proposalPath(domain, id)}/design/revise`, { note }, "reviseDesign");
// Coding Loop M4: metrics
export const fetchLoopMetrics = (days = 7) =>
  get<LoopMetricsResponse>("/api/verifications/metrics", { days }, "loopMetrics");
